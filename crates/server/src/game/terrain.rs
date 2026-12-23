// SPDX-License-Identifier: AGPL-3.0-only
//! World geometry extracted from the client's map packages: terrain heights and mesh collision
//! (`tera-datacenter terrain`) and the path graphs built from them (`tera-datacenter paths`).
//! The movement rules live in [`tera_datacenter::terrain::ground`]; this module loads each
//! continent's files on first use and answers the server's queries. Without extracted data
//! every move passes unchanged.

use std::{
    collections::HashMap,
    hash::Hash,
    io,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use parking_lot::{Mutex, RwLock};
pub use tera_datacenter::terrain::ground::Reach;
use tera_datacenter::terrain::{
    WorldTerrain, collision::ContinentCollision, ground::Ground, paths::PathGraph,
};

/// Search results kept before the cache starts over.
const CACHED_PATHS: usize = 4_096;

type Waypoints = Option<Vec<[f32; 3]>>;

/// One file per continent, each read on first use (or on zone entry, see [`preload`]), since
/// all of them together take gigabytes.
struct Files<T> {
    paths: HashMap<i32, PathBuf>,
    loaded: RwLock<HashMap<i32, Option<Arc<T>>>>,
    read: fn(&Path) -> io::Result<T>,
}

impl<T> Files<T> {
    fn index(directory: &Path, read: fn(&Path) -> io::Result<T>) -> io::Result<Self> {
        let mut paths = HashMap::new();
        if let Ok(entries) = std::fs::read_dir(directory) {
            for entry in entries {
                let path = entry?.path();
                if path.extension().is_some_and(|extension| extension == "bin")
                    && let Some(id) = path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .and_then(|stem| stem.parse().ok())
                {
                    paths.insert(id, path);
                }
            }
        }
        Ok(Self {
            paths,
            loaded: RwLock::default(),
            read,
        })
    }

    fn get(&self, continent: i32) -> Option<Arc<T>> {
        if let Some(loaded) = self.loaded.read().get(&continent) {
            return loaded.clone();
        }
        let path = self.paths.get(&continent)?;
        let loaded = (self.read)(path)
            .inspect_err(|error| tracing::warn!(%error, path = %path.display(), "Cannot read"))
            .ok()
            .map(Arc::new);
        self.loaded.write().insert(continent, loaded.clone());
        loaded
    }
}

struct WorldGeo {
    terrain: WorldTerrain,
    collision: Files<ContinentCollision>,
    graphs: Files<PathGraph>,
    /// Search results by continent and whole-unit start and goal.
    found: Mutex<HashMap<(i32, [i32; 6]), Waypoints>>,
}

static GEO: OnceLock<WorldGeo> = OnceLock::new();

/// Loads the terrain and indexes the collision and path files under `catalog` once at startup;
/// returns how many continents have terrain, collision and paths.
pub fn install(catalog: &Path) -> io::Result<(usize, usize, usize)> {
    let geo = WorldGeo {
        terrain: WorldTerrain::load(catalog)?,
        collision: Files::index(&catalog.join("collision"), ContinentCollision::read)?,
        graphs: Files::index(&catalog.join("paths"), PathGraph::read)?,
        found: Mutex::default(),
    };
    let found = (
        geo.terrain.continents(),
        geo.collision.paths.len(),
        geo.graphs.paths.len(),
    );
    if (found.0, found.1) != (0, 0) {
        let _ = GEO.set(geo);
    }
    Ok(found)
}

/// Loads `continent`'s files in the background, so the first query in a zone does not wait
/// for them.
pub fn preload(continent: i32) {
    if let Some(geo) = GEO.get() {
        std::thread::spawn(move || {
            geo.collision.get(continent);
            geo.graphs.get(continent);
        });
    }
}

/// Walks `from → to` over the ground. `falling` stops the walk at drops deeper than 50;
/// knockbacks and dashes walk without it.
pub fn walk_reachable(continent: i32, from: [f32; 3], to: [f32; 3], falling: bool) -> Reach {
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

/// Waypoints from `from` to `to` (excluding `from`), or `None` when there is no way: the
/// straight walk, else the continent's path graph, else a bounded grid search where no graph
/// was built.
pub fn find_path(continent: i32, from: [f32; 3], to: [f32; 3]) -> Waypoints {
    let geo = GEO.get()?;
    let whole = |xyz: [f32; 3]| xyz.map(|value| value as i32);
    let ([a, b, c], [d, e, f]) = (whole(from), whole(to));
    cached(&geo.found, (continent, [a, b, c, d, e, f]), || {
        geo.with(continent, |ground| match geo.graphs.get(continent) {
            Some(graph) => graph.find(ground, from, to),
            None => ground.grid_path(from, to),
        })
    })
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
    fn with<R>(&self, continent: i32, query: impl FnOnce(&Ground<'_>) -> R) -> R {
        let collision = self.collision.get(continent);
        query(&Ground {
            terrain: self.terrain.continent(continent),
            collision: collision.as_deref(),
        })
    }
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
        assert_eq!(files.paths.len(), 2);
        let first = files.get(5).unwrap();
        assert_eq!(*first, "five");
        assert!(Arc::ptr_eq(&first, &files.get(5).unwrap()));
        assert!(files.get(6).is_none() && files.get(7).is_none());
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
