// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::game::npcs::missions::audience;

impl NpcRegistry {
    pub(super) fn run_task(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        action: &DungeonEventAction,
        now: Instant,
    ) {
        let layer = self.events.layer(space);
        let mission = layer.mission;
        if layer.encore.is_some() && belongs_to_dungeon(action) {
            return;
        }
        match action {
            DungeonEventAction::Message(message) => {
                self.event_message(online, (space, mission), message);
            }
            DungeonEventAction::Abnormality(abnormality) => {
                self.event_abnormality(online, catalog, (space, mission), abnormality, now);
            }
            DungeonEventAction::Spawn(territory) => {
                self.spawn_territory(online, catalog, space, *territory);
                self.sync_gauges(space);
                if let Some(mission) = mission {
                    self.claim_for_mission(catalog, space, *territory, mission);
                }
            }
            DungeonEventAction::Despawn(territory) => {
                self.despawn_territory(online, catalog, space, *territory);
            }
            DungeonEventAction::KillNpc(npc) => {
                let ids: Vec<u64> = self
                    .npcs
                    .within(space)
                    .filter(|candidate| candidate.matches(layer, *npc))
                    .map(|candidate| candidate.game_id)
                    .collect();
                for id in ids {
                    self.kill_npc(online, id, None, now);
                }
            }
            DungeonEventAction::ActionScript(script) => {
                for npc in self
                    .npcs
                    .within(space)
                    .filter(|npc| npc.matches(layer, script.npc))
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
                self.set_event_flag(space, &flag.name, flag.value);
            }
            DungeonEventAction::Timer(timer) => {
                self.set_timer(online, space, timer, now);
            }
            DungeonEventAction::EventState(toggle) => {
                let key = (self.events.layer(space), toggle.group_id);
                self.events.groups.insert(key, toggle.enabled);
            }
            DungeonEventAction::KillInTerritory(kill) => {
                let ids: Vec<u64> = self
                    .npcs
                    .within(space)
                    .filter(|npc| {
                        npc.alive
                            && npc.layer() == layer
                            && npc.event_territory == Some(kill.territory)
                            && kill
                                .template_id
                                .is_none_or(|id| npc.template.key.template_id == id)
                    })
                    .map(|npc| npc.game_id)
                    .collect();
                for id in ids {
                    self.kill_npc(online, id, None, now);
                }
            }
            DungeonEventAction::KillCount(counter) => {
                self.set_kill_counter(space, &counter.name, counter.start, &counter.npcs);
            }
            DungeonEventAction::TurnAi(turn) => {
                for npc in self.npcs.within_mut(space).filter(|npc| {
                    npc.layer() == layer
                        && npc.event_territory == Some(turn.territory)
                        && turn
                            .template_id
                            .is_none_or(|id| npc.template.key.template_id == id)
                }) {
                    npc.turn_ai(online, turn.on);
                }
            }
            DungeonEventAction::UpdateQuest(step) => {
                for player in online.players.within(space) {
                    let _ = player.work_mailbox.try_send(WorkEvent::QuestTask {
                        quest: step.quest,
                        task: step.task,
                    });
                }
            }
            DungeonEventAction::PlayMovie(movie) => {
                if let Ok(frame) = (S_PLAY_MOVIE { Movie: *movie }).encode() {
                    broadcast_space(online, space, &frame);
                }
            }
            DungeonEventAction::EventGauge(change) => self.change_gauge(online, space, change),
            DungeonEventAction::AbnormalityTerritory(toggle) => {
                self.toggle_abnormal_territory(online, catalog, space, *toggle);
            }
            DungeonEventAction::CameraSet(toggle) => {
                let [current, max] = catalog
                    .combat
                    .dungeon_events()
                    .territory(toggle.territory)
                    .and_then(|row| row.camera)
                    .unwrap_or_default();
                if let Ok(frame) = (S_DUNGEON_CAMERA_SET {
                    Enabled: toggle.on,
                    Default: if toggle.on { current } else { 0 },
                    Max: if toggle.on { max } else { 0 },
                })
                .encode()
                {
                    broadcast_space(online, space, &frame);
                }
            }
            DungeonEventAction::DynamicGeo(id) => self.open_door(online, space, *id),
            DungeonEventAction::Shuttle(id) => self.call_shuttle(space, *id, now),
            DungeonEventAction::MovePlayers(step) => {
                for player in online.players.within(space) {
                    if !step.alive_only || player.hp > 0 {
                        let _ = player.work_mailbox.try_send(WorkEvent::Teleport {
                            zone: step.zone,
                            xyz: [step.x, step.y, step.z],
                            heading: step.heading,
                        });
                    }
                }
            }
            DungeonEventAction::Sound(sound) => {
                if let Ok(frame) = (S_PLAY_EVENT_SOUND {
                    Id: sound.id,
                    Type: sound.kind,
                    Enabled: sound.on,
                })
                .encode()
                {
                    broadcast_space(online, space, &frame);
                }
            }
            DungeonEventAction::ChangePatternList(change) => {
                for npc in self
                    .npcs
                    .within_mut(space)
                    .filter(|npc| npc.matches(layer, change.npc))
                {
                    npc.combat_ai.change_pattern_list(change.list);
                }
            }
            DungeonEventAction::NpcAi(change) => {
                let Some(ai) = catalog.combat.npc_ai(change.npc.key(), change.ai) else {
                    return;
                };
                for npc in self
                    .npcs
                    .within_mut(space)
                    .filter(|npc| npc.matches(layer, change.npc))
                {
                    npc.take_ai(ai);
                    npc.ai_switched = change.ai != 0;
                }
            }
            DungeonEventAction::Guide(step) => {
                if let Some(mission) = mission {
                    self.change_guides(online, mission, step);
                }
            }
            DungeonEventAction::MissionPoint(way) => {
                if let Some(mission) = mission {
                    self.turn_mission_points(catalog, mission, way.id, way.on);
                }
            }
            DungeonEventAction::MissionProgress(by) => {
                if let Some(mission) = mission {
                    self.advance_mission(online, catalog, mission, *by);
                }
            }
            DungeonEventAction::MissionProgressTo(progress) => {
                if let Some(mission) = mission {
                    self.set_mission_progress(online, catalog, mission, *progress);
                }
            }
            DungeonEventAction::LoseHealth(loss) => {
                let mut dead = Vec::new();
                for npc in self.npcs.within_mut(space) {
                    if npc.matches(layer, loss.npc) {
                        let lost = npc.max_hp as f64 * f64::from(loss.percent) / 100.0;
                        npc.hp -= lost.round() as i64;
                        if npc.hp <= 0 {
                            dead.push(npc.game_id);
                        }
                    }
                }
                if let Some(mission) = mission {
                    self.note_health(mission, loss.npc.key());
                }
                for id in dead {
                    self.kill_npc(online, id, None, now);
                }
            }
            DungeonEventAction::Bring(step) => self.queue_drop(layer, step, now),
            DungeonEventAction::MissionHealth(step) => {
                if let Some(mission) = mission {
                    self.watch_health(online, catalog, mission, step);
                }
            }
            DungeonEventAction::MissionStart(place) => {
                if let Some(mission) = mission {
                    self.move_mission_start(mission, vec![*place]);
                }
            }
            DungeonEventAction::MissionRevive(place) => {
                if let Some(mission) = mission {
                    self.move_mission_revive(online, mission, &[*place]);
                }
            }
            DungeonEventAction::MissionStarts(places) => {
                if let Some(mission) = mission {
                    self.move_mission_start(mission, places.iter().map(place_of).collect());
                }
            }
            DungeonEventAction::MissionRevives(places) => {
                if let Some(mission) = mission {
                    let places: Vec<_> = places.iter().map(place_of).collect();
                    self.move_mission_revive(online, mission, &places);
                }
            }
            DungeonEventAction::Dialog(id) => {
                if let Ok(frame) = (S_EVENT_DIALOG { Dialog: *id }).encode() {
                    for player in audience(online, space, mission) {
                        let _ = player.mailbox.try_send(frame.clone());
                    }
                }
            }
            DungeonEventAction::NpcSkill(order) => {
                for npc in self.npcs.within_mut(space) {
                    if npc.matches(layer, order.npc) {
                        npc.ordered = Some(order.skill);
                    }
                }
            }
            DungeonEventAction::Goal(goal) => self.set_goal(online, space, goal),
            DungeonEventAction::GoalOff(id) => self.end_goal(online, space, *id),
            DungeonEventAction::Scene(scene) => self.set_scene(online, space, scene),
            DungeonEventAction::PartOpen(step) => {
                self.open_part(online, layer, &step.at, step.on);
            }
            DungeonEventAction::PartBreak(part) => self.break_part(layer, part),
            DungeonEventAction::Background(group) => self.set_background(online, space, *group),
            DungeonEventAction::NpcPose(pose) => self.set_pose(layer, pose),
            DungeonEventAction::NpcBody(body) => self.set_body(layer, body),
            DungeonEventAction::LookAt(look) => {
                let mut npcs = self.npcs.within(space);
                if let Some(npc) = npcs.find(|npc| npc.matches(layer, look.npc))
                    && let Ok(frame) = (S_DUNGEON_LOOK_AT_NPC {
                        GameId: npc.game_id,
                        Action: i32::from(look.once),
                        On: look.on,
                        ..Default::default()
                    })
                    .encode()
                {
                    broadcast_space(online, space, &frame);
                }
            }
            DungeonEventAction::Wait => {}
        }
    }

    /// Turns a territory abnormality on or off and gives it to, or takes it from, the players
    /// standing inside.
    fn toggle_abnormal_territory(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        toggle: tera_datacenter::EventTerritoryToggle,
    ) {
        let key = (space, toggle.territory);
        let changed = if toggle.on {
            self.events.abnormal_territories.insert(key)
        } else {
            self.events.abnormal_territories.remove(&key)
        };
        let Some(id) = catalog
            .combat
            .dungeon_events()
            .territory(toggle.territory)
            .and_then(|row| row.abnormality)
        else {
            return;
        };
        if !changed {
            return;
        }
        let duration_ms = catalog.abnormality_duration(id).unwrap_or(0);
        for player in online.players.within(space) {
            if !self
                .events
                .triggers
                .is_inside(space, player.id, toggle.territory)
            {
                continue;
            }
            let event = if toggle.on {
                if player.hp <= 0 || duration_ms == 0 {
                    continue;
                }
                WorkEvent::TerritoryAbnormality { id, duration_ms }
            } else {
                WorkEvent::EndAbnormality(id)
            };
            let _ = player.work_mailbox.try_send(event);
        }
    }

    fn event_message(
        &self,
        online: &Online,
        (space, mission): (WorldSpace, Option<usize>),
        message: &EventMessage,
    ) {
        if let Some(npc) = message.npc {
            for speaker in self
                .npcs
                .within(space)
                .filter(|candidate| candidate.matches(self.events.layer(space), npc))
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
            for player in audience(online, space, mission) {
                let _ = player.mailbox.try_send(frame.clone());
            }
        }
    }

    pub(super) fn event_abnormality(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        (space, mission): (WorldSpace, Option<usize>),
        abnormality: &EventAbnormality,
        now: Instant,
    ) {
        let duration_ms = catalog.abnormality_duration(abnormality.id).unwrap_or(0);
        let layer = self.events.layer(space);
        let Some(target) = abnormality.npc else {
            if layer.encore.is_some() {
                self.lend(online, layer, abnormality, duration_ms, now);
                return;
            }
            let alive = |player: &&crate::online::Player| player.hp > 0 || !abnormality.alive_only;
            for player in audience(online, space, mission).filter(alive) {
                // From now on it is the dungeon's.
                self.end_loan(online, space, player.id, abnormality.id);
                if abnormality.remove {
                    let event = WorkEvent::EndAbnormality(abnormality.id);
                    let _ = player.work_mailbox.try_send(event);
                } else if duration_ms > 0 {
                    let _ = player.work_mailbox.try_send(WorkEvent::Abnormality {
                        origin: [player.x, player.y, player.z],
                        radius: WHOLE_SPACE,
                        id: abnormality.id,
                        duration_ms,
                        links: Vec::new(),
                        strength: 1.0,
                        from: None,
                    });
                }
            }
            return;
        };
        for npc in self
            .npcs
            .within_mut(space)
            .filter(|npc| npc.matches(layer, target))
        {
            let by = Applied {
                catalog,
                now,
                source: npc.game_id,
                caster: None,
                strength: 1.0,
            };
            let frames = if abnormality.remove {
                npc.remove_abnormality(abnormality.id, by)
            } else {
                npc.apply_abnormality(abnormality.id, duration_ms, by)
            };
            for frame in frames {
                npc.broadcast(online, &frame);
            }
        }
    }
}

impl SpawnedNpc {
    /// Goes on with another AI, whose patterns begin anew; the attack under way ends as it would.
    /// An AI without attacks is a monster that does not fight.
    pub(super) fn take_ai(&mut self, ai: Option<&std::sync::Arc<tera_datacenter::NpcCombatAi>>) {
        self.template.behavior.combat_ai = ai.cloned();
        self.combat_ai.change_ai();
        self.ai_off = ai.is_some_and(|ai| ai.attacks.is_empty());
        if self.ai_off {
            self.drop_attack();
            self.next_attack_at = None;
        }
    }
}

fn place_of(&[x, y, z, heading]: &[f32; 4]) -> tera_datacenter::MissionPlace {
    tera_datacenter::MissionPlace {
        x,
        y,
        z,
        heading: heading as i16,
    }
}

/// Whether a step changes what belongs to the dungeon and to everybody in it. The fight of one who is
/// back for a quest goes without such steps, so that nothing has to be put back after it.
fn belongs_to_dungeon(action: &DungeonEventAction) -> bool {
    matches!(
        action,
        DungeonEventAction::AbnormalityTerritory(_)
            | DungeonEventAction::CameraSet(_)
            | DungeonEventAction::Sound(_)
            | DungeonEventAction::Goal(_)
            | DungeonEventAction::GoalOff(_)
            | DungeonEventAction::LookAt(_)
            | DungeonEventAction::Background(_)
            | DungeonEventAction::Scene(_)
            | DungeonEventAction::DynamicGeo(_)
            | DungeonEventAction::Shuttle(_)
            | DungeonEventAction::MovePlayers(_)
    )
}
