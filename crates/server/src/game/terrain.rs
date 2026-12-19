// SPDX-License-Identifier: AGPL-3.0-only
//! World geometry extracted from the client's map packages (`tera-datacenter terrain`): the
//! terrain's ground heights and the static meshes' collision. The server keeps the actors it
//! moves on floors, stops them at walls, leads them around walls and rejects movement reports
//! that fall through the ground. Without the extracted files every query answers `None` and
//! nothing changes.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use parking_lot::RwLock;
use tera_datacenter::terrain::{WorldTerrain, collision::ContinentCollision};

struct WorldGeo {
    terrain: WorldTerrain,
    /// Each continent's collision file; a continent loads on first use (or on zone entry,
    /// see [`preload`]), since all of them together take more than a gigabyte.
    collision_files: HashMap<i32, PathBuf>,
    collision: RwLock<HashMap<i32, Option<Arc<ContinentCollision>>>>,
}

static GEO: OnceLock<WorldGeo> = OnceLock::new();

/// How far from the terrain an actor still counts as standing on it, for the fall-through
/// check (emulator choice).
pub const STICK: f32 = 60.0;
/// How high a step an actor climbs, and how far below it a floor still catches it.
const STEP_UP: f32 = 60.0;
const DROP: f32 = 300.0;
/// Height above the feet where walls are tested, so floors and kerbs do not block.
const KNEE: f32 = 50.0;
/// A surface steeper than this (normal z below it) is a wall.
const WALL_NORMAL_Z: f32 = 0.6;
/// Distance kept from a wall that stops a move.
const WALL_GAP: f32 = 20.0;
/// Grid cell and node budget of the path search (emulator choices: about a 1,900-unit
/// radius around the start).
const PATH_CELL: f32 = 60.0;
const PATH_NODES: usize = 4_000;

/// Loads the terrain and indexes the collision files under `catalog` once at startup;
/// returns what it found (continents with terrain, with collision).
pub fn install(catalog: &Path) -> std::io::Result<(usize, usize)> {
    let terrain = WorldTerrain::load(catalog)?;
    let mut collision_files = HashMap::new();
    if let Ok(entries) = std::fs::read_dir(catalog.join("collision")) {
        for entry in entries {
            let path = entry?.path();
            if let Some(id) = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .and_then(|stem| stem.parse().ok())
            {
                collision_files.insert(id, path);
            }
        }
    }
    let found = (terrain.continents(), collision_files.len());
    if found != (0, 0) {
        let _ = GEO.set(WorldGeo {
            terrain,
            collision_files,
            collision: RwLock::default(),
        });
    }
    Ok(found)
}

/// Loads `continent`'s collision in the background, so the first query in a zone does not
/// wait for the file.
pub fn preload(continent: i32) {
    let Some(geo) = GEO.get() else {
        return;
    };
    if geo.collision_files.contains_key(&continent)
        && !geo.collision.read().contains_key(&continent)
    {
        std::thread::spawn(move || {
            geo.collision(continent);
        });
    }
}

/// The terrain height of `continent` at `(x, y)` (`None` in holes and off the tiles).
pub fn ground_z(continent: i32, x: f32, y: f32) -> Option<f32> {
    GEO.get()?.terrain.ground_z(continent, x, y)
}

/// `to`, or the last point before a wall on the way there, settled on the floor.
pub fn clip(continent: i32, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    GEO.get().map_or(to, |geo| geo.clip(continent, from, to))
}

/// One step `from → to` for an actor walking: straight when the way is free, otherwise
/// along the wall (the step turned up to a right angle either side), otherwise none.
pub fn walk(continent: i32, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
    GEO.get().map_or(to, |geo| geo.walk(continent, from, to))
}

/// Whether a wall stands between `from` and `to`.
pub fn blocked(continent: i32, from: [f32; 3], to: [f32; 3]) -> bool {
    GEO.get()
        .is_some_and(|geo| geo.wall(continent, from, to).is_some())
}

/// Waypoints from `from` to `to` around walls (excluding `from`), or `None` when the
/// bounded search finds no way.
pub fn find_path(continent: i32, from: [f32; 3], to: [f32; 3]) -> Option<Vec<[f32; 3]>> {
    GEO.get()?.find_path(continent, from, to)
}

impl WorldGeo {
    fn collision(&self, continent: i32) -> Option<Arc<ContinentCollision>> {
        if let Some(loaded) = self.collision.read().get(&continent) {
            return loaded.clone();
        }
        let path = self.collision_files.get(&continent)?;
        let loaded = match ContinentCollision::read(path) {
            Ok(collision) => Some(Arc::new(collision)),
            Err(error) => {
                tracing::warn!(%error, continent, "Cannot read collision");
                None
            }
        };
        self.collision.write().insert(continent, loaded.clone());
        loaded
    }

    /// The highest floor (terrain or mesh) at most a step above `xyz` and at most [`DROP`]
    /// below it.
    fn floor_z(&self, continent: i32, xyz: [f32; 3]) -> Option<f32> {
        let top = xyz[2] + STEP_UP;
        let bottom = xyz[2] - DROP;
        let terrain = self
            .terrain
            .ground_z(continent, xyz[0], xyz[1])
            .filter(|&z| (bottom..=top).contains(&z));
        let mesh = self.collision(continent).and_then(|collision| {
            let hit = collision.cast([xyz[0], xyz[1], top], [xyz[0], xyz[1], bottom])?;
            (hit.normal[2].abs() >= WALL_NORMAL_Z).then_some(top + (bottom - top) * hit.fraction)
        });
        match (terrain, mesh) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    /// `xyz` placed on the floor under it, when there is one within reach.
    fn settle(&self, continent: i32, xyz: [f32; 3]) -> [f32; 3] {
        self.floor_z(continent, xyz)
            .map_or(xyz, |z| [xyz[0], xyz[1], z])
    }

    /// Where a wall stops the move `from → to`, as the fraction of the way travelled.
    fn wall(&self, continent: i32, from: [f32; 3], to: [f32; 3]) -> Option<f32> {
        let hit = self.collision(continent)?.cast(
            [from[0], from[1], from[2] + KNEE],
            [to[0], to[1], to[2] + KNEE],
        )?;
        (hit.normal[2].abs() < WALL_NORMAL_Z).then_some(hit.fraction)
    }

    fn clip(&self, continent: i32, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
        let Some(fraction) = self.wall(continent, from, to) else {
            return self.settle(continent, to);
        };
        let length = (to[0] - from[0]).hypot(to[1] - from[1]).max(1.0);
        let kept = (fraction - WALL_GAP / length).max(0.0);
        self.settle(
            continent,
            std::array::from_fn(|axis| from[axis] + (to[axis] - from[axis]) * kept),
        )
    }

    fn walk(&self, continent: i32, from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
        if self.wall(continent, from, to).is_none() {
            return self.settle(continent, to);
        }
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        for degrees in [45.0f32, -45.0, 90.0, -90.0] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let turned = [
                from[0] + dx * cos - dy * sin,
                from[1] + dx * sin + dy * cos,
                to[2],
            ];
            if self.wall(continent, from, turned).is_none() {
                return self.settle(continent, turned);
            }
        }
        from
    }

    /// A* over a [`PATH_CELL`] grid around `from`, each move checked against the walls, then
    /// smoothed by jumping to the farthest waypoint in plain sight.
    fn find_path(&self, continent: i32, from: [f32; 3], to: [f32; 3]) -> Option<Vec<[f32; 3]>> {
        use std::{cmp::Reverse, collections::BinaryHeap};
        let cell_of = |xyz: [f32; 3]| {
            (
                ((xyz[0] - from[0]) / PATH_CELL).round() as i32,
                ((xyz[1] - from[1]) / PATH_CELL).round() as i32,
            )
        };
        let goal = cell_of(to);
        let estimate = |(ax, ay): (i32, i32), (bx, by): (i32, i32)| {
            let (dx, dy) = ((ax - bx).abs() as f32, (ay - by).abs() as f32);
            dx.max(dy) + (std::f32::consts::SQRT_2 - 1.0) * dx.min(dy)
        };
        let mut positions: HashMap<(i32, i32), [f32; 3]> = HashMap::from([((0, 0), from)]);
        let mut cost: HashMap<(i32, i32), f32> = HashMap::from([((0, 0), 0.0)]);
        let mut parent: HashMap<(i32, i32), (i32, i32)> = HashMap::new();
        // Costs are scaled to integers for the heap.
        let mut open =
            BinaryHeap::from([Reverse(((estimate((0, 0), goal) * 100.0) as u32, (0, 0)))]);
        let mut expanded = 0;
        while let Some(Reverse((_, cell))) = open.pop() {
            if cell == goal {
                break;
            }
            expanded += 1;
            if expanded > PATH_NODES {
                return None;
            }
            let here = positions[&cell];
            for (dx, dy) in [
                (1, 0),
                (-1, 0),
                (0, 1),
                (0, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
                (-1, -1),
            ] {
                let next = (cell.0 + dx, cell.1 + dy);
                let step = if dx != 0 && dy != 0 {
                    std::f32::consts::SQRT_2
                } else {
                    1.0
                };
                let total = cost[&cell] + step;
                if cost.get(&next).is_some_and(|&known| known <= total) {
                    continue;
                }
                let target = if next == goal {
                    to
                } else {
                    [
                        from[0] + next.0 as f32 * PATH_CELL,
                        from[1] + next.1 as f32 * PATH_CELL,
                        here[2],
                    ]
                };
                if self.wall(continent, here, target).is_some() {
                    continue;
                }
                positions.insert(next, self.settle(continent, target));
                cost.insert(next, total);
                parent.insert(next, cell);
                open.push(Reverse((
                    ((total + estimate(next, goal)) * 100.0) as u32,
                    next,
                )));
            }
        }
        if !parent.contains_key(&goal) {
            return None;
        }
        let mut cells = vec![goal];
        while let Some(&previous) = parent.get(cells.last().unwrap()) {
            if previous == (0, 0) {
                break;
            }
            cells.push(previous);
        }
        cells.reverse();
        let points: Vec<[f32; 3]> = cells.iter().map(|cell| positions[cell]).collect();
        let mut path = Vec::new();
        let mut at = from;
        let mut index = 0;
        while index < points.len() {
            let farthest = (index..points.len())
                .rev()
                .find(|&candidate| self.wall(continent, at, points[candidate]).is_none())
                .unwrap_or(index);
            at = points[farthest];
            path.push(at);
            index = farthest + 1;
        }
        Some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_datacenter::terrain::collision::{CollisionMesh, Placement, rotation};

    /// Continent 5 with a 400-wide wall across x = 1000 and a 200×200 platform at z = 300
    /// around (2000, 0).
    fn geo() -> WorldGeo {
        let wall = CollisionMesh {
            vertices: vec![
                [1_000.0, -200.0, 0.0],
                [1_000.0, 200.0, 0.0],
                [1_000.0, 200.0, 400.0],
                [1_000.0, -200.0, 400.0],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let platform = CollisionMesh {
            vertices: vec![
                [1_900.0, -100.0, 300.0],
                [2_100.0, -100.0, 300.0],
                [2_100.0, 100.0, 300.0],
                [1_900.0, 100.0, 300.0],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let placement = |mesh| Placement {
            mesh,
            matrix: rotation([0, 0, 0]),
            translation: [0.0; 3],
        };
        let collision =
            ContinentCollision::new(vec![wall, platform], vec![placement(0), placement(1)]);
        WorldGeo {
            terrain: WorldTerrain::default(),
            collision_files: HashMap::new(),
            collision: RwLock::new(HashMap::from([(5, Some(Arc::new(collision)))])),
        }
    }

    #[test]
    fn walls_stop_moves_and_floors_catch_actors() {
        let geo = geo();
        // A dash through the wall stops just before it.
        let stopped = geo.clip(5, [800.0, 0.0, 0.0], [1_200.0, 0.0, 0.0]);
        assert!((stopped[0] - 980.0).abs() < 1.0, "stopped at {stopped:?}");
        // A step into the wall at an angle slides along it instead.
        let slid = geo.walk(5, [990.0, 0.0, 0.0], [1_010.0, 10.0, 0.0]);
        assert!(slid[0] < 1_000.0 && slid[1] > 0.0, "slid to {slid:?}");
        // Away from the wall the step goes straight.
        assert_eq!(
            geo.walk(5, [0.0, 0.0, 0.0], [30.0, 0.0, 0.0]),
            [30.0, 0.0, 0.0]
        );
        // An actor just above the platform lands on it; one far below it does not.
        assert_eq!(geo.settle(5, [2_000.0, 0.0, 340.0]), [2_000.0, 0.0, 300.0]);
        assert_eq!(geo.settle(5, [2_000.0, 0.0, 0.0]), [2_000.0, 0.0, 0.0]);
    }

    #[test]
    fn paths_lead_around_walls() {
        let geo = geo();
        let path = geo
            .find_path(5, [800.0, 0.0, 0.0], [1_200.0, 0.0, 0.0])
            .expect("a way around the wall");
        assert_eq!(*path.last().unwrap(), [1_200.0, 0.0, 0.0]);
        // Every leg is free of the wall, and the way bends past one of its ends.
        let mut at = [800.0, 0.0, 0.0];
        for &point in &path {
            assert!(
                geo.wall(5, at, point).is_none(),
                "{at:?} -> {point:?} crosses the wall"
            );
            at = point;
        }
        assert!(path.iter().any(|point| point[1].abs() >= 200.0), "{path:?}");
    }
}
