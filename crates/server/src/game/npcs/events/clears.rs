// SPDX-License-Identifier: AGPL-3.0-only
//! Who comes back in a dungeon. Its monsters do not, except for the few with a time of their own
//! (`combat/npc/dungeon_respawns.tsv`, and the `respawn` of event territories). Those whose death
//! clears the dungeon or that a Vanguard request asks for never do, neither by themselves nor by a
//! spawn step: a run is paid once, and so are they.
//!
//! A quest may ask for monsters that its player has killed on the way to that task. So the others
//! are there again as long as a task of a player in the copy needs them and nobody of their kind is
//! left. In a dungeon that costs nothing and has no limit that holds for what clears it as well. Whoever comes back is there for the quest alone ([`SpawnedNpc::back`]): it drops
//! nothing and gives no experience, and nothing its fight starts outlives it ([`super::encore`]).
//! Its death counts for everybody of the party in the copy whose task asks for it, whoever struck.

use tera_datacenter::QuestNpc;

use super::*;

/// How long somebody takes to come back for a quest (an emulator choice).
const BACK_AFTER: Duration = Duration::from_secs(5);

/// An NPC of an event territory that is dead.
pub(super) struct Fallen {
    pub territory: u32,
    pub place: tera_datacenter::EventTerritoryNpc,
    npc: QuestNpc,
    xyz: [f32; 3],
    heading: i16,
}

impl SpawnedNpc {
    /// The state of the scripts it belongs to.
    pub(in crate::game::npcs) fn layer(&self) -> Layer {
        Layer {
            space: self.space,
            encore: self.encore,
            mission: self.mission,
        }
    }

    /// What the events of a reset know it by. The end of the fight of one that is back for a quest
    /// has none: it undoes everything.
    pub(in crate::game::npcs) fn reset_key(&self) -> Option<(Layer, QuestNpc)> {
        (!self.back).then_some((self.layer(), self.template.key))
    }

    /// From now on it is there for quests alone.
    pub(super) fn comes_for_quest(&mut self) {
        (self.back, self.encore) = (true, Some(self.template.key));
    }
}

/// Such NPCs that are dead in one copy.
pub(super) type Spent = HashSet<QuestNpc>;

/// Whether `space` is the copy of a dungeon.
fn is_dungeon(space: WorldSpace) -> bool {
    space.copy().is_some() && tera_assets::dungeon_place(space.zone_id()).is_some()
}

/// Whether players may come into the dungeon `zone` as often as they like, for nothing.
fn is_free(catalog: &tera_datacenter::RuntimeCatalog, zone: i32) -> bool {
    let limit = tera_assets::dungeon_rule(zone).map_or(0, |rule| rule.daily_limit);
    catalog.adventure_coins.price(zone) == 0 && limit == 0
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
    /// Whether `space` is the copy of a dungeon that players pay for or may enter only so often.
    pub(in crate::game::npcs) fn has_price(&self, space: WorldSpace) -> bool {
        let free = |catalog: &Arc<_>| is_free(catalog, space.zone_id());
        is_dungeon(space) && !self.catalog.as_ref().is_some_and(free)
    }

    /// Notes the death of an NPC that does not come back in its copy. Where everybody meets it
    /// would be gone for good.
    pub(in crate::game::npcs) fn note_spent(&mut self, space: WorldSpace, npc: QuestNpc) {
        if self.events.encore.is_some() || !is_dungeon(space) {
            return;
        }
        let zone = space.zone_id();
        let clears = || tera_assets::dungeon_clear(zone, npc.hunting_zone_id, npc.template_id);
        let requested = || {
            let catalog = self.catalog.as_ref();
            catalog.is_some_and(|catalog| catalog.is_requested(npc))
        };
        if clears().is_none() && !requested() {
            return;
        }
        self.events.spent.entry(space).or_default().insert(npc);
        let dead = self.npcs.within_mut(space);
        for one in dead.filter(|one| !one.alive && one.template.key == npc) {
            one.respawn_at = None;
        }
    }

    /// Remembers an NPC of an event territory that has died, also while it still casts its last
    /// skill, and also if it is due to come back: a script may take that from it.
    pub(in crate::game::npcs) fn note_fallen(&mut self, npc_id: u64) {
        let Some(npc) = self.npcs.get(&npc_id) else {
            return;
        };
        let (Some(territory), Some(place)) = (npc.event_territory, npc.event_place) else {
            return;
        };
        if npc.encore.is_none() && is_dungeon(npc.space) {
            let fallen = Fallen {
                territory,
                place,
                npc: npc.template.key,
                xyz: npc.spawn_xyz,
                heading: npc.spawn_heading,
            };
            self.events
                .fallen
                .entry(npc.space)
                .or_default()
                .push(fallen);
        }
    }

    /// Brings back the dead whom `player` still needs for its tasks: `goals` are the quest, the task
    /// and the NPC of each goal that is not reached yet. One that has helped a task to its end does
    /// not come for that any more, also if the quest is given up and taken again.
    pub fn renew_monsters(
        &mut self,
        space: WorldSpace,
        player: i32,
        goals: &[(i32, i32, QuestNpc)],
    ) {
        if !is_dungeon(space) {
            return;
        }
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let free = is_free(&catalog, space.zone_id());
        for &(quest, task, kind) in goals {
            if self.is_spent(space, kind) && !free {
                continue;
            }
            // One that is there, or on its way, does for this quest as well.
            let there = |npc: &SpawnedNpc| {
                npc.template.key == kind && (npc.alive || npc.respawn_at.is_some())
            };
            let done = (space, player, quest, task, kind);
            if self.events.renewed.contains(&done)
                || self.npcs.within(space).any(there)
                || self.awaits(space, kind)
            {
                continue;
            }
            let stands = |npc: &SpawnedNpc| {
                npc.template.key == kind
                    && npc.event_territory.is_none()
                    && npc.work_origin.is_none()
                    && npc.summoner.is_none()
                    && npc.encounter.is_none()
            };
            let standing = self.npcs.within(space).filter(|npc| stands(npc));
            let mut back: Vec<u64> = standing.map(|npc| npc.game_id).collect();
            let fallen = self.events.fallen.entry(space).or_default();
            let fallen: Vec<_> = fallen.extract_if(.., |one| one.npc == kind).collect();
            for one in fallen {
                let spawn = NpcSpawn {
                    zone_id: space.zone_id(),
                    npc: kind,
                    xyz: one.xyz,
                    heading: one.heading,
                    passive: false,
                    patrol_points: Vec::new(),
                };
                let npc = self.insert_spawn(space, &catalog, &spawn, None);
                back.extend(npc.map(|npc| {
                    npc.alive = false;
                    npc.hp = 0;
                    npc.game_id
                }));
            }
            let at = Instant::now() + BACK_AFTER;
            for id in back {
                if let Some(npc) = self.npcs.get_mut(&id) {
                    npc.comes_for_quest();
                    npc.respawn_at = Some(at);
                }
            }
        }
    }

    /// The death of `kind`, who had come back, has ended his part in these tasks of `player`.
    pub fn note_done(
        &mut self,
        space: WorldSpace,
        player: i32,
        kind: QuestNpc,
        tasks: &[(i32, i32)],
    ) {
        let done = tasks.iter();
        let done = done.map(|&(quest, task)| (space, player, quest, task, kind));
        self.events.renewed.extend(done);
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
