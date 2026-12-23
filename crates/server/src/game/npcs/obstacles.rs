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

impl NpcRegistry {
    /// Where a body (`radius`, `height`) moving `from → to` in `space` stops at object NPCs,
    /// `mover` being the moving NPC itself, if any.
    pub fn stop_at_obstacles(
        &self,
        space: WorldSpace,
        mover: Option<u64>,
        (radius, height): (f32, f32),
        from: [f32; 3],
        to: [f32; 3],
    ) -> [f32; 3] {
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if length < MIN_MOVE {
            return to;
        }
        let overlaps = |z: f32, bottom: f32, top: f32| {
            (z <= bottom && bottom <= z + height) || (bottom <= z && z <= top)
        };
        let mut best = 1.0_f32;
        for npc in self
            .npcs
            .within(space)
            .filter(|npc| npc.alive && npc.template.obstacle && Some(npc.game_id) != mover)
        {
            for (center, body, tall) in npc.hit_bodies() {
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
        }
        [
            from[0] + d[0] * best,
            from[1] + d[1] * best,
            from[2] + d[2] * best,
        ]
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
