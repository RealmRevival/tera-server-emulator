// SPDX-License-Identifier: AGPL-3.0-only
//! Bodies that stop displacements. A knockback or a dash stops
//! where the moving body first touches the hit cylinder of an object NPC that cannot be passed
//! through (`isObjectNpc` with `cannotPassThrough`), and does not move at all when it already
//! stands inside one.

use super::*;

/// The moving player's body (radius, height): the GF player idle cylinders are 10 to 13
/// wide and 32 to 56 high (`HeroBasicActionData`), so one body stands for all of them.
pub const PLAYER_BODY: (f32, f32) = (10.0, 45.0);
/// Moves shorter than this are not checked.
const MIN_MOVE: f32 = 0.1;

/// The bodies of object NPCs: centre, radius and height.
#[derive(Clone, Debug, Default)]
pub struct Obstacles(Vec<([f32; 3], f32, f32)>);

/// Nothing in the way.
pub static OPEN: Obstacles = Obstacles(Vec::new());

impl Obstacles {
    /// The living object NPCs among `npcs`.
    pub(super) fn of<'a>(npcs: impl Iterator<Item = &'a SpawnedNpc>) -> Self {
        let here = npcs.filter(|npc| npc.alive);
        Self(here.flat_map(SpawnedNpc::solid_bodies).collect())
    }

    /// Those of `space` among the living NPCs of this tick.
    pub(super) fn among(index: &super::fights::NpcIndex, space: WorldSpace) -> Self {
        let here = index.within(space);
        Self(
            here.flat_map(|(_, npc)| npc.solid.iter().copied())
                .collect(),
        )
    }

    /// Where a body (`radius`, `height`) moving `from → to` stops.
    pub fn stop(&self, (radius, height): (f32, f32), from: [f32; 3], to: [f32; 3]) -> [f32; 3] {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if length < MIN_MOVE {
            return to;
        }
        let overlaps = |z: f32, bottom: f32, top: f32| {
            (z <= bottom && bottom <= z + height) || (bottom <= z && z <= top)
        };
        let mut best = 1.0_f32;
        for &(center, body, tall) in &self.0 {
            if body <= 1e-6 {
                continue;
            }
            let reach = body + radius;
            let (ox, oy) = (from[0] - center[0], from[1] - center[1]);
            let distance = ox.hypot(oy);
            if distance > reach + length {
                continue;
            }
            let (bottom, top) = (center[2], center[2] + tall);
            if distance <= reach {
                if overlaps(from[2], bottom, top) {
                    return from;
                }
                continue;
            }
            // First contact along the move: |from + t·d − center| = reach (horizontally).
            let a = d[0] * d[0] + d[1] * d[1];
            if a <= f32::EPSILON {
                continue;
            }
            let b = 2.0 * (ox * d[0] + oy * d[1]);
            let c = ox * ox + oy * oy - reach * reach;
            let disc = b * b - 4.0 * a * c;
            if disc < 0.0 {
                continue;
            }
            let root = disc.sqrt();
            for t in [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)] {
                if t > 0.0 && t < best && overlaps(from[2] + d[2] * t, bottom, top) {
                    best = t;
                }
            }
        }
        [
            from[0] + d[0] * best,
            from[1] + d[1] * best,
            from[2] + d[2] * best,
        ]
    }
}

impl NpcRegistry {
    /// The living object NPCs of `space` but `mover`, the moving NPC itself.
    pub fn obstacles(&self, space: WorldSpace, mover: Option<u64>) -> Obstacles {
        let others = |npc: &&SpawnedNpc| Some(npc.game_id) != mover;
        Obstacles::of(self.npcs.within(space).filter(others))
    }

    /// Where a body (`radius`, `height`) moving `from → to` in `space` stops at object NPCs,
    /// `mover` being the moving NPC itself, if any.
    pub fn stop_at_obstacles(
        &self,
        space: WorldSpace,
        mover: Option<u64>,
        body: (f32, f32),
        from: [f32; 3],
        to: [f32; 3],
    ) -> [f32; 3] {
        self.obstacles(space, mover).stop(body, from, to)
    }

    /// An NPC's own body for its displacements: its widest and tallest hit cylinder.
    pub(super) fn npc_displacement_body(npc: &SpawnedNpc) -> (f32, f32) {
        npc.template
            .hit_cylinders
            .iter()
            .fold((0.0_f32, 0.0_f32), |(r, h), body| {
                (r.max(body.radius), h.max(body.z + body.height))
            })
    }
}

impl SpawnedNpc {
    /// Its bodies if nobody can pass through it.
    pub(super) fn solid_bodies(&self) -> impl Iterator<Item = ([f32; 3], f32, f32)> + '_ {
        self.template
            .obstacle
            .then(|| self.hit_bodies())
            .into_iter()
            .flatten()
    }
}
