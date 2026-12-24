// SPDX-License-Identifier: AGPL-3.0-only
//! Parts of a boss that break (`combat/npc/parts.tsv`). An event opens a stage of a part, which
//! then has HP of its own. A strike at one of its bodies costs the part these HP instead of the
//! boss. Without any left it breaks: everybody sees it, and the event groups that wait for it
//! (`npcPartBreak`) begin.

use tera_datacenter::{DungeonEventTrigger, EventNpcPart};
use tera_protocol::{packets::*, wire::Packet};

use super::{events::Layer, *};

/// A part of one boss.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Part {
    stage: u32,
    hp: i64,
    open: bool,
    /// The last stage that broke, which decides about its look.
    broken: u32,
}

/// A part that a strike has just broken.
pub(super) struct BrokenPart {
    npc: u64,
    part: u32,
    stage: u32,
}

impl SpawnedNpc {
    /// What a spawn tells about its parts.
    pub(super) fn part_entries(&self) -> Vec<NpcPartEntry> {
        let key = self.template.key;
        let parts = tera_assets::npc_parts(key.hunting_zone_id, key.template_id);
        let entry = |id: &u32| {
            let part = self.parts.get(id).copied().unwrap_or_default();
            NpcPartEntry {
                Id: *id,
                Stage: part.stage,
                Active: part.open,
                Broken: part.broken,
            }
        };
        parts.map_or_else(Vec::new, |parts| parts.keys().map(entry).collect())
    }

    /// The body that a strike from `xyz` meets first.
    fn body_toward(&self, xyz: [f32; 3]) -> usize {
        let gap =
            |(center, radius, _): ([f32; 3], f32, f32)| dist_sq_2d(center, xyz).sqrt() - radius;
        let bodies = self.hit_bodies().map(gap).enumerate();
        bodies
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(0, |(index, _)| index)
    }

    /// Lets an open part take `damage`. Returns what it took, and the part if that broke it.
    pub(super) fn strike_part(
        &mut self,
        damage: i64,
        from: [f32; 3],
    ) -> Option<(i64, Option<BrokenPart>)> {
        if damage <= 0 || !self.parts.values().any(|part| part.open) {
            return None;
        }
        let key = self.template.key;
        let rules = tera_assets::npc_parts(key.hunting_zone_id, key.template_id)?;
        let body = self.body_toward(from);
        let struck = |id: &u32| rules.get(id).is_some_and(|rule| rule.bodies.holds(body));
        let mut open = self.parts.iter_mut().filter(|(_, part)| part.open);
        let (&id, part) = open.find(|(id, _)| struck(id))?;
        part.hp -= damage;
        let broken = (part.hp <= 0).then(|| {
            part.open = false;
            part.broken = part.stage;
            BrokenPart {
                npc: self.game_id,
                part: id,
                stage: part.stage,
            }
        });
        Some((damage, broken))
    }
}

impl NpcRegistry {
    /// Opens or closes a stage of a part. It begins whole each time.
    pub(super) fn open_part(
        &mut self,
        online: &Online,
        layer: Layer,
        at: &EventNpcPart,
        open: bool,
    ) {
        let key = at.npc.key();
        let rules = tera_assets::npc_parts(key.hunting_zone_id, key.template_id);
        let stages = rules.and_then(|rules| rules.get(&at.part));
        let Some(&hp) = stages.and_then(|rule| rule.stages.get(&at.stage)) else {
            return;
        };
        let npcs = self.npcs.within_mut(layer.space);
        for npc in npcs.filter(|npc| npc.matches(layer, at.npc)) {
            let part = npc.parts.entry(at.part).or_default();
            (part.stage, part.hp, part.open) = (at.stage, hp, open);
            if let Ok(frame) = (S_NPC_PART_BREAK_ACTIVE {
                GameId: npc.game_id,
                Part: at.part,
                Stage: at.stage,
                Active: open,
            })
            .encode()
            {
                npc.broadcast(online, &frame);
            }
        }
    }

    /// Breaks a part that is open at this stage.
    pub(super) fn break_part(&mut self, layer: Layer, at: &EventNpcPart) {
        let npcs = self.npcs.within_mut(layer.space);
        for npc in npcs.filter(|npc| npc.matches(layer, at.npc)) {
            let part = npc.parts.get_mut(&at.part);
            if let Some(part) = part.filter(|part| part.open && part.stage == at.stage) {
                (part.open, part.broken) = (false, at.stage);
                self.events.broken_parts.push(BrokenPart {
                    npc: npc.game_id,
                    part: at.part,
                    stage: at.stage,
                });
            }
        }
    }

    /// Shows what has broken and starts the groups that wait for it.
    pub(super) fn settle_parts(&mut self, online: &Online) {
        for broken in std::mem::take(&mut self.events.broken_parts) {
            let Some(npc) = self.npcs.get(&broken.npc) else {
                continue;
            };
            if let Ok(frame) = (S_NPC_PARTIAL_DESTRUCT {
                GameId: broken.npc,
                Part: broken.part,
                Stage: broken.stage,
            })
            .encode()
            {
                npc.broadcast(online, &frame);
            }
            // The fight of one who is back for a quest has events of its own.
            let (space, key, layer) = (npc.space, npc.template.key, npc.layer());
            self.in_layer(layer, |registry| {
                registry.queue_matching(space, |trigger| {
                    matches!(trigger, DungeonEventTrigger::NpcPartBreak(at) if at.npc.key() == key
                        && (at.part, at.stage) == (broken.part, broken.stage))
                });
            });
        }
    }
}

#[cfg(test)]
mod tests;
