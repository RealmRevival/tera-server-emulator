// SPDX-License-Identifier: AGPL-3.0-only

//! Scripted zone events (`dungeonEvents`): the message, abnormality, spawn, despawn, kill,
//! action-script and flag steps that NPC AI works, NPC health thresholds and flags start.
//! Each world space runs its own copy, so a solo quest space replays its scene.

mod abnormalities;
pub(super) use abnormalities::Applied;
pub(in crate::game::npcs) use abnormalities::Repeat;
mod clears;
mod death;
mod gauges;
mod tasks;
mod territory;
mod timers;
mod waves;
pub(super) use waves::PartyKey;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;

use tera_assets::effects::AbnormalityEffectType;
use tera_datacenter::{
    DungeonEventAction, DungeonEventTrigger, EventAbnormality, EventMessage, EventNpc, NpcSpawn,
    RuntimeCatalog,
};
use tera_protocol::{packets::*, wire::Packet};

use super::{
    CancelledNpcAttack, NpcEffects, NpcRegistry, NpcStatus, SpawnedNpc, WorldSpace,
    broadcast_space, dist_sq_2d,
};
use crate::online::{Online, WorkEvent};
use crate::stat_sheet::{Stat, StatSheet};

/// Chat channel of event messages that also print in chat.
const EVENT_CHAT_CHANNEL: u32 = 27;
/// Distance within which a despawn step matches a placed NPC to its territory row.
const TERRITORY_MATCH_DISTANCE: f32 = 50.0;
/// Event starts handled in one tick; flags can start further events in the same tick.
const MAX_STARTS_PER_TICK: usize = 64;
/// Radius covering every player of a space for player abnormalities.
const WHOLE_SPACE: f32 = 1.0e6;

#[derive(Default)]
pub(super) struct EventRuntime {
    running: Vec<RunningEvent>,
    /// Non-repeating events that already ran in a space.
    fired: HashSet<(WorldSpace, usize)>,
    flags: HashMap<(WorldSpace, String), i32>,
    timers: HashMap<(WorldSpace, String), timers::Timer>,
    /// The timer players see, and who has been told.
    shown_timers: HashMap<WorldSpace, (String, HashSet<i32>)>,
    disabled_groups: HashSet<(WorldSpace, u32)>,
    pending: Vec<(WorldSpace, usize)>,
    /// Territories that lost their last living NPC since the last spawn step.
    cleared: HashSet<(WorldSpace, u32)>,
    /// How often a despawn step took living NPCs of a territory away.
    removals: HashMap<(WorldSpace, u32), u32>,
    /// NPCs of event territories that come back.
    respawns: Vec<waves::Respawn>,
    /// Where the random placements of a territory start, by zone; see [`waves`].
    starts: HashMap<(i32, u32), [f32; 3]>,
    /// NPCs of event territories that are dead for good, by territory.
    fallen: HashMap<(WorldSpace, u32), Vec<tera_datacenter::EventTerritoryNpc>>,
    /// Tasks of players that have brought their monsters back: space, player, quest and task.
    renewed: HashSet<(WorldSpace, i32, i32, i32)>,
    /// The NPCs that clear a dungeon or that a request asks for, once they are dead.
    spent: HashMap<WorldSpace, clears::Spent>,
    /// How far a party placed in formation stands from its own places.
    formations: HashMap<PartyKey, [f32; 3]>,
    /// Player-driven triggers and kill counters.
    pub(super) triggers: super::event_triggers::TriggerState,
    /// Named event gauges (`eventGage`) by space and whitespace-free name.
    gauges: HashMap<(WorldSpace, String), gauges::Gauge>,
    /// Territories whose abnormality a `turnAbnormalityTerritory` step turned on.
    pub(super) abnormal_territories: HashSet<(WorldSpace, u32)>,
    /// Player notices produced outside the tick (territory abnormalities), delivered by it.
    pub(super) player_events: Vec<(i32, WorkEvent)>,
}

#[derive(Clone)]
struct RunningEvent {
    space: WorldSpace,
    event: usize,
    next_task: usize,
    /// The alternative it runs, of an event with several.
    choice: u16,
    resume_at: Instant,
    /// Territories that have to lose their last NPC before the next task runs, with their
    /// `removals` when the wait began.
    waits_for: Vec<(u32, u32)>,
}

impl EventRuntime {
    pub(super) fn forget_spaces(&mut self, gone: impl Fn(WorldSpace) -> bool) {
        self.running.retain(|run| !gone(run.space));
        self.fired.retain(|(space, _)| !gone(*space));
        self.flags.retain(|(space, _), _| !gone(*space));
        self.timers.retain(|(space, _), _| !gone(*space));
        self.shown_timers.retain(|space, _| !gone(*space));
        self.disabled_groups.retain(|(space, _)| !gone(*space));
        self.pending.retain(|(space, _)| !gone(*space));
        self.cleared.retain(|(space, _)| !gone(*space));
        self.removals.retain(|(space, _), _| !gone(*space));
        self.respawns.retain(|respawn| !gone(respawn.space));
        self.fallen.retain(|(space, _), _| !gone(*space));
        self.renewed.retain(|(space, ..)| !gone(*space));
        self.spent.retain(|space, _| !gone(*space));
        self.formations.retain(|party, _| !gone(party.space));
        self.gauges.retain(|(space, _), _| !gone(*space));
        self.abnormal_territories.retain(|(space, _)| !gone(*space));
        self.triggers.forget_space(gone);
    }

    /// Forgets the events in `space` that `own` names, whatever they are at, and their flags.
    pub(super) fn forget_events(
        &mut self,
        space: WorldSpace,
        own: impl Fn(usize) -> bool,
        flags: impl Fn(&str) -> bool,
    ) {
        self.running
            .retain(|run| run.space != space || !own(run.event));
        self.pending
            .retain(|&(at, index)| at != space || !own(index));
        self.fired.retain(|&(at, index)| at != space || !own(index));
        self.flags
            .retain(|(at, name), _| *at != space || !flags(name));
    }

    /// Queues an event that runs once, unless it has.
    pub(super) fn queue_once(&mut self, space: WorldSpace, index: usize) {
        if !self.fired.contains(&(space, index)) && !self.pending.contains(&(space, index)) {
            self.pending.push((space, index));
        }
    }

    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.running.is_empty() && self.pending.is_empty()
    }
}

impl NpcRegistry {
    /// Lets the tick run scripted events, which spawn NPCs from the catalog.
    pub fn attach_catalog(&mut self, catalog: Arc<RuntimeCatalog>) {
        self.catalog = Some(catalog);
    }

    /// Sets a flag of `space`; a non-zero value starts the groups waiting for it, those that
    /// wait for several flags once all of them are set.
    pub(super) fn set_event_flag(&mut self, space: WorldSpace, name: &str, value: i32) {
        let name = name.trim();
        self.events.flags.insert((space, name.to_owned()), value);
        if value == 0 {
            return;
        }
        let flags = std::mem::take(&mut self.events.flags);
        let set = |name: &str| {
            let flag = flags.get(&(space, name.to_owned()));
            flag.is_some_and(|value| *value != 0)
        };
        self.queue_matching(space, |trigger| match trigger {
            DungeonEventTrigger::Flag(names) => {
                let mut names = names.split(',').map(str::trim);
                names.clone().any(|other| other == name) && names.all(set)
            }
            _ => false,
        });
        self.events.flags = flags;
    }

    /// Queues the event group an AI work names in the NPC's zone.
    pub(super) fn queue_group(&mut self, space: WorldSpace, group: u32) {
        self.queue_matching(space, |trigger| {
            *trigger == DungeonEventTrigger::Group(group)
        });
    }

    /// Fires `NpcReset` events when an NPC leaves combat and resets. What its lost HP have set
    /// off ends, if it may happen again, and what they were about to set off does not begin. An
    /// NPC that is whole again has the AI it begins with.
    pub(super) fn queue_npc_reset(&mut self, space: WorldSpace, key: tera_datacenter::QuestNpc) {
        if let Some(catalog) = self.catalog.clone() {
            let events = catalog.combat.dungeon_events();
            // A death is no wound: that of another NPC of the kind goes on.
            let by_wounds = |index: usize| {
                events.get(index).filter(|event| {
                    matches!(event.trigger, DungeonEventTrigger::NpcHp(hp)
                        if hp.npc.key() == key && hp.percent > 0.0)
                })
            };
            let ends = |index| by_wounds(index).is_some_and(|event| event.repeat);
            let running = &mut self.events.running;
            running.retain(|run| run.space != space || !ends(run.event));
            let pending = &mut self.events.pending;
            pending.retain(|&(at, index)| at != space || by_wounds(index).is_none());
            let npcs = self.npcs.within(space).filter(|npc| {
                npc.ai_switched && npc.template.key == key && !npc.in_fight && npc.heals()
            });
            for id in npcs.map(|npc| npc.game_id).collect::<Vec<_>>() {
                if let Some(npc) = self.npcs.get_mut(&id)
                    && let Some(own) = catalog.combat.npc_ai(key, 0)
                {
                    npc.take_ai(own);
                    npc.ai_switched = false;
                }
            }
        }
        self.queue_matching(
            space,
            |trigger| matches!(trigger, DungeonEventTrigger::NpcReset(npc) if npc.key() == key),
        );
    }

    pub(super) fn queue_matching(
        &mut self,
        space: WorldSpace,
        matches: impl Fn(&DungeonEventTrigger) -> bool,
    ) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let events = catalog.combat.dungeon_events();
        let missions = self.missions.in_space(space);
        let of_missions = missions.flat_map(|mission| events.of_mission(mission));
        for (index, event) in events.in_zone(space.zone_id()).chain(of_missions) {
            if matches(&event.trigger) {
                self.events.pending.push((space, index));
            }
        }
    }

    /// Queues the health-threshold events an NPC's current HP has reached, once per life.
    pub(super) fn check_hp_triggers(&mut self, npc_id: u64) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let Some(npc) = self.npcs.get_mut(&npc_id) else {
            return;
        };
        let percent = if npc.max_hp > 0 {
            npc.hp.max(0) as f64 * 100.0 / npc.max_hp as f64
        } else {
            0.0
        };
        for (index, event) in catalog.combat.dungeon_events().in_zone(npc.space.zone_id()) {
            if let DungeonEventTrigger::NpcHp(trigger) = event.trigger
                && trigger.npc.key() == npc.template.key
                && percent <= f64::from(trigger.percent)
                && !npc.hp_events_fired.contains(&index)
            {
                npc.hp_events_fired.push(index);
                self.events.pending.push((npc.space, index));
            }
        }
    }

    /// Starts queued events and runs every task that is due.
    pub(super) fn run_events(&mut self, online: &mut Online, now: Instant) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        self.run_missions(online, &catalog, now);
        self.check_npc_states();
        self.check_player_counts(online);
        self.update_geo(online, now);
        self.respawn_event_npcs(online, now);
        for (char_id, event) in std::mem::take(&mut self.events.player_events) {
            if let Some(player) = online.players.get(&char_id) {
                let _ = player.work_mailbox.try_send(event);
            }
        }
        self.run_timers(online, now);
        let events = catalog.combat.dungeon_events();
        let mut starts = 0;
        loop {
            self.end_called_off_events();
            for (space, index) in std::mem::take(&mut self.events.pending) {
                starts += 1;
                let Some(event) = events.get(index) else {
                    continue;
                };
                if let DungeonEventTrigger::Group(id) = event.trigger
                    && self.events.disabled_groups.contains(&(space, id))
                {
                    continue;
                }
                let running = self
                    .events
                    .running
                    .iter()
                    .any(|run| run.space == space && run.event == index);
                // A reset cleans up after every try, even where the data has it once: what it
                // cleans up comes back with every try, too (emulator choice).
                let again =
                    event.repeat || matches!(event.trigger, DungeonEventTrigger::NpcReset(_));
                if running || (!again && !self.events.fired.insert((space, index))) {
                    continue;
                }
                let choice = event.choose(self.unit_roll());
                self.events.running.push(RunningEvent {
                    space,
                    event: index,
                    next_task: 0,
                    choice,
                    resume_at: now,
                    waits_for: Vec::new(),
                });
            }
            let mut running = std::mem::take(&mut self.events.running);
            running.retain_mut(|run| {
                let Some(event) = events.get(run.event) else {
                    return false;
                };
                let mission = events.mission_of(run.event);
                run.waits_for.retain(|(id, _)| self.is_held(run.space, *id));
                while run.resume_at <= now && run.waits_for.is_empty() {
                    let Some(task) = event.tasks.get(run.next_task) else {
                        return false;
                    };
                    run.next_task += 1;
                    if task.choice != run.choice {
                        continue;
                    }
                    self.run_task(online, &catalog, (run.space, mission), &task.action, now);
                    if task.wait_ms > 0 {
                        run.resume_at = now + Duration::from_millis(u64::from(task.wait_ms));
                    }
                    run.waits_for = self.still_held(run.space, &task.wait_cleared);
                }
                run.next_task < event.tasks.len()
            });
            // Events started during this pass (flags, kills) run in the next loop.
            running.append(&mut self.events.running);
            self.events.running = running;
            if self.events.pending.is_empty() || starts >= MAX_STARTS_PER_TICK {
                break;
            }
        }
    }
}

pub(super) fn notify_space(online: &Online, space: WorldSpace, event: impl Fn() -> WorkEvent) {
    for player in online.players.within(space) {
        let _ = player.work_mailbox.try_send(event());
    }
}

#[cfg(test)]
pub(super) mod tests;
