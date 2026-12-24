// SPDX-License-Identifier: AGPL-3.0-only

use super::{NpcStatus, Online, SpawnedNpc, WorldSpace, debug_passive, dist_sq_3d, heading_toward};
use crate::online::Player;
use std::collections::HashMap;
use tera_protocol::{
    packets::{S_NPC_AI_EVENT, S_NPC_TARGET_USER},
    wire::Packet,
};
use tokio::time::Instant;

const NPC_AI_EVENT_CAUTION: i32 = 4;

/// Nearest living player within `radius_sq` that shares the NPC's world space and sees it.
/// `candidates` are the player IDs and positions in the NPC's space, in player ID order, so ties
/// resolve to the lowest ID as a scan of the online map would.
fn nearest_perceiving<'a>(
    online: &'a Online,
    candidates: &[(i32, [f32; 3])],
    npc: &SpawnedNpc,
    radius_sq: f32,
) -> Option<(&'a Player, f32)> {
    candidates
        .iter()
        .map(|&(id, xyz)| (id, dist_sq_3d(npc.xyz, xyz)))
        .filter(|&(_, distance)| distance <= radius_sq)
        .filter_map(|(id, distance)| {
            online
                .players
                .get(&id)
                .filter(|p| {
                    npc.space.contains_player(p)
                        && npc.can_reach(p)
                        && !super::is_invisible(p.id)
                        && !p.incoming_stats.is_unnoticed()
                        && p.visible_npcs.contains(&npc.game_id)
                        && npc.has_line_of_sight([p.x, p.y, p.z])
                })
                .map(|player| (player, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

impl SpawnedNpc {
    /// Turns its AI on or off. Without it, it neither fights on nor watches anybody.
    pub(super) fn turn_ai(&mut self, online: &Online, on: bool) {
        self.ai_off = !on;
        if self.ai_off {
            self.drop_attack();
            self.next_attack_at = None;
            self.stop_watching(online);
        }
    }

    /// The player it was watching is out of its sight.
    fn stop_watching(&mut self, online: &Online) {
        if self.alert_target.take().is_some() {
            self.turn(online, self.spawn_heading);
            self.set_state(online, NpcStatus::Peace, 0);
        }
    }

    pub(super) fn perceive(
        &mut self,
        online: &Online,
        by_space: &HashMap<WorldSpace, Vec<(i32, [f32; 3])>>,
        now: Instant,
    ) {
        // Alert & aggressive perception when idle.
        let _perception = emu_telemetry::scope!("npc.tick.npcs.perception");
        // A door sees nobody.
        if self.is_thing() {
            return;
        }
        if self.aggro_target.is_none()
            && !self.ai_off
            && !self.returning
            && self.engage_after.is_none_or(|at| now >= at)
            && !debug_passive(self.template.key)
            // Ambient spawns never start a fight, but in caution state
            // they still turn toward and watch a player inside their alert radius.
            && (self.can_be_attacked() || self.template.behavior.passive_caution)
        {
            let aggro_radius =
                if !self.passive && self.can_be_attacked() && self.template.behavior.aggressive {
                    self.template.behavior.aggro_radius.max(0.0)
                } else {
                    0.0
                };
            // With a fight behind it that is not over yet, it takes on whom it would attack anyway
            // but does not stop to watch anybody: it goes home first.
            let alert_radius = if self.in_fight {
                0.0
            } else {
                self.template.behavior.alert_radius.max(0.0)
            };
            let aggro_sq = aggro_radius * aggro_radius;
            let alert_sq = alert_radius * alert_radius;

            // The nearest perceivable player within the larger radius is also the nearest
            // within the smaller one whenever any player is inside it.
            let nearest = (aggro_sq.max(alert_sq) > 0.0)
                .then(|| {
                    let candidates = by_space.get(&self.space).map_or(&[][..], Vec::as_slice);
                    nearest_perceiving(online, candidates, self, aggro_sq.max(alert_sq))
                })
                .flatten();
            // In peace state, an NPC that notices a player first enters
            // caution (the `!` over its head) and only acquires a combat target on a later
            // tick, once it is already watching that player.
            match nearest {
                Some((spot, distance))
                    if aggro_radius > 0.0
                        && distance <= aggro_sq
                        && (alert_radius <= 0.0 || self.alert_target == Some(spot.id)) =>
                {
                    let heading = heading_toward(self.xyz, [spot.x, spot.y, spot.z]);
                    self.alert_target = None;
                    self.add_aggro(spot.id, tera_assets::constant("aggro_first_by_view"));
                    if alert_radius > 0.0 {
                        self.turn(online, heading);
                    }
                    self.set_state(online, NpcStatus::Combat, spot.game_id());
                    if let Ok(frame) = (S_NPC_TARGET_USER {
                        Target: self.game_id,
                        Status: 1,
                    })
                    .encode()
                    {
                        let _ = spot.mailbox.try_send(frame);
                    }
                }
                Some((spot, _)) if alert_radius > 0.0 => {
                    let heading = heading_toward(self.xyz, [spot.x, spot.y, spot.z]);
                    let heading_delta = i32::from(heading.wrapping_sub(self.heading)).abs();
                    if self.alert_target != Some(spot.id) || heading_delta > 512 {
                        let entered = self.alert_target != Some(spot.id);
                        self.alert_target = Some(spot.id);
                        self.turn(online, heading);
                        self.set_state(online, NpcStatus::Caution, spot.game_id());
                        // Caution state announces itself with AI event 4,
                        // which the client draws as the `!` over the NPC.
                        if entered
                            && let Ok(frame) = (S_NPC_AI_EVENT {
                                GameId: self.game_id,
                                Event: NPC_AI_EVENT_CAUTION,
                            })
                            .encode()
                        {
                            self.broadcast(online, &frame);
                        }
                    }
                }
                _ => self.stop_watching(online),
            }
        }
    }
}
