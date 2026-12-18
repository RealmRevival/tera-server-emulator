// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

impl NpcRegistry {
    pub(super) fn run_task(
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
                self.sync_gauges(space);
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
            DungeonEventAction::EventGauge(change) => self.change_gauge(online, space, change),
            DungeonEventAction::ChangePatternList(change) => {
                for npc in self
                    .npcs
                    .values_mut()
                    .filter(|npc| npc.matches(space, change.npc))
                {
                    npc.combat_ai.change_pattern_list(change.list);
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
}
