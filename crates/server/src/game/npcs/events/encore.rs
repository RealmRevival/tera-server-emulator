// SPDX-License-Identifier: AGPL-3.0-only
//! The fight of somebody who is back for a quest (an emulator choice). It pays nothing but credit for
//! quests, so it leaves the dungeon alone, and nothing has to be put back after it.
//!
//! Its scripts run in a layer of their own ([`Layer`]), one for each kind of NPC that is back:
//!
//! - They begin with nothing: no flag, timer, counter, gauge or step that has already happened.
//! - They reach only whom they have brought themselves, and the one who is back. The scripts of the
//!   dungeon do not reach these. Both fill, count and clear territories for themselves.
//! - Whom a work of an AI or a skill calls, alone or with a territory, belongs to the layer of its
//!   caller. NPCs of two layers neither strike nor help nor notice each other
//!   ([`super::super::fights::Side`]).
//! - A helper that is dead for good in the dungeon comes all the same, since it pays nothing here.
//! - Steps for what belongs to everybody are left out: doors, shuttles, camera, sounds, the
//!   abnormalities of territories, and moving the players.
//! - What they give to players is taken back at the end, unless the player had it before or the
//!   dungeon has given it since. It goes as well when the player leaves the zone or the world.
//!
//! The layer ends when nobody of the kind fights any more, dead or at home again: whom it brought
//! leaves, and who is still alive begins the next fight anew.

use super::{territory::vanish, *};

/// What only the end of such a fight has to know.
#[derive(Default)]
pub(super) struct Encore {
    /// The abnormalities it gave to players, and until when.
    lent: HashMap<(i32, u32), Instant>,
    /// The names and texts of its gauges.
    gauges: HashMap<String, (String, String)>,
}

impl SpawnedNpc {
    /// Whether it is back for a quest and in its fight, or on the way home from it.
    fn is_in_encore(&self) -> bool {
        let fights = self.state != NpcStatus::Peace || self.in_fight || self.returning;
        self.back && self.alive && fights
    }
}

impl NpcRegistry {
    /// Does `what` in the layer of the fight of `encore`, or in that of the dungeon.
    pub(in crate::game::npcs) fn in_encore<R>(
        &mut self,
        encore: Option<QuestNpc>,
        what: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let before = std::mem::replace(&mut self.events.encore, encore);
        let result = what(self);
        self.events.encore = before;
        result
    }

    /// Remembers what a gauge of such a fight is called on the screens.
    pub(super) fn note_gauge(&mut self, layer: Layer, key: &str, name: &str, text: &str) {
        if layer.encore.is_some() {
            let encore = self.events.encores.entry(layer).or_default();
            let shown = (name.to_owned(), text.to_owned());
            encore.gauges.insert(key.to_owned(), shown);
        }
    }

    /// A step of such a fight gives the players of its space an abnormality or takes it off them.
    /// Who has it from elsewhere keeps it as it is.
    pub(super) fn lend(
        &mut self,
        online: &Online,
        layer: Layer,
        abnormality: &EventAbnormality,
        duration_ms: u64,
        now: Instant,
    ) {
        let id = abnormality.id;
        for player in online.players.within(layer.space) {
            let key = (player.id, id);
            let its = |encore: &Encore| encore.lent.get(&key).is_some_and(|until| *until > now);
            let lent = self.events.encores.get(&layer).is_some_and(its);
            let event = if abnormality.remove {
                if !lent {
                    continue;
                }
                let encore = self.events.encores.entry(layer).or_default();
                encore.lent.remove(&key);
                WorkEvent::EndAbnormality(id)
            } else {
                if duration_ms == 0
                    || player.hp <= 0
                    || !lent && player.abnormalities.contains_key(&id)
                {
                    continue;
                }
                let encore = self.events.encores.entry(layer).or_default();
                let until = now + Duration::from_millis(duration_ms.min(u64::from(u32::MAX)));
                encore.lent.insert(key, until);
                // Like that of a territory it goes when the player leaves the zone.
                WorkEvent::TerritoryAbnormality { id, duration_ms }
            };
            let _ = player.work_mailbox.try_send(event);
        }
    }

    /// The dungeon gives or takes this itself: no such fight has a say in it any more.
    pub(super) fn end_loan(&mut self, online: &Online, space: WorldSpace, player: i32, id: u32) {
        for (layer, encore) in &mut self.events.encores {
            if layer.space == space
                && encore.lent.remove(&(player, id)).is_some()
                && let Some(player) = online.players.get(&player)
            {
                let end = WorkEvent::EndAbnormality(id);
                let _ = player.work_mailbox.try_send(end);
            }
        }
    }

    /// Ends the fights in which nobody who is back stands any more.
    pub(super) fn end_encores(&mut self, online: &mut Online, now: Instant) {
        let there = self.npcs.awake();
        let there = there.filter(|npc| npc.is_in_encore() || !npc.back);
        let events = &self.events;
        let layers: HashSet<Layer> = there
            .map(SpawnedNpc::layer)
            .chain(events.encores.keys().copied())
            .chain(events.pending.iter().map(|(layer, _)| *layer))
            .chain(events.running.iter().map(|run| run.layer))
            .filter(|layer| layer.encore.is_some())
            .collect();
        for layer in layers {
            let fights = |npc: &SpawnedNpc| npc.layer() == layer && npc.is_in_encore();
            if self.npcs.within(layer.space).any(fights) {
                // Remembered until it ends, whatever becomes of him and his helpers.
                self.events.encores.entry(layer).or_default();
            } else {
                self.end_encore(online, layer, now);
            }
        }
    }

    fn end_encore(&mut self, online: &mut Online, its: Layer, now: Instant) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let space = its.space;
        let encore = self.events.encores.remove(&its).unwrap_or_default();
        self.end_displays(online, its, &encore);
        for ((player, id), until) in encore.lent {
            if until > now
                && let Some(player) = online.players.get(&player)
            {
                let _ = player.work_mailbox.try_send(WorkEvent::EndAbnormality(id));
            }
        }
        self.events.forget_layers(|layer| layer == its);

        // Whom it brought leaves, and who is still alive begins anew.
        let there = self.npcs.within(space).filter(|npc| npc.layer() == its);
        let there: Vec<(u64, bool)> = there.map(|npc| (npc.game_id, npc.back)).collect();
        for (id, back) in there {
            let Some(npc) = self.npcs.get(&id) else {
                continue;
            };
            let fresh = npc.hp >= npc.max_hp
                && npc.hp_events_fired.is_empty()
                && npc.abnormalities.is_empty()
                && npc.combat_ai.gauges.is_empty()
                && !npc.ai_switched;
            if back && (!npc.alive || fresh) {
                continue;
            }
            let spawn = NpcSpawn {
                zone_id: space.zone_id(),
                npc: npc.template.key,
                xyz: npc.spawn_xyz,
                heading: npc.spawn_heading,
                passive: npc.passive,
                patrol_points: npc.patrol_points.clone(),
            };
            if let Some(npc) = self.npcs.remove(&id) {
                vanish(online, &npc);
            }
            if back && let Some(npc) = self.insert_spawn(space, &catalog, &spawn, None) {
                npc.comes_for_quest();
            }
        }
        notify_space(online, space, || WorkEvent::RefreshNpcs);
    }

    /// Takes the timer and the gauges of such a fight off the screens; those of the dungeon are
    /// shown again.
    fn end_displays(&mut self, online: &Online, its: Layer, encore: &Encore) {
        let space = its.space;
        if self.events.shown_timers.contains_key(&its) {
            if let Ok(frame) = S_CONTENTS_TIMER::default().encode() {
                broadcast_space(online, space, &frame);
            }
            for (layer, (_, told)) in &mut self.events.shown_timers {
                if layer.space == space {
                    told.clear();
                }
            }
        }
        for (key, (name, text)) in &encore.gauges {
            let own = self.events.gauges.get(&(its, key.clone()));
            if !own.is_some_and(|gauge| gauge.shown) {
                continue;
            }
            let dungeon = self.events.gauges.get(&(space.into(), key.clone()));
            let dungeon = dungeon.filter(|gauge| gauge.shown);
            let frame = S_DUNGEON_EVENT_GAGE {
                Type: dungeon.map_or(gauges::GAUGE_HIDE, |_| gauges::GAUGE_UPDATE),
                Value: dungeon.map_or(0, |gauge| gauge.percent()),
                Name: name.clone(),
                Message: text.clone(),
            };
            if let Ok(frame) = frame.encode() {
                broadcast_space(online, space, &frame);
            }
        }
    }
}

#[cfg(test)]
mod tests;
