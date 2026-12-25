// SPDX-License-Identifier: AGPL-3.0-only
//! Event triggers that follow players and NPCs rather than an AI work: quest progress,
//! territory entry and exit, NPC states, deaths and kill counters (`DungeonData` event groups).

use std::collections::{HashMap, HashSet};

use tera_datacenter::{DungeonEventTrigger, EventNpc, EventNpcState, QuestNpc};

use super::{NpcRegistry, NpcStatus, WorldSpace, events::Layer};
use crate::party::CopyKind;

/// Per-space state of the player-driven triggers and kill counters.
#[derive(Default)]
pub(super) struct TriggerState {
    /// Watched territories each player stands in.
    inside: HashMap<(WorldSpace, i32), HashSet<u32>>,
    /// The task each player's quests are at, as last reported.
    quest_steps: HashMap<(WorldSpace, i32), HashMap<i32, i32>>,
    /// The quests a player had in a map of its own and has no more.
    given_up: HashSet<(WorldSpace, i32)>,
    /// Running `killCount` counters by name.
    kill_counters: HashMap<(Layer, String), KillCounter>,
    /// The last state an NPC reported, for `npcState`.
    /// Players per space, for `userCountInDungeon`.
    space_counts: HashMap<WorldSpace, u32>,
    /// Players per watched territory, for `userCountInTerritory`.
    territory_counts: HashMap<(WorldSpace, u32), u32>,
    /// Spaces whose players are all dead, for `annihilated`.
    annihilated: HashSet<WorldSpace>,
}

struct KillCounter {
    npcs: Vec<EventNpc>,
    count: u32,
    active: bool,
}

impl TriggerState {
    pub(super) fn forget_layers(&mut self, gone: impl Fn(Layer) -> bool) {
        self.kill_counters.retain(|(layer, _), _| !gone(*layer));
    }

    pub(super) fn forget_space(&mut self, gone: impl Fn(WorldSpace) -> bool) {
        self.inside.retain(|(space, _), _| !gone(*space));
        self.quest_steps.retain(|(space, _), _| !gone(*space));
        self.given_up.retain(|(space, _)| !gone(*space));
        self.space_counts.retain(|space, _| !gone(*space));
        self.territory_counts.retain(|(space, _), _| !gone(*space));
        self.annihilated.retain(|space| !gone(*space));
    }

    /// Whether the player stands inside the watched territory.
    pub(super) fn is_inside(&self, space: WorldSpace, char_id: i32, territory: u32) -> bool {
        self.inside
            .get(&(space, char_id))
            .is_some_and(|inside| inside.contains(&territory))
    }

    /// Forgets a player who left the world, in every space.
    pub(super) fn forget_player(&mut self, char_id: i32) {
        self.inside.retain(|(_, id), _| *id != char_id);
        self.quest_steps.retain(|(_, id), _| *id != char_id);
    }
}

impl NpcRegistry {
    /// Whether a quest that the player had on this map of its own and gave up is back among its
    /// `steps`. The scenes of the map have been played, so it has to start over for the quest. A
    /// dungeon with a price or a limit does not: that would be a second run for nothing.
    pub(crate) fn begins_again(
        &mut self,
        space: WorldSpace,
        char_id: i32,
        steps: &[(i32, i32)],
    ) -> bool {
        if !space.is_for(CopyKind::Private) || self.has_price(space) {
            return false;
        }
        let triggers = &mut self.events.triggers;
        let before = triggers.quest_steps.get(&(space, char_id));
        let has = |quest: i32| steps.iter().any(|&(id, _)| id == quest);
        let lost = before.into_iter().flat_map(HashMap::keys);
        let lost = lost.filter(|&&quest| !has(quest));
        triggers.given_up.extend(lost.map(|&quest| (space, quest)));
        steps
            .iter()
            .any(|&(quest, _)| triggers.given_up.contains(&(space, quest)))
    }

    /// Records a player's quest tasks in `space` and starts the `questProgress` groups of every
    /// task the player newly reached, including the tasks found on the first report.
    pub fn quest_progress(&mut self, space: WorldSpace, char_id: i32, steps: &[(i32, i32)]) {
        let current: HashMap<i32, i32> = steps.iter().copied().collect();
        let previous = self
            .events
            .triggers
            .quest_steps
            .insert((space, char_id), current.clone())
            .unwrap_or_default();
        for (quest, task) in current {
            if previous.get(&quest) != Some(&task) {
                self.queue_matching(space, |trigger| {
                    matches!(trigger, DungeonEventTrigger::QuestProgress(step)
                        if step.quest == quest && step.task == task)
                });
            }
        }
    }

    /// Starts the territory groups a player's move enters or leaves. A dead player (`alive`
    /// false) enters nothing.
    pub fn player_moved(&mut self, space: WorldSpace, char_id: i32, xyz: [f32; 3], alive: bool) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let events = catalog.combat.dungeon_events();
        let now_inside: HashSet<u32> = events
            .watched_territories(space.zone_id())
            .filter(|territory| territory.contains(xyz))
            .map(|territory| territory.id)
            .collect();
        // What a player left behind in another zone starts anew when they come back.
        let inside = &mut self.events.triggers.inside;
        inside.retain(|&(known, id), _| id != char_id || known == space);
        let before = inside
            .insert((space, char_id), now_inside.clone())
            .unwrap_or_default();
        let steps = self
            .events
            .triggers
            .quest_steps
            .get(&(space, char_id))
            .cloned()
            .unwrap_or_default();
        // Territory abnormalities follow the player in and out.
        for &territory in now_inside.symmetric_difference(&before) {
            if !self
                .events
                .abnormal_territories
                .contains(&(space, territory))
            {
                continue;
            }
            let Some(id) = events.territory(territory).and_then(|row| row.abnormality) else {
                continue;
            };
            let event = if now_inside.contains(&territory) {
                let duration_ms = catalog.abnormality_duration(id).unwrap_or(0);
                if !alive || duration_ms == 0 {
                    continue;
                }
                crate::online::WorkEvent::TerritoryAbnormality { id, duration_ms }
            } else {
                crate::online::WorkEvent::EndAbnormality(id)
            };
            self.events.player_events.push((char_id, event));
        }
        for &territory in now_inside.difference(&before) {
            if !alive {
                continue;
            }
            self.queue_matching(space, |trigger| match trigger {
                DungeonEventTrigger::EnterTerritory {
                    territory: watched,
                    npc: None,
                    quest,
                } => {
                    *watched == territory
                        && quest.is_none_or(|step| steps.get(&step.quest) == Some(&step.task))
                }
                _ => false,
            });
        }
        for &territory in before.difference(&now_inside) {
            self.queue_matching(space, |trigger| {
                *trigger == DungeonEventTrigger::LeaveTerritory(territory)
            });
        }
    }

    /// The death of an NPC in `space`: elimination of its event territory and kill counters.
    /// Tells the living members of a dead NPC's `TerritoryData` party in the same space
    /// (see `on_party_member_death`). `party` is its party in an event territory, whose copies
    /// in other territories do not care.
    pub(super) fn notify_party_death(
        &mut self,
        space: WorldSpace,
        key: QuestNpc,
        party: Option<super::events::PartyKey>,
    ) {
        let now = tokio::time::Instant::now();
        let layer = self.events.layer(space);
        for npc in self.npcs.within_mut(space) {
            let member = npc.alive
                && npc.layer() == layer
                && npc
                    .template
                    .behavior
                    .party
                    .as_ref()
                    .is_some_and(|party| party.members.iter().any(|m| m.key() == key));
            let same = party.is_none() || npc.event_party.is_none() || npc.event_party == party;
            if member && same {
                npc.on_party_member_death(now);
            }
        }
    }

    pub(super) fn on_npc_death(
        &mut self,
        space: WorldSpace,
        npc_id: u64,
        key: QuestNpc,
        event_territory: Option<u32>,
        party: Option<super::events::PartyKey>,
    ) {
        let npc = self.npcs.get(&npc_id);
        let (back, layer) = npc.map_or((false, space.into()), |npc| (npc.back, npc.layer()));
        if back {
            // The scripts have counted the first one.
            return;
        }
        self.in_layer(layer, |world| {
            world.count_death(space, key, event_territory, party);
        });
    }

    fn count_death(
        &mut self,
        space: WorldSpace,
        key: QuestNpc,
        event_territory: Option<u32>,
        party: Option<super::events::PartyKey>,
    ) {
        if let Some(territory) = event_territory {
            self.check_eliminate_trigger(space, territory);
        }
        self.notify_party_death(space, key, party);
        self.note_spent(space, key);
        self.end_with_npc(space, key);
        let layer = self.events.layer(space);
        if layer.encore.is_none() {
            self.note_fall(space, key, tokio::time::Instant::now());
        }
        let reached: Vec<(String, u32)> = self
            .events
            .triggers
            .kill_counters
            .iter_mut()
            .filter(|((at, _), counter)| {
                *at == layer
                    && counter.active
                    && (counter.npcs.is_empty() || counter.npcs.iter().any(|npc| npc.key() == key))
            })
            .map(|((_, name), counter)| {
                counter.count += 1;
                (name.clone(), counter.count)
            })
            .collect();
        for (name, count) in reached {
            self.queue_matching(space, |trigger| {
                matches!(trigger, DungeonEventTrigger::KillCount { name: wanted, value }
                    if *wanted == name && *value == count)
            });
        }
    }

    /// Starts (from zero) or stops a kill counter. Stopping the unnamed counter stops all of
    /// them, as the authored stop steps name none.
    pub(super) fn set_kill_counter(
        &mut self,
        space: WorldSpace,
        name: &str,
        start: bool,
        npcs: &[EventNpc],
    ) {
        let layer = self.events.layer(space);
        let counters = &mut self.events.triggers.kill_counters;
        if start {
            counters.insert(
                (layer, name.to_owned()),
                KillCounter {
                    npcs: npcs.to_vec(),
                    count: 0,
                    active: true,
                },
            );
        } else {
            for ((at, counter_name), counter) in counters.iter_mut() {
                if *at == layer && (name.is_empty() || counter_name == name) {
                    counter.active = false;
                }
            }
        }
    }

    /// Whether a living NPC of `key` is in `space`, or `None` when the space has none at all.
    pub fn living(&self, space: WorldSpace, key: QuestNpc) -> Option<bool> {
        let mut found = false;
        for npc in self
            .npcs
            .within(space)
            .filter(|npc| npc.template.key == key)
        {
            if npc.alive {
                return Some(true);
            }
            found = true;
        }
        found.then_some(false)
    }

    /// Brings a killed NPC back where it fell, for tests that do not wait for its respawn.
    #[cfg(test)]
    pub(crate) fn stand_up(&mut self, id: u64) {
        if let Some(npc) = self.npcs.get_mut(&id) {
            npc.alive = true;
            npc.hp = npc.template.max_hp;
            npc.respawn_at = None;
        }
    }

    /// Where a living NPC of `key` stands in `space`.
    #[cfg(test)]
    pub(crate) fn whereabouts(&self, space: WorldSpace, key: QuestNpc) -> Option<[f32; 3]> {
        self.npcs
            .values()
            .find(|npc| npc.space == space && npc.alive && npc.template.key == key)
            .map(|npc| npc.xyz)
    }

    /// A player finished using a work object of `template_id` in `space` (`workObject`).
    pub fn work_object_used(&mut self, space: WorldSpace, template_id: u32) {
        self.queue_matching(space, |trigger| {
            *trigger == DungeonEventTrigger::WorkObject(template_id)
        });
    }

    /// Starts the player-count groups: `userCountInDungeon` when a space's player count
    /// becomes the value, `userCountInTerritory` when a territory's count enters the range,
    /// and `annihilated` when every player of a space has died.
    pub(super) fn check_player_counts(&mut self, online: &crate::online::Online) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let events = catalog.combat.dungeon_events();
        let mut players: HashMap<WorldSpace, (u32, u32)> = HashMap::new();
        for player in online.players.values() {
            let space = WorldSpace::for_player(online, player.zone, player.id);
            if events.has_zone(space.zone_id()) {
                let entry = players.entry(space).or_default();
                entry.0 += 1;
                entry.1 += u32::from(player.hp > 0);
            }
        }
        let triggers = &mut self.events.triggers;
        let mut starts: Vec<(WorldSpace, DungeonEventTrigger)> = Vec::new();
        let mut changed_counts = Vec::new();
        for (&space, &(count, alive)) in &players {
            if triggers.space_counts.insert(space, count) != Some(count) {
                changed_counts.push((space, count));
            }
            if alive == 0 {
                if triggers.annihilated.insert(space) {
                    starts.push((space, DungeonEventTrigger::Annihilated));
                }
            } else {
                triggers.annihilated.remove(&space);
            }
        }
        triggers
            .space_counts
            .retain(|space, _| players.contains_key(space));
        triggers
            .annihilated
            .retain(|space| players.contains_key(space));
        let mut inside: HashMap<(WorldSpace, u32), u32> = HashMap::new();
        for ((space, _), territories) in &triggers.inside {
            for &territory in territories {
                *inside.entry((*space, territory)).or_default() += 1;
            }
        }
        let mut territory_changes = Vec::new();
        let watched: HashSet<(WorldSpace, u32)> = inside
            .keys()
            .copied()
            .chain(triggers.territory_counts.keys().copied())
            .collect();
        for key in watched {
            let now = inside.get(&key).copied().unwrap_or(0);
            let before = triggers.territory_counts.insert(key, now).unwrap_or(0);
            if now != before {
                territory_changes.push((key, before, now));
            }
        }
        triggers.territory_counts.retain(|_, count| *count > 0);
        for (space, trigger) in starts {
            self.queue_matching(space, |candidate| *candidate == trigger);
        }
        for (space, count) in changed_counts {
            self.queue_matching(space, |trigger| {
                *trigger == DungeonEventTrigger::UserCountInDungeon(count)
            });
        }
        for ((space, territory), before, now) in territory_changes {
            self.queue_matching(space, |trigger| {
                matches!(trigger, DungeonEventTrigger::UserCountInTerritory { territory: watched, min, max }
                    if *watched == territory
                        && (*min..=*max).contains(&now)
                        && !(*min..=*max).contains(&before))
            });
        }
    }

    /// Starts the `npcState` groups of NPCs that entered combat or caution since the last
    /// tick.
    pub(super) fn check_npc_states(&mut self) {
        let mut entered = Vec::new();
        for npc in self.npcs.awake_mut() {
            if std::mem::replace(&mut npc.noted_state, npc.state) == npc.state {
                continue;
            }
            let state = match npc.state {
                NpcStatus::Combat => EventNpcState::Combat,
                NpcStatus::Caution => EventNpcState::Caution,
                _ => continue,
            };
            entered.push((npc.layer(), npc.template.key, state));
        }
        for (layer, key, state) in entered {
            self.in_layer(layer, |world| {
                world.queue_matching(layer.space, |trigger| {
                    matches!(trigger, DungeonEventTrigger::NpcState { npc, state: wanted }
                        if npc.key() == key && *wanted == state)
                });
            });
        }
    }
}
