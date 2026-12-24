// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use tera_datacenter::QuestNpc;
use tokio::sync::mpsc;

use super::*;
use crate::game::npcs::events::tests::{BOSS, DEVICE, ZONE, catalog_with, player};
use crate::online::Players;

/// Two take part at once, from level 5 to 9, within 500 of the middle. The boss of the catalog
/// stands there and leaves. The first turn comes after ten seconds, the next a minute later.
const MISSION: &str = r#"{"fieldMissions": [{
    "zoneId": 9088, "id": 2, "area": 70, "minLevel": 5, "maxLevel": 9, "members": 2,
    "teleportMembers": 1, "lastsS": 30, "staysS": 5,
    "schedule": {"group": 1, "place": 0, "places": 2, "everyS": 30, "firstS": 10},
    "start": {"x": 60.0, "y": 0.0, "z": 0.0},
    "clears": [{"huntingZoneId": 88, "templateId": 5000}],
    "points": [{"id": 1, "abnormality": 7, "points": 40}, {"id": 2, "abnormality": 7, "points": 90},
        {"id": 3, "abnormality": 8, "points": 5}],
    "events": [
        {"zoneId": 9088, "trigger": "initialize", "tasks": [
            {"action": {"missionPoint": {"id": 1, "on": true}}},
            {"action": {"guide": {"change": "add", "guides": [0]}}}]},
        {"zoneId": 9088, "trigger": {"missionTimer": 20}, "tasks": [
            {"action": {"spawn": 71}},
            {"action": {"dialog": 700102001}},
            {"action": {"missionProgress": 60000}}]},
        {"zoneId": 9088, "trigger": {"missionProgress": 50}, "tasks": [
            {"action": {"missionPoint": {"id": 1}}},
            {"action": {"missionPoint": {"id": 2, "on": true}}}]}],
    "territories": [
        {"id": 70, "fence": [[-500, -500], [500, -500], [500, 500], [-500, 500]],
            "minZ": -100, "maxZ": 100, "eventOnly": true},
        {"id": 71, "npcs": [{"npc": {"huntingZoneId": 88, "templateId": 6000},
            "x": 120.0, "y": 0.0, "z": 0.0}], "eventOnly": true}]}]}"#;

struct World {
    registry: NpcRegistry,
    players: Players,
    begun: Instant,
    /// Milliseconds since then.
    clock: u64,
}

impl World {
    fn new() -> Self {
        let catalog = Arc::new(catalog_with(MISSION));
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(WorldSpace::Shared(ZONE), &catalog);
        Self {
            registry,
            players: Players::default(),
            begun: Instant::now(),
            clock: 0,
        }
    }

    fn join(&mut self, id: i32, level: i32, x: f32) -> Inbox {
        let (mailbox, frames) = mpsc::channel(256);
        let (work, events) = mpsc::channel(4);
        let mut one = player(&self.registry, mailbox, work);
        (one.id, one.level, one.x) = (id, level, x);
        self.players.lock().players.insert(id, one);
        Inbox { frames, events }
    }

    /// Runs the world until `second`.
    fn until(&mut self, second: u64) {
        let usage = crate::fallbacks::Usage::default();
        while self.clock < second * 1_000 {
            let now = self.begun + Duration::from_millis(self.clock);
            self.registry.tick_at(&self.players, &usage, None, now);
            self.clock += 100;
        }
    }

    fn put(&self, id: i32, x: f32) {
        self.players.lock().players.get_mut(&id).unwrap().x = x;
    }

    fn takes_part(&self, id: i32) -> bool {
        self.players.lock().players[&id].mission.is_some()
    }

    fn mark(&self, id: i32, abnormality: u32) {
        let mut online = self.players.lock();
        let seat = online.players.get_mut(&id).unwrap().mission.as_mut();
        seat.unwrap().marks.push(abnormality);
    }

    fn stands(&self, key: QuestNpc) -> bool {
        let mut npcs = self.registry.npcs.values();
        npcs.any(|npc| npc.alive && npc.template.key == key)
    }
}

struct Inbox {
    frames: mpsc::Receiver<Vec<u8>>,
    events: mpsc::Receiver<WorkEvent>,
}

impl Inbox {
    fn opcodes(&mut self) -> Vec<u16> {
        let frames = std::iter::from_fn(|| self.frames.try_recv().ok());
        frames
            .map(|frame| tera_protocol::field_u16(&frame, 2).unwrap())
            .collect()
    }

    fn points(&mut self) -> Vec<i64> {
        let events = std::iter::from_fn(|| self.events.try_recv().ok());
        events
            .filter_map(|event| match event {
                WorkEvent::GuardianPoints { points, .. } => Some(points),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn whoever_stands_in_the_area_and_has_the_level_takes_part() {
    let mut world = World::new();
    let mut near = world.join(1, 5, 60.0);
    let mut young = world.join(2, 4, 60.0);
    let mut far = world.join(3, 5, 900.0);
    world.until(9);
    assert!(!world.takes_part(1), "before its turn");
    world.until(12);
    assert!(world.takes_part(1) && !world.takes_part(2) && !world.takes_part(3));
    let told = near.opcodes();
    for wanted in [
        S_FIELD_EVENT_ON_ENTER::OPCODE,
        S_FIELD_EVENT_PROGRESS_INFO::OPCODE,
        S_FIELD_EVENT_PROGRESS_TIMER::OPCODE,
    ] {
        assert!(told.contains(&wanted), "{wanted}");
    }

    // The others see who comes and hear nothing of the mission.
    near.opcodes();
    world.until(22);
    let told = near.opcodes();
    assert!(told.contains(&S_EVENT_DIALOG::OPCODE));
    assert!(told.contains(&S_FIELD_EVENT_PROGRESS_INFO::OPCODE));
    for passer_by in [&mut young, &mut far] {
        let told = passer_by.opcodes();
        assert!(!told.contains(&S_EVENT_DIALOG::OPCODE));
        assert!(!told.contains(&S_FIELD_EVENT_ON_ENTER::OPCODE));
        assert!(!told.contains(&S_FIELD_EVENT_PROGRESS_INFO::OPCODE));
    }

    // One leaves, the other comes.
    world.put(1, 900.0);
    world.put(3, 60.0);
    world.until(24);
    assert!(!world.takes_part(1) && world.takes_part(3));
    assert!(near.opcodes().contains(&S_FIELD_EVENT_ON_LEAVE::OPCODE));
}

#[test]
fn a_full_mission_takes_the_next_one_when_somebody_leaves() {
    let mut world = World::new();
    let inboxes: Vec<Inbox> = (1..=3).map(|id| world.join(id, 5, 60.0)).collect();
    world.until(12);
    let part: Vec<i32> = (1..=3).filter(|&id| world.takes_part(id)).collect();
    assert_eq!(part.len(), 2);
    let out = (1..=3).find(|id| !part.contains(id)).unwrap();
    let catalog = world.registry.catalog.clone().unwrap();
    let way = |id, level| {
        world
            .registry
            .way_to_mission(&catalog, (ZONE, 2), (id, level))
    };
    assert_eq!(way(part[0], 5).unwrap_err(), MissionRefusal::TakesPart);
    assert_eq!(way(out, 5).unwrap_err(), MissionRefusal::Full);
    assert_eq!(way(out, 4).unwrap_err(), MissionRefusal::Level);

    // A lost connection makes room as well.
    world.players.lock().players.remove(&part[0]);
    world.until(14);
    assert!(world.takes_part(out));
    drop(inboxes);
}

#[test]
fn ordinary_monsters_leave_for_the_time_of_the_mission() {
    let mut world = World::new();
    let mut inbox = world.join(1, 5, 60.0);
    world.until(9);
    assert!(world.stands(BOSS));
    world.until(12);
    assert!(!world.stands(BOSS) && !world.stands(DEVICE));
    world.until(22);
    assert!(world.stands(DEVICE), "the step at 20 seconds brings it");
    let catalog = world.registry.catalog.clone().unwrap();
    let shown = world.registry.ongoing_missions(&catalog);
    assert_eq!((shown.len(), shown[0].zone, shown[0].id), (1, ZONE, 2));

    // Ten seconds, thirty of the mission and five more.
    world.until(47);
    assert!(world.stands(BOSS) && !world.stands(DEVICE));
    assert!(!world.takes_part(1));
    assert!(inbox.opcodes().contains(&S_FIELD_EVENT_ON_LEAVE::OPCODE));
    // Nothing runs and nothing is shown in the turn of a place without a mission.
    assert!(world.registry.ongoing_missions(&catalog).is_empty());
    world.until(69);
    assert!(world.registry.ongoing_missions(&catalog).is_empty());

    // The next turn plays the scene again from the start.
    world.until(82);
    assert!(world.stands(DEVICE) && !world.stands(BOSS) && world.takes_part(1));
}

#[test]
fn points_come_by_the_ways_that_are_on_and_wait_for_a_full_mailbox() {
    let mut world = World::new();
    let mut inbox = world.join(1, 5, 60.0);
    world.until(12);
    inbox.points();
    world.mark(1, 7);
    world.mark(1, 8);
    world.until(13);
    // The second way for the same abnormality is off, and so is that for the other one.
    assert_eq!(inbox.points(), [40]);
    world.until(22);
    world.mark(1, 7);
    world.until(23);
    assert_eq!(inbox.points(), [90]);

    // Four events fill the mailbox. The points come once there is room.
    let work = world.players.lock().players[&1].work_mailbox.clone();
    while work.try_send(WorkEvent::ShieldBroken).is_ok() {}
    world.mark(1, 7);
    world.until(24);
    world.mark(1, 7);
    world.until(25);
    assert!(inbox.points().is_empty());
    world.until(26);
    assert_eq!(inbox.points(), [180]);
}

/// The training as GF's catalog has it, with somebody who stands in the right corner at every
/// beat, somebody who never moves, and a passer-by without the level.
#[test]
#[ignore = "requires a local GF catalog"]
fn gf_a_flawless_training_gives_the_points_of_its_table() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map_or_else(
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"),
        std::path::PathBuf::from,
    );
    let mut catalog = RuntimeCatalog::from_cache(&path).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let catalog = Arc::new(catalog);
    let mission = catalog.combat.dungeon_events().missions()[0].clone();
    assert_eq!((mission.zone_id, mission.id), (7001, 2));
    let mut world = World {
        registry: NpcRegistry::default(),
        players: Players::default(),
        begun: Instant::now(),
        clock: 0,
    };
    world.registry.attach_catalog(catalog.clone());
    let space = WorldSpace::Shared(mission.zone_id);
    world.registry.ensure_space(space, &catalog);
    let middle = [49_142.336_f32, -10_107.643, -176.05];
    let mut inboxes: Vec<Inbox> = [(1, 65), (2, 70), (3, 30)]
        .map(|(id, level)| {
            let mut inbox = world.join(id, level, 0.0);
            let mut online = world.players.lock();
            let mut one = online.players.remove(&id).unwrap();
            (one.zone, one.x, one.y, one.z) = (7001, middle[0] + 60.0, middle[1], middle[2]);
            online.players.insert(id, one);
            drop(online);
            inbox.opcodes();
            inbox
        })
        .into_iter()
        .collect();
    assert!(
        world
            .registry
            .gm_mission(&mut world.players.lock(), &catalog, (7001, 2), true)
    );
    // The rest of the map takes time and has no part in this.
    world.registry.npcs.clear();
    let usage = crate::fallbacks::Usage::default();
    let mut points = [0_i64; 3];
    let mut beats = 0;
    let mut last = None;
    let mut lost = [0; 3];
    for tick in 0..3_620_u64 {
        let now = world.begun + Duration::from_millis(tick * 100);
        {
            // Everybody sees everything, and the first one steps into the right corner.
            let floor = world.registry.npcs.within(space).find_map(|npc| {
                let attack = npc.active_attack.as_ref()?;
                // The next one to strike is the last, for whoever is wrong; the other is right.
                let area = attack.impacts.first()?.areas.first()?;
                let turn = (npc.heading as f32 / 32_768.0 * 180.0 + area.rotate_angle).to_radians();
                (npc.on_orders && attack.impacts.len() == 2).then_some((
                    attack.action_id,
                    turn.cos(),
                    turn.sin(),
                ))
            });
            let seen: std::collections::HashSet<u64> =
                world.registry.npcs.keys().copied().collect();
            let mut online = world.players.lock();
            for one in online.players.values_mut() {
                one.visible_npcs = seen.clone();
            }
            if let Some((action, x, y)) = floor {
                let one = online.players.get_mut(&1).unwrap();
                (one.x, one.y) = (middle[0] + x * 60.0, middle[1] + y * 60.0);
                if last.replace(action) != Some(action) {
                    beats += 1;
                }
            }
        }
        world.registry.tick_at(&world.players, &usage, None, now);
        // Afterwards the monsters of the place come back, and they strike like any other.
        if tick < 3_600 {
            let online = world.players.lock();
            lost = [1, 2, 3].map(|id| online.players[&id].max_hp - online.players[&id].hp);
        }
        for (sum, inbox) in points.iter_mut().zip(&mut inboxes) {
            *sum += inbox.points().iter().sum::<i64>();
            inbox.opcodes();
        }
    }
    eprintln!("points {points:?} and lost health {lost:?} in {beats} beats");
    // A wrong answer is the weakest hit there is.
    assert_eq!(
        (lost[0], lost[2]),
        (0, 0),
        "who is right, and who only passes by"
    );
    assert!((1..=beats).contains(&lost[1]), "{lost:?}");
    // Four beats of the tutorial, and 4, 5 and 6 or 7 in the three rounds of each part.
    let (least, most) = (582_552 + 4 * 5_244, 692_748 + 4 * 5_244);
    assert!((least..=most).contains(&points[0]), "{points:?}");
    assert!(points[1] < points[0] / 2, "{points:?}");
    assert_eq!(points[2], 0, "a passer-by without the level");
    let online = world.players.lock();
    assert!(online.players.values().all(|one| one.mission.is_none()));
}
