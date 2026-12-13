// SPDX-License-Identifier: AGPL-3.0-only

//! Scripted zone events (`dungeonEvents`): the message, abnormality, spawn, despawn, kill,
//! action-script and flag steps that NPC AI works, NPC health thresholds and flags start.
//! Each world space runs its own copy, so a solo quest space replays its scene.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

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
use crate::stat_sheet::StatSheet;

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
    timers: HashMap<(WorldSpace, String), Instant>,
    disabled_groups: HashSet<(WorldSpace, u32)>,
    pending: Vec<(WorldSpace, usize)>,
    /// Player-driven triggers and kill counters.
    pub(super) triggers: super::event_triggers::TriggerState,
}

#[derive(Clone, Copy)]
struct RunningEvent {
    space: WorldSpace,
    event: usize,
    next_task: usize,
    resume_at: Instant,
}

impl EventRuntime {
    pub(super) fn forget_spaces(&mut self, gone: impl Fn(WorldSpace) -> bool) {
        self.running.retain(|run| !gone(run.space));
        self.fired.retain(|(space, _)| !gone(*space));
        self.flags.retain(|(space, _), _| !gone(*space));
        self.timers.retain(|(space, _), _| !gone(*space));
        self.disabled_groups.retain(|(space, _)| !gone(*space));
        self.pending.retain(|(space, _)| !gone(*space));
        self.triggers.forget_space(gone);
    }

    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.running.is_empty() && self.pending.is_empty()
    }
}

impl SpawnedNpc {
    /// Holds an abnormality that blocks damage (`Immunity`).
    pub(super) fn immune(&self, now: Instant, catalog: &RuntimeCatalog) -> bool {
        self.abnormalities.iter().any(|&(id, until)| {
            until > now && catalog.abnormality_has_effect(id, AbnormalityEffectType::Immunity)
        })
    }

    /// What the abnormalities running at `now` allow.
    pub(super) fn current_effects(&self, now: Instant, catalog: &RuntimeCatalog) -> NpcEffects {
        let running = || {
            self.abnormalities
                .iter()
                .filter(move |&&(_, until)| until > now)
                .map(|&(id, _)| id)
        };
        NpcEffects {
            stunned: running()
                .any(|id| catalog.abnormality_has_effect(id, AbnormalityEffectType::Stun)),
            silenced: running().any(|id| catalog.abnormality_blocks_skill(id, &[])),
            skill_move_rate: self.stat_sheet(now, catalog).skill_move_rate() as f32,
        }
    }

    /// Stats after the running abnormalities (including resolved `StatLink` debuffs).
    pub(super) fn stat_sheet(&self, now: Instant, catalog: &RuntimeCatalog) -> StatSheet {
        let mut sheet = StatSheet::default();
        let resolved: Vec<tera_datacenter::StatEffect> = self
            .abnormalities
            .iter()
            .filter(|&&(_, until)| until > now)
            .flat_map(|&(id, _)| {
                self.abnormality_overrides
                    .get(&id)
                    .map_or_else(|| catalog.abnormality_stat_effects(id), Vec::as_slice)
                    .iter()
                    .copied()
            })
            .collect();
        sheet.apply(resolved.iter().map(|effect| (effect, 1)));
        sheet
    }

    /// Starts or refreshes abnormality `id`; returns the frame the viewers need.
    pub(super) fn begin_abnormality(
        &mut self,
        id: u32,
        duration_ms: u64,
        source: u64,
        now: Instant,
        catalog: Option<&RuntimeCatalog>,
        caster_stats: Option<&StatSheet>,
    ) -> Option<Vec<u8>> {
        let refreshed = self.abnormalities.iter().any(|&(known, _)| known == id);
        self.abnormalities.retain(|&(known, _)| known != id);
        self.abnormalities
            .push((id, now + Duration::from_millis(duration_ms)));
        if let Some(catalog) = catalog {
            if let Some(caster) = caster_stats {
                let raw = catalog.abnormality_stat_effects(id);
                if raw.iter().any(|e| e.stat_link.is_some()) {
                    self.abnormality_overrides
                        .insert(id, raw.iter().map(|&e| caster.resolve_effect(e)).collect());
                }
            }
            if !refreshed {
                for (index, tick) in catalog.abnormality_ticks(id).iter().enumerate() {
                    if tick.resource == tera_datacenter::TickResource::Hp {
                        let due = now + Duration::from_millis(u64::from(tick.interval_ms));
                        self.abnormality_ticks.insert((id, index), due);
                    }
                }
            }
        }
        let frame = if refreshed {
            S_ABNORMALITY_REFRESH {
                Target: self.game_id,
                Id: id,
                Duration: duration_ms as i64,
                ..Default::default()
            }
            .encode()
        } else {
            S_ABNORMALITY_BEGIN {
                Target: self.game_id,
                Source: source,
                Id: id,
                Duration: duration_ms as i64,
                ..Default::default()
            }
            .encode()
        };
        frame.ok()
    }

    /// Runs due periodic HP ticks, ends expired abnormalities and tells the viewers. Each ended
    /// abnormality also ends its linked ones (effect 264), applies its follow-up (effect 223)
    /// and its HP change (effect 221). Returns whether any HP change left the NPC without HP.
    pub(super) fn expire_abnormalities(
        &mut self,
        online: &Online,
        now: Instant,
        catalog: Option<&RuntimeCatalog>,
    ) -> bool {
        let before = self.hp;
        if let Some(catalog) = catalog
            && !self.abnormality_ticks.is_empty()
        {
            let immune = self.immune(now, catalog);
            let sheet = self.stat_sheet(now, catalog);
            let heal_received = sheet.get(crate::stat_sheet::Stat::HealReceived).max(0.0);
            let damage_taken = sheet.get(crate::stat_sheet::Stat::DamageTaken).max(0.0);
            let mut due_delta = 0_i64;
            let abnormalities = &self.abnormalities;
            let max_hp = self.max_hp;
            self.abnormality_ticks.retain(|&(id, index), next| {
                let Some(&(_, until)) = abnormalities.iter().find(|&&(known, _)| known == id)
                else {
                    return false;
                };
                let Some(tick) = catalog.abnormality_ticks(id).get(index) else {
                    return false;
                };
                if tick.interval_ms == 0 {
                    if *next <= now {
                        let raw = tick.amount(max_hp);
                        let delta = if raw > 0 {
                            (raw as f64 * heal_received).round() as i64
                        } else if immune {
                            0
                        } else {
                            (raw as f64 * damage_taken).round() as i64
                        };
                        due_delta = due_delta.saturating_add(delta);
                    }
                    return false;
                }
                let interval = Duration::from_millis(u64::from(tick.interval_ms));
                while *next <= now && *next <= until {
                    let raw = tick.amount(max_hp);
                    let delta = if raw > 0 {
                        (raw as f64 * heal_received).round() as i64
                    } else if immune {
                        0
                    } else {
                        (raw as f64 * damage_taken).round() as i64
                    };
                    due_delta = due_delta.saturating_add(delta);
                    *next += interval;
                }
                *next <= until
            });
            if due_delta != 0 {
                self.hp = self.hp.saturating_add(due_delta).clamp(0, self.max_hp);
            }
        }
        let mut ended = Vec::new();
        self.abnormalities.retain(|&(id, until)| {
            let keep = until > now;
            if !keep {
                ended.push(id);
            }
            keep
        });
        let Some(catalog) = catalog else {
            for id in ended {
                self.abnormality_ticks
                    .retain(|&(tick_id, _), _| tick_id != id);
                self.send_abnormality_end(online, id);
            }
            return false;
        };
        for change in ended
            .iter()
            .filter_map(|&id| catalog.abnormality_hp_on_end(id))
        {
            self.hp = change.apply(self.hp, self.max_hp);
        }
        if self.hp != before
            && self.hp > 0
            && let Ok(frame) = (S_CREATURE_CHANGE_HP {
                CurHp: self.hp,
                MaxHp: self.max_hp,
                Diff: self.hp - before,
                Target: self.game_id,
                Source: self.game_id,
                ..Default::default()
            })
            .encode()
        {
            self.broadcast(online, &frame);
        }
        let linked: Vec<u32> = ended
            .iter()
            .flat_map(|&id| catalog.abnormality_ends_with(id))
            .copied()
            .filter(|id| self.abnormalities.iter().any(|&(known, _)| known == *id))
            .collect();
        self.abnormalities.retain(|(id, _)| !linked.contains(id));
        let follow_ups: Vec<u32> = ended
            .iter()
            .flat_map(|&id| catalog.abnormality_then_apply(id))
            .copied()
            .collect();
        for id in ended.into_iter().chain(linked) {
            self.abnormality_ticks
                .retain(|&(tick_id, _), _| tick_id != id);
            self.abnormality_overrides.remove(&id);
            self.send_abnormality_end(online, id);
        }
        for id in follow_ups {
            if let Some(duration) = catalog.abnormality_duration(id)
                && let Some(frame) =
                    self.begin_abnormality(id, duration, self.game_id, now, Some(catalog), None)
            {
                self.broadcast(online, &frame);
            }
        }
        self.hp == 0 && before > 0
    }

    fn send_abnormality_end(&self, online: &Online, id: u32) {
        if let Ok(frame) = (S_ABNORMALITY_END {
            Target: self.game_id,
            Id: id,
        })
        .encode()
        {
            self.broadcast(online, &frame);
        }
    }

    fn matches(&self, space: WorldSpace, npc: EventNpc) -> bool {
        self.space == space && self.alive && self.template.key == npc.key()
    }
}

impl NpcRegistry {
    /// Lets the tick run scripted events, which spawn NPCs from the catalog.
    pub fn attach_catalog(&mut self, catalog: Arc<RuntimeCatalog>) {
        self.catalog = Some(catalog);
    }

    /// Queues the event group an AI work names in the NPC's zone.
    pub(super) fn queue_group(&mut self, space: WorldSpace, group: u32) {
        self.queue_matching(space, |trigger| {
            *trigger == DungeonEventTrigger::Group(group)
        });
    }

    /// Fires `Eliminate(territory_id)` if no living NPCs from `territory_id` remain in `space`.
    pub(super) fn check_eliminate_trigger(&mut self, space: WorldSpace, territory_id: u32) {
        let any_alive = self.npcs.values().any(|npc| {
            npc.space == space && npc.alive && npc.event_territory == Some(territory_id)
        });
        if !any_alive {
            self.queue_matching(space, |trigger| {
                *trigger == DungeonEventTrigger::Eliminate(territory_id)
            });
        }
    }

    /// Fires `NpcReset` events when an NPC leaves combat and resets.
    pub(super) fn queue_npc_reset(&mut self, space: WorldSpace, key: tera_datacenter::QuestNpc) {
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
        for (index, event) in catalog.combat.dungeon_events().in_zone(space.zone_id()) {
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
        self.check_npc_states();
        let mut due_timers = Vec::new();
        self.events.timers.retain(|(space, name), &mut due| {
            if now >= due {
                due_timers.push((*space, name.clone()));
                false
            } else {
                true
            }
        });
        for (space, name) in due_timers {
            self.queue_matching(
                space,
                |trigger| matches!(trigger, DungeonEventTrigger::Timer(t) if *t == name),
            );
        }
        let events = catalog.combat.dungeon_events();
        let mut starts = 0;
        loop {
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
                if running || (!event.repeat && !self.events.fired.insert((space, index))) {
                    continue;
                }
                self.events.running.push(RunningEvent {
                    space,
                    event: index,
                    next_task: 0,
                    resume_at: now,
                });
            }
            let mut running = std::mem::take(&mut self.events.running);
            running.retain_mut(|run| {
                let Some(event) = events.get(run.event) else {
                    return false;
                };
                while run.resume_at <= now {
                    let Some(task) = event.tasks.get(run.next_task) else {
                        return false;
                    };
                    run.next_task += 1;
                    self.run_task(online, &catalog, run.space, &task.action, now);
                    if task.wait_ms > 0 {
                        run.resume_at = now + Duration::from_millis(u64::from(task.wait_ms));
                    }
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

    fn run_task(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        action: &DungeonEventAction,
        now: Instant,
    ) {
        match action {
            DungeonEventAction::Message(message) => self.event_message(online, space, message),
            DungeonEventAction::Abnormality(abnormality) => {
                self.event_abnormality(online, catalog, space, abnormality, now);
            }
            DungeonEventAction::Spawn(territory) => {
                self.spawn_territory(online, catalog, space, *territory);
            }
            DungeonEventAction::Despawn(territory) => {
                self.despawn_territory(online, catalog, space, *territory);
            }
            DungeonEventAction::KillNpc(npc) => {
                let ids: Vec<u64> = self
                    .npcs
                    .values()
                    .filter(|candidate| candidate.matches(space, *npc))
                    .map(|candidate| candidate.game_id)
                    .collect();
                for id in ids {
                    self.kill_npc(online, id, now);
                }
            }
            DungeonEventAction::ActionScript(script) => {
                for npc in self
                    .npcs
                    .values()
                    .filter(|npc| npc.matches(space, script.npc))
                {
                    if let Ok(frame) = (S_START_ACTION_SCRIPT {
                        GameId: npc.game_id,
                        ScriptId: script.script,
                        ..Default::default()
                    })
                    .encode()
                    {
                        npc.broadcast(online, &frame);
                    }
                }
            }
            DungeonEventAction::Flag(flag) => {
                self.events
                    .flags
                    .insert((space, flag.name.clone()), flag.value);
                if flag.value != 0 {
                    let name = flag.name.clone();
                    self.queue_matching(space, |trigger| {
                        matches!(trigger, DungeonEventTrigger::Flag(flag) if *flag == name)
                    });
                }
            }
            DungeonEventAction::Timer(timer) => {
                self.events.timers.insert(
                    (space, timer.name.clone()),
                    now + Duration::from_millis(u64::from(timer.duration_ms)),
                );
            }
            DungeonEventAction::EventState(toggle) => {
                if toggle.enabled {
                    self.events
                        .disabled_groups
                        .remove(&(space, toggle.group_id));
                } else {
                    self.events.disabled_groups.insert((space, toggle.group_id));
                }
            }
            DungeonEventAction::KillInTerritory(kill) => {
                let ids: Vec<u64> = self
                    .npcs
                    .values()
                    .filter(|npc| {
                        npc.space == space
                            && npc.alive
                            && npc.event_territory == Some(kill.territory)
                            && kill
                                .template_id
                                .is_none_or(|id| npc.template.key.template_id == id)
                    })
                    .map(|npc| npc.game_id)
                    .collect();
                for id in ids {
                    self.kill_npc(online, id, now);
                }
            }
            DungeonEventAction::KillCount(counter) => {
                self.set_kill_counter(space, &counter.name, counter.start, &counter.npcs);
            }
            DungeonEventAction::TurnAi(turn) => {
                for npc in self.npcs.values_mut().filter(|npc| {
                    npc.space == space
                        && npc.event_territory == Some(turn.territory)
                        && turn
                            .template_id
                            .is_none_or(|id| npc.template.key.template_id == id)
                }) {
                    npc.ai_off = !turn.on;
                    if npc.ai_off {
                        npc.active_attack = None;
                        npc.next_attack_at = None;
                    }
                }
            }
            DungeonEventAction::UpdateQuest(step) => {
                for player in online.players.values() {
                    if space.contains_player(player.id, player.zone) {
                        let _ = player.work_mailbox.try_send(WorkEvent::QuestTask {
                            quest: step.quest,
                            task: step.task,
                        });
                    }
                }
            }
            DungeonEventAction::PlayMovie(movie) => {
                if let Ok(frame) = (S_PLAY_MOVIE { Movie: *movie }).encode() {
                    broadcast_space(online, space, &frame);
                }
            }
            DungeonEventAction::Wait => {}
        }
    }

    fn event_message(&self, online: &Online, space: WorldSpace, message: &EventMessage) {
        if let Some(npc) = message.npc {
            for speaker in self
                .npcs
                .values()
                .filter(|candidate| candidate.matches(space, npc))
            {
                if let Ok(frame) = (S_QUEST_BALLOON {
                    Message: message.text.clone(),
                    Source: speaker.game_id,
                })
                .encode()
                {
                    speaker.broadcast(online, &frame);
                }
            }
            return;
        }
        if let Ok(frame) = (S_DUNGEON_EVENT_MESSAGE {
            Message: message.text.clone(),
            Type: message.style,
            Chat: message.chat,
            Channel: if message.chat { EVENT_CHAT_CHANNEL } else { 0 },
        })
        .encode()
        {
            broadcast_space(online, space, &frame);
        }
    }

    fn event_abnormality(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        abnormality: &EventAbnormality,
        now: Instant,
    ) {
        let duration_ms = catalog.abnormality_duration(abnormality.id).unwrap_or(0);
        let Some(target) = abnormality.npc else {
            if abnormality.remove || duration_ms == 0 {
                return;
            }
            for player in online.players.values() {
                if space.contains_player(player.id, player.zone) {
                    let _ = player.work_mailbox.try_send(WorkEvent::Abnormality {
                        origin: [player.x, player.y, player.z],
                        radius: WHOLE_SPACE,
                        id: abnormality.id,
                        duration_ms,
                    });
                }
            }
            return;
        };
        for npc in self
            .npcs
            .values_mut()
            .filter(|npc| npc.matches(space, target))
        {
            let had = npc
                .abnormalities
                .iter()
                .any(|&(id, _)| id == abnormality.id);
            npc.abnormalities.retain(|&(id, _)| id != abnormality.id);
            if abnormality.remove {
                if had {
                    npc.send_abnormality_end(online, abnormality.id);
                }
                continue;
            }
            let source = npc.game_id;
            if let Some(frame) = npc.begin_abnormality(
                abnormality.id,
                duration_ms,
                source,
                now,
                Some(catalog),
                None,
            ) {
                npc.broadcast(online, &frame);
            }
        }
    }

    fn spawn_territory(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory_id: u32,
    ) {
        let Some(territory) = catalog.combat.dungeon_events().territory(territory_id) else {
            return;
        };
        if self
            .npcs
            .values()
            .any(|npc| npc.space == space && npc.alive && npc.event_territory == Some(territory_id))
        {
            return;
        }
        for row in &territory.npcs {
            let spawn = NpcSpawn {
                zone_id: space.zone_id(),
                npc: row.npc.key(),
                xyz: [row.x, row.y, row.z],
                heading: row.heading,
                passive: false,
                patrol_points: Vec::new(),
            };
            if let Some(npc) = self.insert_spawn(space, catalog, &spawn, None) {
                npc.event_territory = Some(territory_id);
            }
        }
        notify_space(online, space, || WorkEvent::RefreshNpcs);
    }

    fn despawn_territory(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory_id: u32,
    ) {
        let rows = catalog
            .combat
            .dungeon_events()
            .territory(territory_id)
            .map_or(&[][..], |territory| territory.npcs.as_slice());
        let limit = TERRITORY_MATCH_DISTANCE * TERRITORY_MATCH_DISTANCE;
        let removed: Vec<u64> = self
            .npcs
            .values()
            .filter(|npc| {
                npc.space == space
                    && (npc.event_territory == Some(territory_id)
                        || npc.event_territory.is_none()
                            && rows.iter().any(|row| {
                                row.npc.key() == npc.template.key
                                    && dist_sq_2d([row.x, row.y, row.z], npc.spawn_xyz) <= limit
                            }))
            })
            .map(|npc| npc.game_id)
            .collect();
        for id in removed {
            let Some(npc) = self.npcs.remove(&id) else {
                continue;
            };
            if let Ok(frame) = (S_DESPAWN_NPC {
                GameId: id,
                X: npc.xyz[0],
                Y: npc.xyz[1],
                Z: npc.xyz[2],
                Type: 1,
                ..Default::default()
            })
            .encode()
            {
                for player in online.players.values_mut() {
                    if space.contains_player(player.id, player.zone)
                        && player.visible_npcs.remove(&id)
                    {
                        let _ = player.mailbox.try_send(frame.clone());
                    }
                }
            }
        }
    }

    /// Kills an NPC without an attacker (an event `killNpc`). The player it fought, or else a
    /// player who sees it, receives the kill credit.
    pub(super) fn kill_npc(&mut self, online: &Online, npc_id: u64, now: Instant) {
        let Some(npc) = self.npcs.get_mut(&npc_id).filter(|npc| npc.alive) else {
            return;
        };
        let fought = npc.aggro_target;
        let cancelled = npc.die(now);
        let credited = fought
            .and_then(|id| online.players.get(&id))
            .filter(|player| npc.space.contains_player(player.id, player.zone))
            .or_else(|| {
                online.players.values().find(|player| {
                    npc.space.contains_player(player.id, player.zone)
                        && player.visible_npcs.contains(&npc_id)
                })
            });
        if let Some(player) = credited {
            let _ = player.work_mailbox.try_send(WorkEvent::NpcKilled {
                npc_id,
                xyz: npc.xyz,
                template: Box::new(npc.template.clone()),
            });
        }
        if let Some(attack) = cancelled
            && let Ok(frame) = (S_ACTION_END {
                GameId: npc_id,
                X: npc.xyz[0],
                Y: npc.xyz[1],
                Z: npc.xyz[2],
                Heading: attack.heading,
                TemplateId: npc.template.key.template_id,
                SkillId: attack.skill_id,
                Type: 23,
                ActionId: attack.action_id,
            })
            .encode()
        {
            npc.broadcast(online, &frame);
        }
        npc.set_state(online, NpcStatus::Dead, 0);
        if let Ok(frame) = (S_DESPAWN_NPC {
            GameId: npc_id,
            X: npc.xyz[0],
            Y: npc.xyz[1],
            Z: npc.xyz[2],
            Type: 5,
            ..Default::default()
        })
        .encode()
        {
            npc.broadcast(online, &frame);
        }
        let (space, key, territory) = (npc.space, npc.template.key, npc.event_territory);
        self.check_hp_triggers(npc_id);
        self.on_npc_death(space, key, territory);
        self.forget_if_scripted(npc_id);
    }

    /// Removes a dead NPC that never respawns (work-object and event spawns).
    pub(super) fn forget_if_scripted(&mut self, npc_id: u64) {
        if self.npcs.get(&npc_id).is_some_and(|npc| {
            !npc.alive && (npc.work_origin.is_some() || npc.event_territory.is_some())
        }) {
            self.npcs.remove(&npc_id);
        }
    }
}

impl SpawnedNpc {
    /// Marks the NPC dead and schedules its respawn; returns the attack its death cancels.
    pub(super) fn die(&mut self, now: Instant) -> Option<CancelledNpcAttack> {
        self.hp = 0;
        self.alive = false;
        self.aggro_target = None;
        self.npc_target = None;
        self.air_reaction_until = None;
        self.next_attack_at = None;
        self.combat_ai.reset();
        self.abnormalities.clear();
        self.abnormality_ticks.clear();
        self.abnormality_overrides.clear();
        self.weak_points.clear();
        self.clear_aggro();
        self.end_anger();
        if self.encounter.is_none() && self.event_territory.is_none() {
            let respawn_ms = self.template.behavior.respawn_ms.max(100);
            self.respawn_at = Some(now + Duration::from_millis(respawn_ms));
        }
        self.active_attack.take().map(|attack| CancelledNpcAttack {
            skill_id: attack.skill_id,
            action_id: attack.action_id,
            heading: attack.heading,
        })
    }
}

fn notify_space(online: &Online, space: WorldSpace, event: impl Fn() -> WorkEvent) {
    for player in online.players.values() {
        if space.contains_player(player.id, player.zone) {
            let _ = player.work_mailbox.try_send(event());
        }
    }
}

#[cfg(test)]
mod tests;
