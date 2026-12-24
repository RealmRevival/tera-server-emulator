// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use tokio::sync::mpsc::{Receiver, channel};

use super::super::tests::{BOSS, ZONE, catalog_with, player};
use super::*;
use crate::online::Players;

const SPACE: WorldSpace = WorldSpace::Shared(ZONE);
const SCENERY: &str = r#"{"dungeonEvents": [
    {"zoneId": 9088, "trigger": {"flag": "goal"}, "repeat": true, "tasks": [
        {"action": {"goal": {"id": 4, "text": {"huntingZoneId": 3001, "templateId": 911},
            "x": 10.0, "y": 20.0, "z": 30.0}}}]},
    {"zoneId": 9088, "trigger": {"flag": "done"}, "tasks": [{"action": {"goalOff": 4}}]},
    {"zoneId": 9088, "trigger": {"flag": "fans"}, "repeat": true, "tasks": [
        {"action": {"scene": {"name": "Fan01a", "on": true, "overlap": true}}},
        {"action": {"background": 2}}]},
    {"zoneId": 9088, "trigger": {"flag": "pose"}, "tasks": [
        {"action": {"npcPose": {"npc": {"huntingZoneId": 88, "templateId": 5000},
            "idle": "Wait", "run": "Walk"}}},
        {"action": {"npcBody": {"npc": {"huntingZoneId": 88, "templateId": 5000},
            "cylinder": 2}}},
        {"action": {"lookAt": {"npc": {"huntingZoneId": 88, "templateId": 5000},
            "on": true}}}]}]}"#;

struct Stage {
    registry: NpcRegistry,
    players: Players,
}

impl Stage {
    fn new() -> Self {
        let catalog = Arc::new(catalog_with(SCENERY));
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(SPACE, &catalog);
        Self {
            registry,
            players: Players::default(),
        }
    }

    /// Somebody comes who sees every NPC.
    fn enter(&self, id: i32) -> Receiver<Vec<u8>> {
        let (mailbox, inbox) = channel(256);
        let mut one = player(&self.registry, mailbox, channel(64).0);
        one.id = id;
        self.players.lock().players.insert(id, one);
        inbox
    }

    fn set(&mut self, flag: &str) {
        self.registry.set_event_flag(SPACE, flag, 1);
        self.tick();
    }

    fn tick(&mut self) {
        let usage = crate::fallbacks::Usage::default();
        self.registry.tick(&self.players, &usage, None);
    }
}

fn heard<P: Packet>(inbox: &mut Receiver<Vec<u8>>) -> Vec<P> {
    std::iter::from_fn(|| inbox.try_recv().ok())
        .filter_map(|frame| (frame[2..4] == P::OPCODE.to_le_bytes()).then(|| P::decode(&frame)))
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_goal_is_told_once_and_again_to_who_comes_later() {
    let mut stage = Stage::new();
    let mut first = stage.enter(1);
    stage.set("goal");
    let goal = heard::<S_DUNGEON_GUIDE_ON>(&mut first);
    let at = |goal: &S_DUNGEON_GUIDE_ON| (goal.HuntingZoneId, goal.TemplateId, goal.ZoneId);
    assert_eq!(goal.iter().map(at).collect::<Vec<_>>(), [(3001, 911, ZONE)]);
    assert_eq!((goal[0].Id, goal[0].X, goal[0].Z), (4, 10.0, 30.0));
    stage.tick();
    assert!(heard::<S_DUNGEON_GUIDE_ON>(&mut first).is_empty());

    let mut second = stage.enter(2);
    stage.tick();
    assert_eq!(heard::<S_DUNGEON_GUIDE_ON>(&mut second).len(), 1);
    assert!(heard::<S_DUNGEON_GUIDE_ON>(&mut first).is_empty());

    // The map of the client would keep the goal of a dungeon the player has left.
    let mut gone = stage.players.lock().players.remove(&2).unwrap();
    gone.zone = 5;
    stage.players.lock().players.insert(2, gone);
    stage.tick();
    assert_eq!(heard::<S_DUNGEON_GUIDE_OFF>(&mut second).len(), 1);

    stage.set("done");
    assert_eq!(heard::<S_DUNGEON_GUIDE_OFF>(&mut first).len(), 1);
    assert!(heard::<S_DUNGEON_GUIDE_OFF>(&mut second).is_empty());
    let mut third = stage.enter(3);
    stage.tick();
    assert!(heard::<S_DUNGEON_GUIDE_ON>(&mut third).is_empty());
}

#[test]
fn scenes_and_the_background_stay_for_who_comes_later() {
    let mut stage = Stage::new();
    let mut first = stage.enter(1);
    stage.set("fans");
    stage.set("fans");
    let scenes = heard::<S_DUNGEON_CONSOLE_EVENT>(&mut first);
    assert_eq!(scenes.len(), 1, "a scene that plays is not told again");
    assert_eq!(scenes[0].Events[0].Name, "Fan01a");
    assert!(scenes[0].Overlap);
    let mut second = stage.enter(2);
    stage.tick();
    assert_eq!(heard::<S_DUNGEON_VISIBLE_BG>(&mut second)[0].Group, 2);
}

#[test]
fn a_pose_waits_for_whoever_sees_the_npc_later() {
    let mut stage = Stage::new();
    let mut first = stage.enter(1);
    let boss = {
        let mut npcs = stage.registry.npcs.values();
        npcs.find(|npc| npc.template.key == BOSS).unwrap().game_id
    };
    let hide = |stage: &Stage, hidden: bool| {
        let mut online = stage.players.lock();
        let seen = &mut online.players.get_mut(&1).unwrap().visible_npcs;
        if hidden {
            seen.remove(&boss)
        } else {
            seen.insert(boss)
        }
    };
    hide(&stage, true);
    stage.set("pose");
    let frames: Vec<_> = std::iter::from_fn(|| first.try_recv().ok()).collect();
    let is = |frame: &Vec<u8>, code: u16| frame[2..4] == code.to_le_bytes();
    let count = |frames: &[Vec<u8>], code| frames.iter().filter(|frame| is(frame, code)).count();
    assert_eq!(count(&frames, S_DUNGEON_LOOK_AT_NPC::OPCODE), 1);
    assert_eq!(count(&frames, S_DUNGEON_CHANGE_NPC_ANIM::OPCODE), 0);
    for _ in 0..2 {
        hide(&stage, false);
        stage.tick();
        stage.tick();
        let frames: Vec<_> = std::iter::from_fn(|| first.try_recv().ok()).collect();
        assert_eq!(count(&frames, S_DUNGEON_CHANGE_NPC_ANIM::OPCODE), 1);
        assert_eq!(count(&frames, S_DUNGEON_CHANGE_NPC_CYLINDER::OPCODE), 1);
        // The NPC leaves the screen, and comes back with its own pose.
        hide(&stage, true);
        stage.tick();
    }
}

#[test]
fn a_goal_stays_in_the_copy_of_its_party() {
    let mut stage = Stage::new();
    let copy = crate::npcs::CopyId::private(7);
    let space = WorldSpace::Copy(ZONE, copy);
    let catalog = stage.registry.catalog.clone().unwrap();
    stage.registry.ensure_space(space, &catalog);
    let mut outside = stage.enter(1);
    let mut inside = stage.enter(2);
    let mut one = stage.players.lock().players.remove(&2).unwrap();
    one.instance = Some(copy);
    stage.players.lock().players.insert(2, one);
    for flag in ["goal", "fans"] {
        stage.registry.set_event_flag(space, flag, 1);
    }
    stage.tick();
    stage.tick();
    let told: Vec<_> = std::iter::from_fn(|| inside.try_recv().ok()).collect();
    let is = |code: u16| {
        told.iter()
            .filter(move |frame| frame[2..4] == code.to_le_bytes())
    };
    assert_eq!(is(S_DUNGEON_GUIDE_ON::OPCODE).count(), 1);
    assert_eq!(is(S_DUNGEON_CONSOLE_EVENT::OPCODE).count(), 1);
    assert_eq!(is(S_DUNGEON_VISIBLE_BG::OPCODE).count(), 1);
    assert!(heard::<S_DUNGEON_GUIDE_ON>(&mut outside).is_empty());
}

#[test]
fn the_fight_of_one_who_is_back_for_a_quest_moves_no_goal() {
    let mut stage = Stage::new();
    let mut first = stage.enter(1);
    let catalog = stage.registry.catalog.clone().unwrap();
    let events = catalog.combat.dungeon_events();
    let goal = events.in_zone(ZONE).find_map(|(_, event)| {
        let task = &event.tasks[0].action;
        matches!(task, DungeonEventAction::Goal(_)).then_some(task)
    });
    let goal = goal.unwrap();
    let players = stage.players.clone();
    let mut run = |encore: Option<QuestNpc>| {
        let layer = Layer {
            encore,
            ..SPACE.into()
        };
        stage.registry.in_layer(layer, |registry| {
            let mut online = players.lock();
            registry.run_task(&mut online, &catalog, SPACE, goal, Instant::now());
        });
        stage.tick();
    };
    run(Some(BOSS));
    assert!(heard::<S_DUNGEON_GUIDE_ON>(&mut first).is_empty());
    run(None);
    assert_eq!(heard::<S_DUNGEON_GUIDE_ON>(&mut first).len(), 1);
}
