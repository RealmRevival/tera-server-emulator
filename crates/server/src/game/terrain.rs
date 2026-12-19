// SPDX-License-Identifier: AGPL-3.0-only
//! World geometry extracted from the client's map packages (`tera-datacenter terrain`): the
//! terrain's ground heights and the static meshes' collision, queried the way the historical
//! server queries its topography.
//!
//! The historical topography is a grid of 16-unit cells, each holding floor layers. A walk
//! advances 15 units at a time; the next floor may be at most 15 above the current height
//! (the highest layer at or below it), at most 50 below unless the move ignores falling, and
//! must leave 50 units of headroom; the walk stops at the last point that passes, and it
//! reached its goal when the final floor is within 16 of the goal's height. Snapping a height
//! takes the highest floor at most 15 above it, however deep. Here the floors are the
//! terrain and the non-steep mesh triangles, and a thin wall the floors would not show is a
//! mesh crossing the way at knee height. Where the extracted data covers nothing (no terrain
//! tile and no mesh), the geometry is unknown and moves pass unchanged.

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

/// Distance a walk advances per step.
const STEP: f32 = 15.0;
/// Highest a walk climbs per step, and the snap's reach above a height.
const CLIMB: f32 = 15.0;
/// Deepest a walk with the falling check steps down.
const DROP: f32 = 50.0;
/// Open space a walk needs above its height.
const HEADROOM: f32 = 50.0;
/// A walk reached its goal when its final floor is closer than this to the goal's height,
/// and a snap keeps the reported height when the floor is farther.
const ARRIVE: f32 = 16.0;
/// The historical walk gives up after this many steps.
const MAX_STEPS: usize = 1_000;
/// Height above the floor where walls are tested: just above the highest climb, so any face
/// taller than a step blocks, as the topography's climb limit does.
const KNEE: f32 = CLIMB + 5.0;
/// Depth a floor search reaches below its start.
const SEARCH_DEPTH: f32 = 20_000.0;
/// A surface steeper than this (normal z below it) is no floor.
const FLOOR_NORMAL_Z: f32 = 0.6;
/// Grid cell and node budget of the path search (emulator choices; the historical server
/// searches its prebuilt path-node graph, which the client does not ship).
const PATH_CELL: f32 = 60.0;
const PATH_NODES: usize = 4_000;

/// Result of a walk: whether it reached the goal and the last point it got to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    pub reached: bool,
    pub end: [f32; 3],
}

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

/// Walks `from → to` like the historical topography (see the module notes). `falling`
/// stops the walk at drops deeper than 50; knockbacks and dashes walk without it.
pub fn walk_reachable(continent: i32, from: [f32; 3], to: [f32; 3], falling: bool) -> Reach {
    GEO.get().map_or(
        Reach {
            reached: true,
            end: to,
        },
        |geo| geo.walk_reachable(continent, from, to, falling),
    )
}

/// The floor height a reported position stands on: the highest floor at most 15 above it,
/// kept only when it is within 16 of the report. `None` where there is no floor or no data.
pub fn snap_z(continent: i32, xyz: [f32; 3]) -> Option<f32> {
    let geo = GEO.get()?;
    let floor = geo.floor_below(continent, xyz[0], xyz[1], xyz[2] + CLIMB)?;
    ((floor - xyz[2]).abs() <= ARRIVE).then_some(floor)
}

/// Waypoints from `from` to `to` around walls (excluding `from`), or `None` when the
/// bounded search finds no way. Like the historical path finder it first tries the
/// straight walk.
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

    /// Whether the extracted data says anything about `(x, y)`.
    fn known(&self, continent: i32, x: f32, y: f32) -> bool {
        self.terrain.covers(continent, x, y)
            || self
                .collision(continent)
                .is_some_and(|collision| collision.covers(x, y))
    }

    /// The highest floor (terrain or non-steep mesh) at or below `top`.
    fn floor_below(&self, continent: i32, x: f32, y: f32, top: f32) -> Option<f32> {
        let terrain = self.terrain.ground_z(continent, x, y).filter(|&z| z <= top);
        let mesh = self.collision(continent).and_then(|collision| {
            let bottom = top - SEARCH_DEPTH;
            let hit = collision.cast([x, y, top], [x, y, bottom])?;
            (hit.normal[2].abs() >= FLOOR_NORMAL_Z).then_some(top + (bottom - top) * hit.fraction)
        });
        match (terrain, mesh) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    /// Whether a mesh closes the space between `low` and `high` above `(x, y)`.
    fn ceiling(&self, continent: i32, x: f32, y: f32, low: f32, high: f32) -> bool {
        high > low
            && self
                .collision(continent)
                .is_some_and(|collision| collision.cast([x, y, low], [x, y, high]).is_some())
    }

    /// Whether a mesh crosses the way between two floor points at knee height above the
    /// higher of them (stepping off an edge does not touch the floor left behind).
    fn wall(&self, continent: i32, from: [f32; 3], to: [f32; 3]) -> bool {
        let z = from[2].max(to[2]) + KNEE;
        self.collision(continent).is_some_and(|collision| {
            collision
                .cast([from[0], from[1], z], [to[0], to[1], z])
                .is_some()
        })
    }

    fn walk_reachable(&self, continent: i32, from: [f32; 3], to: [f32; 3], falling: bool) -> Reach {
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let length = dx.hypot(dy);
        let free = Reach {
            reached: true,
            end: to,
        };
        if length < f32::EPSILON || !self.known(continent, from[0], from[1]) {
            return free;
        }
        let (sx, sy) = (dx / length * STEP, dy / length * STEP);
        let mut at = from;
        for _ in 0..MAX_STEPS {
            let remaining = (to[0] - at[0]).hypot(to[1] - at[1]);
            if remaining < f32::EPSILON {
                return Reach {
                    reached: (to[2] - at[2]).abs() < ARRIVE,
                    end: at,
                };
            }
            let (x, y) = if remaining >= ARRIVE {
                (at[0] + sx, at[1] + sy)
            } else {
                (to[0], to[1])
            };
            if !self.known(continent, x, y) {
                // Past the extracted data: nothing to stop the rest of the walk.
                return Reach {
                    reached: true,
                    end: [to[0], to[1], at[2]],
                };
            }
            let next = self
                .floor_below(continent, x, y, at[2] + CLIMB)
                .filter(|&floor| !falling || floor >= at[2] - DROP)
                .map(|floor| [x, y, floor])
                .filter(|&next| {
                    !self.ceiling(continent, x, y, next[2] + 1.0, at[2] + HEADROOM)
                        && !self.wall(continent, at, next)
                });
            match next {
                Some(next) => at = next,
                None => {
                    return Reach {
                        reached: false,
                        end: at,
                    };
                }
            }
        }
        tracing::debug!(?from, ?to, "walk step count exceeded");
        Reach {
            reached: false,
            end: at,
        }
    }

    /// A* over a [`PATH_CELL`] grid around `from`, each move a walk with the falling check,
    /// smoothed by jumping to the farthest waypoint walkable in a straight line.
    fn find_path(&self, continent: i32, from: [f32; 3], to: [f32; 3]) -> Option<Vec<[f32; 3]>> {
        use std::{cmp::Reverse, collections::BinaryHeap};
        let walk = |a: [f32; 3], b: [f32; 3]| self.walk_reachable(continent, a, b, true);
        if walk(from, to).reached {
            return Some(vec![to]);
        }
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
                let reach = walk(here, target);
                if !reach.reached && next == goal {
                    continue;
                }
                let end = reach.end;
                if (end[0] - target[0]).hypot(end[1] - target[1]) > 1.0 {
                    continue;
                }
                positions.insert(next, end);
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
                .find(|&candidate| walk(at, points[candidate]).reached)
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

    fn quad(corners: [[f32; 3]; 4]) -> CollisionMesh {
        CollisionMesh {
            vertices: corners.to_vec(),
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        }
    }

    /// Continent 5: a 5000-wide floor at z = 0, a 400-wide wall across x = 1000, a block
    /// 200 high from x = 2000 (its face and top), a 10-high step from x = 2500 at y = -700,
    /// and a floor 100 below z = 0 past x = 3000 (a cliff).
    fn geo() -> WorldGeo {
        let meshes = vec![
            quad([
                [-2_000.0, -2_000.0, 0.0],
                [3_000.0, -2_000.0, 0.0],
                [3_000.0, 2_000.0, 0.0],
                [-2_000.0, 2_000.0, 0.0],
            ]),
            quad([
                [1_000.0, -200.0, 0.0],
                [1_000.0, 200.0, 0.0],
                [1_000.0, 200.0, 400.0],
                [1_000.0, -200.0, 400.0],
            ]),
            quad([
                [2_000.0, 500.0, 200.0],
                [2_900.0, 500.0, 200.0],
                [2_900.0, 900.0, 200.0],
                [2_000.0, 900.0, 200.0],
            ]),
            quad([
                [2_000.0, 500.0, 0.0],
                [2_000.0, 900.0, 0.0],
                [2_000.0, 900.0, 200.0],
                [2_000.0, 500.0, 200.0],
            ]),
            quad([
                [2_500.0, -900.0, 10.0],
                [2_900.0, -900.0, 10.0],
                [2_900.0, -500.0, 10.0],
                [2_500.0, -500.0, 10.0],
            ]),
            quad([
                [2_500.0, -900.0, 0.0],
                [2_500.0, -500.0, 0.0],
                [2_500.0, -500.0, 10.0],
                [2_500.0, -900.0, 10.0],
            ]),
            quad([
                [3_000.0, -2_000.0, -100.0],
                [4_000.0, -2_000.0, -100.0],
                [4_000.0, 2_000.0, -100.0],
                [3_000.0, 2_000.0, -100.0],
            ]),
        ];
        let placements = (0..meshes.len() as u32)
            .map(|mesh| Placement {
                mesh,
                matrix: rotation([0, 0, 0]),
                translation: [0.0; 3],
            })
            .collect();
        WorldGeo {
            terrain: WorldTerrain::default(),
            collision_files: HashMap::new(),
            collision: RwLock::new(HashMap::from([(
                5,
                Some(Arc::new(ContinentCollision::new(meshes, placements))),
            )])),
        }
    }

    #[test]
    fn walks_stop_at_walls_ledges_and_cliffs_like_the_topography() {
        let geo = geo();
        // A free walk reaches its goal.
        let free = geo.walk_reachable(5, [0.0, 0.0, 0.0], [300.0, 0.0, 0.0], true);
        assert!(free.reached && free.end == [300.0, 0.0, 0.0], "{free:?}");
        // The wall stops the walk at the last step before it.
        let walled = geo.walk_reachable(5, [800.0, 0.0, 0.0], [1_200.0, 0.0, 0.0], true);
        assert!(
            !walled.reached && walled.end[0] < 1_000.0 && walled.end[0] > 980.0,
            "{walled:?}"
        );
        // A block 200 high is no step; a 10-high step is climbed.
        let ledge = geo.walk_reachable(5, [1_900.0, 700.0, 0.0], [2_100.0, 700.0, 0.0], true);
        assert!(!ledge.reached && ledge.end[0] < 2_000.0, "{ledge:?}");
        let step = geo.walk_reachable(5, [2_400.0, -700.0, 0.0], [2_600.0, -700.0, 10.0], true);
        assert!(
            step.reached && step.end == [2_600.0, -700.0, 10.0],
            "{step:?}"
        );
        // A 100 drop stops a walk with the falling check, not a knockback.
        let edge = geo.walk_reachable(5, [2_950.0, 0.0, 0.0], [3_100.0, 0.0, -100.0], true);
        assert!(!edge.reached && edge.end[0] < 3_000.0, "{edge:?}");
        let pushed = geo.walk_reachable(5, [2_950.0, 0.0, 0.0], [3_100.0, 0.0, -100.0], false);
        assert!(pushed.reached && pushed.end[2] == -100.0, "{pushed:?}");
        // Outside the data nothing is known and the walk passes.
        let unknown = geo.walk_reachable(5, [9_000.0, 0.0, 0.0], [9_500.0, 0.0, 0.0], true);
        assert!(unknown.reached);
    }

    #[test]
    fn heights_snap_to_floors_within_reach() {
        let geo = geo();
        let snap = |xyz: [f32; 3]| {
            let floor = geo.floor_below(5, xyz[0], xyz[1], xyz[2] + CLIMB)?;
            ((floor - xyz[2]).abs() <= ARRIVE).then_some(floor)
        };
        assert_eq!(snap([0.0, 0.0, 10.0]), Some(0.0));
        // On the ledge its top is the floor; far above any floor nothing snaps.
        assert_eq!(snap([2_500.0, 700.0, 205.0]), Some(200.0));
        assert_eq!(snap([0.0, 0.0, 500.0]), None);
    }

    #[test]
    fn paths_lead_around_walls() {
        let geo = geo();
        let path = geo
            .find_path(5, [800.0, 0.0, 0.0], [1_200.0, 0.0, 0.0])
            .expect("a way around the wall");
        assert_eq!(*path.last().unwrap(), [1_200.0, 0.0, 0.0]);
        let mut at = [800.0, 0.0, 0.0];
        for &point in &path {
            assert!(
                geo.walk_reachable(5, at, point, true).reached,
                "{at:?} -> {point:?} is not walkable"
            );
            at = point;
        }
        assert!(path.iter().any(|point| point[1].abs() >= 200.0), "{path:?}");
    }
}
