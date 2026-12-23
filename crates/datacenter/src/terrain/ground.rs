// SPDX-License-Identifier: AGPL-3.0-only
//! Ground queries over one continent's extracted geometry, shared by the server's movement and
//! the path generator.
//!
//! A walk
//! advances 15 units at a time; the next floor may be at most 15 above the current height
//! (the highest layer at or below it), at most 50 below unless the move ignores falling, and
//! must leave 50 units of headroom; the walk stops at the last point that passes, and it
//! reached its goal when the final floor is within 16 of the goal's height. Snapping a height
//! takes the highest floor at most 15 above it, however deep. Here the floors are the
//! terrain and the mesh surfaces facing up, and a thin wall the floors would not show is a
//! mesh crossing the way just above the higher floor. Where the extracted data covers nothing
//! (no terrain tile and no mesh), the geometry is unknown and moves pass unchanged.

use std::collections::HashMap;

use super::{ContinentTerrain, collision::ContinentCollision};

/// Distance a walk advances per step.
pub const STEP: f32 = 15.0;
/// Highest a walk climbs per step, and the snap's reach above a height.
pub const CLIMB: f32 = 15.0;
/// Deepest a walk with the falling check steps down.
pub const DROP: f32 = 50.0;
/// Open space a walk needs above its height.
pub const HEADROOM: f32 = 50.0;
/// A walk reached its goal when its final floor is closer than this to the goal's height,
/// and a snap keeps the reported height when the floor is farther.
pub const ARRIVE: f32 = 16.0;
/// A walk gives up after this many steps.
const MAX_STEPS: usize = 1_000;
/// How steeply the ground may rise from the center of an area to a target that cannot be
/// walked to from there.
const RISE: f32 = 0.75;
/// Height above the higher floor where walls are tested: just above the highest climb, so
/// any face taller than a step blocks.
pub const KNEE: f32 = CLIMB + 5.0;
/// Distance between the points of a line of sight tested against the terrain (half its
/// vertex spacing).
const SIGHT_STEP: f32 = 32.0;
/// Farthest a creature moves up or down to a floor it can stand on when it is placed
/// (emulator choice).
const SETTLE: f32 = 300.0;
/// Depth a floor search reaches below its start.
const SEARCH_DEPTH: f32 = 20_000.0;
/// Any surface facing up is a floor, however steep: the climb limit alone keeps walks off
/// slopes. This only leaves out vertical faces.
const FLOOR_NORMAL_Z: f32 = 0.01;
/// Grid cell and node budget of the fallback path search for continents without a path graph
/// (emulator choices).
const PATH_CELL: f32 = 60.0;
const PATH_NODES: usize = 4_000;

/// Result of a walk: whether it reached the goal and the last point it got to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    pub reached: bool,
    pub end: [f32; 3],
}

/// One continent's terrain and collision, either of which may be missing.
#[derive(Clone, Copy, Default)]
pub struct Ground<'a> {
    pub terrain: Option<&'a ContinentTerrain>,
    pub collision: Option<&'a ContinentCollision>,
}

impl Ground<'_> {
    /// Whether the extracted data says anything about `(x, y)`.
    pub fn known(&self, x: f32, y: f32) -> bool {
        self.terrain.is_some_and(|terrain| terrain.covers(x, y))
            || self
                .collision
                .is_some_and(|collision| collision.covers(x, y))
    }

    /// The highest floor (terrain or a mesh surface facing up) at or below `top`.
    pub fn floor_below(&self, x: f32, y: f32, top: f32) -> Option<f32> {
        self.floor_within(x, y, top, top - SEARCH_DEPTH)
    }

    /// The highest floor between `top` and `bottom`.
    pub fn floor_within(&self, x: f32, y: f32, top: f32, bottom: f32) -> Option<f32> {
        let terrain = self
            .terrain
            .into_iter()
            .flat_map(|terrain| terrain.heights(x, y))
            .filter(|&z| z <= top && z >= bottom)
            .reduce(f32::max);
        let mesh = self.collision.and_then(|collision| {
            let hit = collision.cast_where([x, y, top], [x, y, bottom], |normal| {
                normal[2] >= FLOOR_NORMAL_Z
            })?;
            Some(top + (bottom - top) * hit.fraction)
        });
        match (terrain, mesh) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    /// The floors of the column at `(x, y)`, highest first, each with the height where the
    /// open space above it ends: the nearest underside or open sheet, or the terrain overhead.
    /// A floor inside a solid (more tops than undersides of solids above it) has no open space
    /// and is left out.
    pub fn layers(&self, x: f32, y: f32) -> Vec<(f32, f32)> {
        let terrain: Vec<f32> = self
            .terrain
            .map(|terrain| terrain.heights(x, y).collect())
            .unwrap_or_default();
        let surfaces = self
            .collision
            .map(|collision| collision.column(x, y))
            .unwrap_or_default();
        let mut floors: Vec<f32> = surfaces
            .iter()
            .filter(|surface| surface.facing >= FLOOR_NORMAL_Z)
            .map(|surface| surface.z)
            .chain(terrain.iter().copied())
            .collect();
        floors.sort_unstable_by(|a, b| b.total_cmp(a));
        floors.dedup_by(|below, above| *above - *below < 1.0);
        floors
            .into_iter()
            .filter_map(|floor| {
                let (mut depth, mut ceiling) = (0, f32::INFINITY);
                for above in surfaces.iter().filter(|above| above.z > floor + 1.0) {
                    if above.solid {
                        depth += if above.facing > 0.0 { 1 } else { -1 };
                    }
                    if above.facing < 0.0 || !above.solid {
                        ceiling = ceiling.min(above.z);
                    }
                }
                let overhead = terrain.iter().copied().filter(|&z| z > floor + 1.0);
                (depth <= 0).then(|| (floor, overhead.fold(ceiling, f32::min)))
            })
            .collect()
    }

    /// Whether `to` can be seen from `from`: nothing drawn stands between, and the terrain
    /// does not rise into the line (seen from above it; caves run below).
    pub fn sees(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        if self
            .collision
            .is_some_and(|collision| collision.hides(from, to))
        {
            return false;
        }
        let Some(terrain) = self.terrain else {
            return true;
        };
        let buried = |[x, y, z]: [f32; 3]| terrain.ground_z(x, y).is_some_and(|top| top > z);
        if buried(from) || buried(to) {
            return true;
        }
        let steps = ((to[0] - from[0]).hypot(to[1] - from[1]) / SIGHT_STEP) as usize;
        (1..=steps).all(|step| {
            let t = step as f32 / (steps + 1) as f32;
            !buried(std::array::from_fn(|axis| {
                from[axis] + (to[axis] - from[axis]) * t
            }))
        })
    }

    /// Whether a mesh closes the space between `low` and `high` above `(x, y)`.
    pub fn ceiling(&self, x: f32, y: f32, low: f32, high: f32) -> bool {
        high > low
            && self
                .collision
                .is_some_and(|collision| collision.cast([x, y, low], [x, y, high]).is_some())
    }

    /// Whether a mesh crosses the way between two floor points just above the higher of them
    /// (stepping off an edge does not touch the floor left behind).
    pub fn wall(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        let z = from[2].max(to[2]) + KNEE;
        self.collision.is_some_and(|collision| {
            collision
                .cast([from[0], from[1], z], [to[0], to[1], z])
                .is_some()
        })
    }

    /// The floor height a reported position stands on: the highest floor at most 15 above it,
    /// kept only when it is within 16 of the report.
    pub fn snap_z(&self, [x, y, z]: [f32; 3]) -> Option<f32> {
        let floor = self.floor_below(x, y, z + CLIMB)?;
        ((floor - z).abs() <= ARRIVE).then_some(floor)
    }

    /// Where a creature placed at `xyz` stands: there when a walk can start from it, else on the
    /// nearest floor above or below with room to stand.
    pub fn settle(&self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        if self.floor_within(x, y, z + CLIMB, z - DROP).is_some() {
            return [x, y, z];
        }
        let floors = self.layers(x, y).into_iter();
        let nearest = floors
            .filter(|&(floor, top)| top - floor > HEADROOM && (floor - z).abs() <= SETTLE)
            .map(|(floor, _)| floor)
            .min_by(|a, b| (a - z).abs().total_cmp(&(b - z).abs()));
        [x, y, nearest.unwrap_or(z)]
    }

    /// Whether a position has a floor in reach (the highest floor at most 15 above it, however
    /// deep). Always true where the extracted data says nothing.
    pub fn floor_in_reach(&self, [x, y, z]: [f32; 3]) -> bool {
        !self.known(x, y) || self.floor_below(x, y, z + CLIMB).is_some()
    }

    /// Whether a creature thrown away can be at `to` next: no wall stands between, and there is
    /// a floor below it, however deep.
    pub fn thrown_reaches(&self, from: [f32; 3], to: [f32; 3]) -> bool {
        !self.wall(from, to) && self.floor_in_reach(to)
    }

    /// Walks `from → to` by the rules in the module notes. `falling`
    /// stops the walk at drops deeper than 50; knockbacks and dashes walk without it.
    pub fn walk(&self, from: [f32; 3], to: [f32; 3], falling: bool) -> Reach {
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let length = dx.hypot(dy);
        let free = Reach {
            reached: true,
            end: to,
        };
        if !self.known(from[0], from[1]) {
            return free;
        }
        if length < f32::EPSILON {
            // Straight up or down is no walk, but nothing on the ground stops it either.
            return Reach {
                reached: (to[2] - from[2]).abs() < ARRIVE,
                end: to,
            };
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
            if !self.known(x, y) {
                // Past the extracted data: nothing to stop the rest of the walk.
                return Reach {
                    reached: true,
                    end: [to[0], to[1], at[2]],
                };
            }
            let next = self
                .floor_below(x, y, at[2] + CLIMB)
                .filter(|&floor| !falling || floor >= at[2] - DROP)
                .map(|floor| [x, y, floor])
                .filter(|&next| {
                    !self.ceiling(x, y, next[2] + 1.0, at[2] + HEADROOM) && !self.wall(at, next)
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
        Reach {
            reached: false,
            end: at,
        }
    }

    /// The height of the ground under `target` as an area around `center` sees it: the floor a
    /// walk from the center arrives on, however deep it falls on the way. Where something stops
    /// the walk, the highest floor below a line that rises with [`RISE`] from the center, else
    /// the height of the center.
    pub fn ground_from(&self, center: [f32; 3], target: [f32; 3]) -> f32 {
        let end = self.walk(center, target, false).end;
        if (end[0], end[1]) == (target[0], target[1]) {
            return end[2];
        }
        let across = (target[0] - center[0]).hypot(target[1] - center[1]);
        let line = center[2] + across * RISE;
        self.floor_below(target[0], target[1], line + CLIMB)
            .unwrap_or(center[2])
    }

    /// The fallback path search for continents without a path graph: A* over a 60-unit grid
    /// around `from`, each move a walk with the falling check, smoothed by jumping to the
    /// farthest waypoint walkable in a straight line. Waypoints exclude `from`.
    pub fn grid_path(&self, from: [f32; 3], to: [f32; 3]) -> Option<Vec<[f32; 3]>> {
        use std::{cmp::Reverse, collections::BinaryHeap};
        let walk = |a: [f32; 3], b: [f32; 3]| self.walk(a, b, true);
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
pub(crate) mod tests {
    use super::*;
    use crate::terrain::collision::{CollisionMesh, Placement, rotation};

    fn quad(corners: [[f32; 3]; 4]) -> CollisionMesh {
        CollisionMesh {
            vertices: corners.to_vec(),
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            invisible: false,
        }
    }

    /// Floors wind clockwise seen from above, like UE3 front faces. A 5000-wide floor at z = 0, a 400-wide wall across x = 1000, a block 200 high from
    /// x = 2000 (its face and top), a 10-high step from x = 2500 at y = -700, and a floor 100
    /// below z = 0 past x = 3000 (a cliff).
    pub(crate) fn fixture() -> ContinentCollision {
        let meshes = vec![
            quad([
                [-2_000.0, 2_000.0, 0.0],
                [3_000.0, 2_000.0, 0.0],
                [3_000.0, -2_000.0, 0.0],
                [-2_000.0, -2_000.0, 0.0],
            ]),
            quad([
                [1_000.0, -200.0, 0.0],
                [1_000.0, 200.0, 0.0],
                [1_000.0, 200.0, 400.0],
                [1_000.0, -200.0, 400.0],
            ]),
            quad([
                [2_000.0, 900.0, 200.0],
                [2_900.0, 900.0, 200.0],
                [2_900.0, 500.0, 200.0],
                [2_000.0, 500.0, 200.0],
            ]),
            quad([
                [2_000.0, 500.0, 0.0],
                [2_000.0, 900.0, 0.0],
                [2_000.0, 900.0, 200.0],
                [2_000.0, 500.0, 200.0],
            ]),
            quad([
                [2_500.0, -500.0, 10.0],
                [2_900.0, -500.0, 10.0],
                [2_900.0, -900.0, 10.0],
                [2_500.0, -900.0, 10.0],
            ]),
            quad([
                [2_500.0, -900.0, 0.0],
                [2_500.0, -500.0, 0.0],
                [2_500.0, -500.0, 10.0],
                [2_500.0, -900.0, 10.0],
            ]),
            quad([
                [3_000.0, 2_000.0, -100.0],
                [4_000.0, 2_000.0, -100.0],
                [4_000.0, -2_000.0, -100.0],
                [3_000.0, -2_000.0, -100.0],
            ]),
        ];
        let placements = (0..meshes.len() as u32)
            .map(|mesh| Placement {
                mesh,
                matrix: rotation([0, 0, 0]),
                translation: [0.0; 3],
            })
            .collect();
        ContinentCollision::new(meshes, placements)
    }

    #[test]
    fn walks_stop_at_walls_ledges_and_cliffs_like_the_topography() {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        let free = ground.walk([0.0, 0.0, 0.0], [300.0, 0.0, 0.0], true);
        assert!(free.reached && free.end == [300.0, 0.0, 0.0], "{free:?}");
        // The wall stops the walk at the last step before it.
        let walled = ground.walk([800.0, 0.0, 0.0], [1_200.0, 0.0, 0.0], true);
        assert!(
            !walled.reached && walled.end[0] < 1_000.0 && walled.end[0] > 980.0,
            "{walled:?}"
        );
        // A block 200 high is no step; a 10-high step is climbed.
        let ledge = ground.walk([1_900.0, 700.0, 0.0], [2_100.0, 700.0, 0.0], true);
        assert!(!ledge.reached && ledge.end[0] < 2_000.0, "{ledge:?}");
        let step = ground.walk([2_400.0, -700.0, 0.0], [2_600.0, -700.0, 10.0], true);
        assert!(
            step.reached && step.end == [2_600.0, -700.0, 10.0],
            "{step:?}"
        );
        // A 100 drop stops a walk with the falling check, not a knockback.
        let edge = ground.walk([2_950.0, 0.0, 0.0], [3_100.0, 0.0, -100.0], true);
        assert!(!edge.reached && edge.end[0] < 3_000.0, "{edge:?}");
        let pushed = ground.walk([2_950.0, 0.0, 0.0], [3_100.0, 0.0, -100.0], false);
        assert!(pushed.reached && pushed.end[2] == -100.0, "{pushed:?}");
        // Outside the data nothing is known and the walk passes.
        assert!(
            ground
                .walk([9_000.0, 0.0, 0.0], [9_500.0, 0.0, 0.0], true)
                .reached
        );
    }

    #[test]
    fn an_area_finds_the_ground_by_walking_or_below_a_rising_line() {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        let under = |center: [f32; 3], x, y, z, floor: f32| {
            let found = ground.ground_from(center, [x, y, z]);
            assert!((found - floor).abs() < 0.01, "{x}: {found}");
        };
        // A jumper is above the floor the walk arrives on, also past a cliff.
        under([0.0; 3], 600.0, 0.0, 70.0, 0.0);
        under([2_950.0, 0.0, 0.0], 3_100.0, 0.0, 0.0, -100.0);
        // The block 200 high stops the walk: from far away its top lies below the line, from
        // near its foot it does not, and the floor below it counts.
        under([1_700.0, 700.0, 0.0], 2_100.0, 700.0, 200.0, 200.0);
        under([1_950.0, 700.0, 0.0], 2_100.0, 700.0, 200.0, 0.0);
        // Behind a wall the floor is found all the same.
        under([800.0, 0.0, 0.0], 1_200.0, 0.0, 0.0, 0.0);
    }

    #[test]
    fn a_thrown_creature_falls_over_edges_but_not_through_walls_or_floors() {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        assert!(ground.thrown_reaches([900.0, 0.0, 0.0], [980.0, 0.0, 0.0]));
        assert!(!ground.thrown_reaches([980.0, 0.0, 0.0], [1_020.0, 0.0, 0.0]));
        // Past the edge, on the way down and at the bottom; not below it.
        for z in [0.0, -60.0, -100.0] {
            assert!(
                ground.thrown_reaches([2_950.0, 0.0, 0.0], [3_050.0, 0.0, z]),
                "{z}"
            );
        }
        assert!(!ground.thrown_reaches([2_950.0, 0.0, 0.0], [3_050.0, 0.0, -200.0]));
        assert!(!ground.thrown_reaches([900.0, 0.0, 0.0], [920.0, 0.0, -150.0]));
    }

    #[test]
    fn walls_and_hills_hide_but_invisible_walls_do_not() {
        let mut collision = fixture();
        let sees = |collision: &ContinentCollision, from, to| {
            Ground {
                terrain: None,
                collision: Some(collision),
            }
            .sees(from, to)
        };
        let (near, far) = ([800.0, 0.0, 50.0], [1_200.0, 0.0, 50.0]);
        assert!(!sees(&collision, near, far));
        // Over the wall and beside it the view is free.
        assert!(sees(&collision, [800.0, 0.0, 450.0], [1_200.0, 0.0, 450.0]));
        assert!(sees(
            &collision,
            [800.0, 300.0, 50.0],
            [1_200.0, 300.0, 50.0]
        ));
        let mut meshes = collision.meshes().to_vec();
        meshes[1].invisible = true;
        collision = ContinentCollision::new(meshes, collision.placements().to_vec());
        assert!(sees(&collision, near, far));
        // A ridge 100 high between two points on flat terrain.
        let mut heights = vec![32_768; 25];
        for row in 0..5 {
            heights[row * 5 + 2] = 32_768 + 200;
        }
        let tile = crate::terrain::TerrainTile {
            origin: [0.0; 3],
            size: 5,
            spacing: 64.0,
            z_scale: 0.5,
            heights,
            holes: vec![false; 25],
        };
        let terrain = ContinentTerrain::from(vec![tile]);
        let ground = Ground {
            terrain: Some(&terrain),
            collision: None,
        };
        assert!(!ground.sees([10.0, 64.0, 50.0], [240.0, 64.0, 50.0]));
        assert!(ground.sees([10.0, 64.0, 150.0], [240.0, 64.0, 150.0]));
    }

    #[test]
    fn a_creature_placed_off_the_floor_settles_on_the_nearest() {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        let height = |z| ground.settle([0.0, 0.0, z])[2];
        // Near enough to walk, it stays as it was placed.
        assert_eq!((height(40.0), height(-10.0)), (40.0, -10.0));
        assert_eq!((height(250.0), height(-250.0)), (0.0, 0.0));
        assert_eq!((height(400.0), height(-400.0)), (400.0, -400.0));
        assert_eq!(Ground::default().settle([0.0, 0.0, 9.0]), [0.0, 0.0, 9.0]);
    }

    #[test]
    fn heights_snap_to_floors_within_reach() {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        assert_eq!(ground.snap_z([0.0, 0.0, 10.0]), Some(0.0));
        // On the block its top is the floor; far above any floor nothing snaps.
        assert_eq!(ground.snap_z([2_500.0, 700.0, 205.0]), Some(200.0));
        assert_eq!(ground.snap_z([0.0, 0.0, 500.0]), None);
        // An action position needs a floor at most 15 above it; under the floor there is none,
        // and outside the data anything goes.
        assert!(ground.floor_in_reach([0.0, 0.0, 500.0]));
        assert!(ground.floor_in_reach([0.0, 0.0, -10.0]));
        assert!(!ground.floor_in_reach([0.0, 0.0, -50.0]));
        assert!(ground.floor_in_reach([9_000.0, 0.0, -50.0]));
    }

    #[test]
    fn grid_paths_lead_around_walls() {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        let path = ground
            .grid_path([800.0, 0.0, 0.0], [1_200.0, 0.0, 0.0])
            .expect("a way around the wall");
        assert_eq!(*path.last().unwrap(), [1_200.0, 0.0, 0.0]);
        let mut at = [800.0, 0.0, 0.0];
        for &point in &path {
            assert!(
                ground.walk(at, point, true).reached,
                "{at:?} -> {point:?} is not walkable"
            );
            at = point;
        }
        assert!(path.iter().any(|point| point[1].abs() >= 200.0), "{path:?}");
    }
}
