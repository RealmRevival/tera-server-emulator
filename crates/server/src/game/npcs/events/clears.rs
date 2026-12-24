// SPDX-License-Identifier: AGPL-3.0-only
//! Who comes back in a dungeon. Its monsters do not, except for the few with a time of their own
//! (`combat/npc/dungeon_respawns.tsv`, and the `respawn` of event territories). Those whose death
//! clears the dungeon or that a Vanguard request asks for never do, neither by themselves nor by a
//! spawn step: a run is paid once, and so are they.
//!
//! A quest may ask for monsters that its player has killed on the way to that task. So the others
//! are there again once for every task a player reaches in the copy or comes with.

use tera_datacenter::QuestNpc;

use super::*;

/// Such NPCs that are dead in one copy.
pub(super) type Spent = HashSet<QuestNpc>;

/// Whether `space` is the copy of a dungeon.
fn is_dungeon(space: WorldSpace) -> bool {
    space.copy().is_some() && tera_assets::dungeon_place(space.zone_id()).is_some()
}

/// When an NPC that stands in `space` by itself comes back, for a `roll` from 0 to 1; outside of
/// dungeons after `usual_ms`.
pub(super) fn respawn_ms(
    space: WorldSpace,
    npc: QuestNpc,
    usual_ms: u64,
    roll: impl FnOnce() -> f64,
) -> Option<u64> {
    let zone = space.zone_id();
    if !is_dungeon(space) {
        return Some(usual_ms.max(100));
    }
    let known = tera_assets::dungeon_respawn(zone, npc.hunting_zone_id, npc.template_id);
    known.map(|(after_ms, spread_ms)| {
        let respawn = tera_datacenter::EventRespawn {
            after_ms,
            spread_ms,
            party: false,
        };
        respawn.delay_ms(roll())
    })
}

impl NpcRegistry {
    /// Notes the death of an NPC that does not come back.
    pub(in crate::game::npcs) fn note_spent(&mut self, space: WorldSpace, npc: QuestNpc) {
        let zone = space.zone_id();
        let clears = || tera_assets::dungeon_clear(zone, npc.hunting_zone_id, npc.template_id);
        let requested = || {
            let catalog = self.catalog.as_ref();
            catalog.is_some_and(|catalog| catalog.is_requested(npc))
        };
        if tera_assets::dungeon_place(zone).is_none() || clears().is_none() && !requested() {
            return;
        }
        self.events.spent.entry(space).or_default().insert(npc);
        let dead = self.npcs.within_mut(space);
        for one in dead.filter(|one| !one.alive && one.template.key == npc) {
            one.respawn_at = None;
        }
    }

    /// Brings back the dead whom `task` of a quest, which `player` is at now, is about. Once for
    /// each task, also if the quest is given up and taken again: nobody calls them for their loot.
    pub(in crate::game::npcs) fn renew_monsters(
        &mut self,
        space: WorldSpace,
        player: i32,
        (quest, task): (i32, i32),
    ) {
        if !is_dungeon(space) {
            return;
        }
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let task_of = |quest| catalog.quest(quest).and_then(|quest| quest.task(task));
        let mut wanted: HashSet<QuestNpc> = task_of(quest)
            .into_iter()
            .flat_map(|task| task.target_npcs())
            .collect();
        wanted.retain(|&npc| !self.is_spent(space, npc));
        if wanted.is_empty() || !self.events.renewed.insert((space, player, quest, task)) {
            return;
        }
        let now = Instant::now();
        for npc in self.npcs.within_mut(space) {
            let stands =
                npc.event_territory.is_none() && npc.summoner.is_none() && npc.encounter.is_none();
            if stands && !npc.alive && wanted.contains(&npc.template.key) {
                npc.respawn_at.get_or_insert(now);
            }
        }
        let fallen = self.events.fallen.iter_mut();
        let fallen = fallen.filter(|((at, _), _)| *at == space);
        let back: Vec<_> = fallen
            .flat_map(|(&(_, territory), places)| {
                let back = places.extract_if(.., |place| wanted.contains(&place.npc.key()));
                back.map(move |place| (territory, place))
                    .collect::<Vec<_>>()
            })
            .collect();
        for (territory, place) in back {
            self.bring_back(space, territory, place, now);
        }
    }

    /// Whether the NPC has died and does not come back. No spawn step brings it either: where a
    /// party can pass a boss whose death brings the next one, it would meet that one twice, with
    /// a second loot.
    pub(super) fn is_spent(&self, space: WorldSpace, npc: QuestNpc) -> bool {
        let spent = self.events.spent.get(&space);
        spent.is_some_and(|spent| spent.contains(&npc))
    }
}

#[cfg(test)]
mod tests;
