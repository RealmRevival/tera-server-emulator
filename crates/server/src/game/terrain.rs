// SPDX-License-Identifier: AGPL-3.0-only
//! World geometry extracted from the client's map packages: terrain heights and mesh collision
//! (`tera-datacenter terrain`) and the path graphs built from them (`tera-datacenter paths`).
//! The movement rules live in [`tera_datacenter::terrain::ground`]; this module loads each
//! continent's files on first use and answers the server's queries. Without extracted data
//! every move passes unchanged.

use std::{
    cell::Cell,
    collections::HashMap,
    hash::Hash,
    io,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::time::Instant;

use parking_lot::Mutex;
use tera_datacenter::terrain::{
    ContinentTerrain, collision::ContinentCollision, ground::Ground, paths::PathGraph,
};
pub use tera_datacenter::terrain::{
    ground::Reach,
    route::{Route, Search, Step},
};

/// Search results kept before the cache starts over.
const CACHED_PATHS: usize = 4_096;

type Waypoints = Option<Vec<[f32; 3]>>;

/// One file per continent, each read on first use (or on zone entry, see [`preload`]), since
/// all of them together take gigabytes. Whoever asks while a file is read waits for it.
struct Files<T> {
    files: HashMap<i32, (PathBuf, Loaded<T>)>,
    read: fn(&Path) -> io::Result<T>,
}

type Loaded<T> = OnceLock<Option<Arc<T>>>;

impl<T> Files<T> {
    fn index(directory: &Path, read: fn(&Path) -> io::Result<T>) -> io::Result<Self> {
        let mut files = HashMap::new();
        if let Ok(entries) = std::fs::read_dir(directory) {
            for entry in entries {
                let path = entry?.path();
                if path.extension().is_some_and(|extension| extension == "bin")
                    && let Some(id) = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .and_then(|stem| stem.parse().ok())
                {
                    files.insert(id, (path, OnceLock::new()));
                }
            }
        }
        Ok(Self { files, read })
    }

    fn get(&self, continent: i32) -> Option<Arc<T>> {
        let (path, loaded) = self.files.get(&continent)?;
        loaded
            .get_or_init(|| {
                (self.read)(path)
                    .inspect_err(
                        |error| tracing::warn!(%error, path = %path.display(), "Cannot read"),
                    )
                    .ok()
                    .map(Arc::new)
            })
            .clone()
    }
}

struct WorldGeo {
    terrain: Files<ContinentTerrain>,
    collision: Files<ContinentCollision>,
    graphs: Files<PathGraph>,
    /// Search results by continent and whole-unit start and goal.
    found: Mutex<HashMap<(i32, [i32; 6]), Waypoints>>,
}

static GEO: OnceLock<WorldGeo> = OnceLock::new();

#[cfg(test)]
thread_local! {
    /// Set in a test: nothing can walk anywhere.
    pub static WALLED_IN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests of this thread have a wall along this x, which no walk crosses.
    pub static WALL: std::cell::Cell<Option<f32>> = const { std::cell::Cell::new(None) };
}

/// Indexes the terrain, collision and path files under `catalog` once at startup;
/// returns how many continents have terrain, collision and paths.
pub fn install(catalog: &Path) -> io::Result<(usize, usize, usize)> {
    let geo = WorldGeo {
        terrain: Files::index(&catalog.join("terrain"), ContinentTerrain::read)?,
        collision: Files::index(&catalog.join("collision"), ContinentCollision::read)?,
        graphs: Files::index(&catalog.join("paths"), PathGraph::read)?,
        found: Mutex::default(),
    };
    let found = (
        geo.terrain.files.len(),
        geo.collision.files.len(),
        geo.graphs.files.len(),
    );
    if (found.0, found.1) != (0, 0) {
        let _ = GEO.set(geo);
    }
    Ok(found)
}

/// Reads the terrain and collision of `continent` now. Call it before taking a lock under which monsters
/// are placed: large maps take a quarter of a second.
pub fn load(continent: i32) {
    if let Some(geo) = GEO.get() {
        geo.terrain.get(continent);
        geo.collision.get(continent);
    }
}

/// Loads `continent`'s files in the background, so the first query in a zone does not wait
/// for them.
pub fn preload(continent: i32) {
    if let Some(geo) = GEO.get() {
        std::thread::spawn(move || {
            geo.terrain.get(continent);
            geo.collision.get(continent);
            geo.graphs.get(continent);
        });
    }
}

/// Walks `from → to` over the ground. `falling` stops the walk at drops deeper than 50;
/// knockbacks and dashes walk without it.
pub fn walk_reachable(continent: i32, from: [f32; 3], to: [f32; 3], falling: bool) -> Reach {
    #[cfg(test)]
    if WALLED_IN.get() || WALL.get().is_some_and(|x| (from[0] < x) != (to[0] < x)) {
        return Reach {
            reached: false,
            end: from,
        };
    }
    GEO.get().map_or(
        Reach {
            reached: true,
            end: to,
        },
        |geo| geo.with(continent, |ground| ground.walk(from, to, falling)),
    )
}

/// Whether a creature thrown away can be at `to` next ([`Ground::thrown_reaches`]).
pub fn thrown_reaches(continent: i32, from: [f32; 3], to: [f32; 3]) -> bool {
    GEO.get()
        .is_none_or(|geo| geo.with(continent, |ground| ground.thrown_reaches(from, to)))
}

/// The floor height a reported position stands on: the highest floor at most 15 above it,
/// kept only when it is within 16 of the report. `None` where there is no floor or no data.
pub fn snap_z(continent: i32, xyz: [f32; 3]) -> Option<f32> {
    GEO.get()?.with(continent, |ground| ground.snap_z(xyz))
}

/// Where a monster placed at `xyz` stands ([`Ground::settle`]).
pub fn settle(continent: i32, xyz: [f32; 3]) -> [f32; 3] {
    GEO.get()
        .map_or(xyz, |geo| geo.with(continent, |ground| ground.settle(xyz)))
}

/// Whether a reported position has a floor in reach (the highest floor at most 15 above it,
/// however deep); positions reported during an action need one. Always true where the
/// extracted data says nothing.
pub fn floor_in_reach(continent: i32, xyz: [f32; 3]) -> bool {
    GEO.get()
        .is_none_or(|geo| geo.with(continent, |ground| ground.floor_in_reach(xyz)))
}

/// The ground under `xyz`: the highest floor at most 15 above it, however deep. `None` where
/// there is no floor or no data.
pub fn ground_below(continent: i32, [x, y, z]: [f32; 3]) -> Option<f32> {
    GEO.get()?.with(continent, |ground| {
        ground.floor_below(x, y, z + tera_datacenter::terrain::ground::CLIMB)
    })
}

/// What is below somebody who may stand or fly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Footing {
    /// Nothing is known about this place.
    Unknown,
    /// Ground to stand on.
    Ground,
    /// Ground, but far below.
    Air,
    /// No floor at all, over a chasm or something the data lacks.
    Void,
}

/// What is below `xyz`: ground counts up to `depth` below it, and a little above, since the
/// client stands on slopes a bit deeper than the data has them.
pub fn footing(continent: i32, [x, y, z]: [f32; 3], depth: f32) -> Footing {
    const SUNK: f32 = 40.0;
    let Some(geo) = GEO.get() else {
        return Footing::Unknown;
    };
    geo.with(continent, |ground| {
        if !ground.known(x, y) {
            return Footing::Unknown;
        }
        match ground.floor_below(x, y, z + SUNK) {
            Some(floor) if floor >= z - depth => Footing::Ground,
            Some(_) => Footing::Air,
            None => Footing::Void,
        }
    })
}

/// The height of the ground under `target` as an area around `center` sees it
/// ([`tera_datacenter::terrain::ground::Ground::ground_from`]). Without data the target stands
/// on the ground.
pub fn ground_from(continent: i32, center: [f32; 3], target: [f32; 3]) -> f32 {
    GEO.get().map_or(target[2], |geo| {
        geo.with(continent, |ground| ground.ground_from(center, target))
    })
}

/// Whether nothing drawn and no hill stands between two points.
pub fn sees(continent: i32, from: [f32; 3], to: [f32; 3]) -> bool {
    GEO.get()
        .is_none_or(|geo| geo.with(continent, |ground| ground.sees(from, to)))
}

thread_local! {
    /// What is left of the time for path searches, on the thread and for the time of a tick.
    static SEARCH_TIME: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// Path searches of one tick start only while less than this has gone into them (emulator
/// choice). The others wait for the next tick, so that many monsters without a way to their
/// target do not hold up everybody else.
const SEARCH_TIME_PER_TICK: Duration = Duration::from_millis(10);

/// Limits the path searches of this thread until it is dropped.
pub struct SearchLimit;

impl SearchLimit {
    pub fn start() -> Self {
        SEARCH_TIME.set(Some(SEARCH_TIME_PER_TICK));
        Self
    }
}

impl Drop for SearchLimit {
    fn drop(&mut self) {
        SEARCH_TIME.set(None);
    }
}

/// The way from `from` to `to`: the straight walk, else over the continent's path graph, else
/// from a bounded grid search where no graph was built. Without data every way is straight.
pub fn find_path(continent: i32, from: [f32; 3], to: [f32; 3]) -> Search {
    #[cfg(test)]
    if WALLED_IN.get() {
        return Search::NoWay;
    }
    let Some(geo) = GEO.get() else {
        return Search::Found(vec![to]);
    };
    let whole = |xyz: [f32; 3]| xyz.map(|value| value as i32);
    let ([a, b, c], [d, e, f]) = (whole(from), whole(to));
    let key = (continent, [a, b, c, d, e, f]);
    let left = SEARCH_TIME.get();
    if left == Some(Duration::ZERO) && !geo.found.lock().contains_key(&key) {
        return Search::Later;
    }
    let started = Instant::now();
    let found = cached(&geo.found, key, || {
        geo.with(continent, |ground| match geo.graphs.get(continent) {
            Some(graph) => graph.find(ground, from, to),
            None => ground.grid_path(from, to),
        })
    });
    SEARCH_TIME.set(left.map(|left| left.saturating_sub(started.elapsed())));
    found.map_or(Search::NoWay, Search::Found)
}

/// The cached value of `key`, worked out outside the lock when missing.
fn cached<K: Eq + Hash, V: Clone>(
    cache: &Mutex<HashMap<K, V>>,
    key: K,
    work: impl FnOnce() -> V,
) -> V {
    if let Some(known) = cache.lock().get(&key) {
        return known.clone();
    }
    let value = work();
    let mut cache = cache.lock();
    if cache.len() >= CACHED_PATHS {
        cache.clear();
    }
    cache.insert(key, value.clone());
    value
}

impl WorldGeo {
    /// A continent whose collision cannot be read counts as unknown: its terrain alone would
    /// put everybody on a bridge or in a town onto the ground below.
    fn with<R>(&self, continent: i32, query: impl FnOnce(&Ground<'_>) -> R) -> R {
        let collision = self.collision.get(continent);
        if collision.is_none() && self.collision.files.contains_key(&continent) {
            return query(&Ground::default());
        }
        let terrain = self.terrain.get(continent);
        query(&Ground {
            terrain: terrain.as_deref(),
            collision: collision.as_deref(),
        })
    }
}

/// Installs a continent for the tests of this process and returns its ID: a floor at height 0
/// from -2000 to 2000 with a wall 400 high across `x = 1000`, from `y = -200` to 200, and a
/// storey 300 above it from -1500 to -1000 without a way up. A slope of 27 degrees, which rises
/// in none of the eight main directions, has its middle at 1400, 1300 and 200 up. Other
/// continents stay without data.
#[cfg(test)]
pub fn walled_continent() -> i32 {
    use tera_datacenter::terrain::collision::{CollisionMesh, Placement};
    const CONTINENT: i32 = 990_001;
    let quad = |vertices: [[f32; 3]; 4]| CollisionMesh {
        vertices: vertices.to_vec(),
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        invisible: false,
    };
    let floor = quad([
        [-2_000.0, 2_000.0, 0.0],
        [2_000.0, 2_000.0, 0.0],
        [2_000.0, -2_000.0, 0.0],
        [-2_000.0, -2_000.0, 0.0],
    ]);
    let wall = quad([
        [1_000.0, -200.0, 0.0],
        [1_000.0, 200.0, 0.0],
        [1_000.0, 200.0, 400.0],
        [1_000.0, -200.0, 400.0],
    ]);
    let storey = quad([
        [-1_500.0, -1_000.0, 300.0],
        [-1_000.0, -1_000.0, 300.0],
        [-1_000.0, -1_500.0, 300.0],
        [-1_500.0, -1_500.0, 300.0],
    ]);
    let (sin, cos) = std::f32::consts::FRAC_PI_8.sin_cos();
    let slope = quad(
        [
            [-400.0, 400.0],
            [400.0, 400.0],
            [400.0, -400.0],
            [-400.0, -400.0],
        ]
        .map(|[along, across]: [f32; 2]| {
            let x = 1_400.0 + along * cos - across * sin;
            let y = 1_300.0 + along * sin + across * cos;
            [x, y, (along + 400.0) / 2.0]
        }),
    );
    let placed = |mesh| Placement {
        mesh,
        matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0; 3],
    };
    static READY: std::sync::Once = std::sync::Once::new();
    READY.call_once(|| {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir(directory.path().join("collision")).unwrap();
        let file = format!("collision/{CONTINENT}.bin");
        let meshes = vec![floor, wall, storey, slope];
        ContinentCollision::new(meshes, (0..4).map(placed).collect())
            .write(&directory.path().join(file))
            .unwrap();
        assert_eq!(install(directory.path()).unwrap(), (0, 1, 0));
        // Read it before its folder goes.
        assert!(floor_in_reach(CONTINENT, [0.0; 3]));
        assert!(snap_z(CONTINENT, [0.0; 3]).is_some());
    });
    CONTINENT
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_load_once_and_a_broken_one_counts_as_missing() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("5.bin"), "five").unwrap();
        std::fs::write(directory.path().join("6.bin"), "").unwrap();
        std::fs::write(directory.path().join("7.tmp"), "partial").unwrap();
        let files = Files::index(directory.path(), |path| {
            let text = std::fs::read_to_string(path)?;
            if text.is_empty() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(text)
        })
        .unwrap();
        assert_eq!(files.files.len(), 2);
        let first = files.get(5).unwrap();
        assert_eq!(*first, "five");
        assert!(Arc::ptr_eq(&first, &files.get(5).unwrap()));
        assert!(files.get(6).is_none() && files.get(7).is_none());
    }

    #[test]
    fn terrain_without_its_broken_collision_says_nothing() {
        use tera_datacenter::terrain::{ContinentTerrain, TerrainTile};
        let directory = tempfile::tempdir().unwrap();
        let tile = TerrainTile {
            origin: [0.0; 3],
            size: 3,
            spacing: 64.0,
            z_scale: 1.0,
            heights: vec![32_768; 9],
            holes: vec![false; 9],
        };
        for part in ["terrain", "collision"] {
            std::fs::create_dir(directory.path().join(part)).unwrap();
        }
        for continent in [5, 6] {
            ContinentTerrain::from(vec![tile.clone()])
                .write(&directory.path().join(format!("terrain/{continent}.bin")))
                .unwrap();
        }
        std::fs::write(directory.path().join("collision/6.bin"), "broken").unwrap();
        // A terrain file that cannot be read does not keep the server from starting.
        std::fs::write(directory.path().join("terrain/7.bin"), "broken").unwrap();
        let geo = WorldGeo {
            terrain: Files::index(&directory.path().join("terrain"), ContinentTerrain::read)
                .unwrap(),
            collision: Files::index(
                &directory.path().join("collision"),
                ContinentCollision::read,
            )
            .unwrap(),
            graphs: Files::index(&directory.path().join("paths"), PathGraph::read).unwrap(),
            found: Mutex::default(),
        };
        let floor = |continent| geo.with(continent, |ground| ground.snap_z([10.0, 10.0, 5.0]));
        assert_eq!((floor(5), floor(6), floor(7)), (Some(0.0), None, None));
    }

    #[test]
    fn searches_wait_once_the_time_of_a_tick_is_spent() {
        let zone = walled_continent();
        let (from, to) = ([900.0, 7.0, 0.0], [1_100.0, 7.0, 0.0]);
        let limit = SearchLimit::start();
        SEARCH_TIME.set(Some(Duration::ZERO));
        assert_eq!(find_path(zone, from, to), Search::Later);
        // The next tick has time again, and what is known costs none.
        drop(limit);
        let limit = SearchLimit::start();
        assert!(matches!(find_path(zone, from, to), Search::Found(_)));
        assert!(SEARCH_TIME.get().unwrap() < SEARCH_TIME_PER_TICK);
        SEARCH_TIME.set(Some(Duration::ZERO));
        assert!(matches!(find_path(zone, from, to), Search::Found(_)));
        drop(limit);
        assert_eq!(SEARCH_TIME.get(), None);
    }

    #[test]
    fn search_results_are_worked_out_once() {
        let cache = Mutex::default();
        assert_eq!(cached(&cache, 1, || Some(2)), Some(2));
        assert_eq!(cached(&cache, 1, || unreachable!()), Some(2));
        for key in 2..CACHED_PATHS as i32 + 2 {
            cached(&cache, key, || None);
        }
        assert!(cache.lock().len() <= CACHED_PATHS);
    }
}
