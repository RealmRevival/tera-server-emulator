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

/// The local GF catalog, read once for all tests that need it.
pub(in crate::game::npcs) fn gf_catalog() -> Arc<RuntimeCatalog> {
    static CATALOG: std::sync::OnceLock<Arc<RuntimeCatalog>> = std::sync::OnceLock::new();
    let load = || {
        let path = std::env::var_os("TERA_TEST_CATALOG").map_or_else(
            || std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"),
            std::path::PathBuf::from,
        );
        let mut catalog = RuntimeCatalog::from_cache(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        Arc::new(catalog)
    };
    CATALOG.get_or_init(load).clone()
}

impl World {
    fn new() -> Self {
        Self::with(catalog_with(MISSION))
    }

    fn with(catalog: RuntimeCatalog) -> Self {
        let catalog = Arc::new(catalog);
        let mut world = Self::with_arc(catalog.clone());
        let space = WorldSpace::Shared(ZONE);
        world.registry.ensure_space(space, &catalog);
        world
    }

    fn with_arc(catalog: Arc<RuntimeCatalog>) -> Self {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog);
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
    let mut way = |id, level| {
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

/// Half of the progress is the health of a boss that a step brings, and the damage to it gives
/// points: twice as much for one player as for each of two.
const HUNT: &str = r#"{"fieldMissions": [{
    "zoneId": 9088, "id": 3, "area": 70, "minLevel": 5, "maxLevel": 9, "members": 9,
    "teleportMembers": 5, "lastsS": 60, "staysS": 5,
    "schedule": {"group": 1, "place": 0, "places": 1, "everyS": 900, "firstS": 1},
    "start": {"x": 60.0, "y": 0.0, "z": 0.0}, "revive": {"x": 400.0, "y": 0.0, "z": 0.0},
    "clears": [{"huntingZoneId": 88, "templateId": 5000}],
    "points": [{"id": 1, "damage": 0.5}], "balance": [901, 902],
    "events": [
        {"zoneId": 9088, "trigger": "initialize", "tasks": [
            {"action": {"missionHealth": {"npc": {"huntingZoneId": 88, "templateId": 6000}, "by": 50000}}},
            {"action": {"missionPoint": {"id": 1, "on": true}}},
            {"action": {"spawn": 71}}]},
        {"zoneId": 9088, "trigger": {"missionProgress": 50}, "tasks": [
            {"action": {"missionHealth": {}}},
            {"action": {"dialog": 1}}]}],
    "territories": [
        {"id": 70, "fence": [[-500, -500], [500, -500], [500, 500], [-500, 500]],
            "minZ": -100, "maxZ": 100, "eventOnly": true},
        {"id": 71, "npcs": [{"npc": {"huntingZoneId": 88, "templateId": 6000},
            "x": 120.0, "y": 0.0, "z": 0.0}], "eventOnly": true}]}]}"#;

const BALANCE: &str = r#"[
    {"Id":901,"DurationMs":99999999,"IsBuff":true,"Kind":7777,"Level":99,
        "SkillEffects":[{"Type":104,"Method":3,"Value":4.0}],
        "TooltipValues":[{"EffectType":325,"Value":0.25}]},
    {"Id":902,"DurationMs":99999999,"IsBuff":true,"Kind":7777,"Level":99,
        "SkillEffects":[{"Type":104,"Method":3,"Value":2.0}],
        "TooltipValues":[{"EffectType":325,"Value":0.5}]}]"#;

impl World {
    /// Lets `player` strike the monster `key` for `damage`; the health it lost.
    fn strike(&mut self, player: i32, key: QuestNpc, damage: i64) -> i64 {
        let space = self.players.lock().players[&player].zone;
        let space = WorldSpace::Shared(space);
        let id = {
            let mut npcs = self.registry.npcs.within(space);
            let found = npcs.find(|npc| npc.alive && npc.template.key == key);
            found.expect("it stands there").game_id
        };
        // Whoever fights it sees it; it would go home and heal otherwise.
        for one in self.players.lock().players.values_mut() {
            one.visible_npcs.insert(id);
        }
        let hit = self.registry.apply_damage(space, id, player, damage);
        hit.map_or(0, |hit| hit.applied_damage)
    }

    fn percent(&self) -> i32 {
        let catalog = self.registry.catalog.clone().unwrap();
        self.registry.ongoing_missions(&catalog)[0].percent
    }
}

#[test]
fn points_follow_a_players_own_damage_however_many_take_part() {
    let mut world = World::with(crate::game::npcs::events::tests::catalog_of(HUNT, BALANCE));
    let mut alice = world.join(1, 5, 60.0);
    world.until(3);
    // Alone she takes four times the health, a quarter of which counts.
    assert_eq!(world.strike(1, DEVICE, 100), 400);
    world.until(4);
    assert_eq!(alice.points(), [50]);
    assert_eq!(world.percent(), 3, "400 of 6000 for half of the progress");

    let mut boris = world.join(2, 5, 60.0);
    world.until(6);
    assert_eq!(world.strike(1, DEVICE, 100), 200);
    // Brawlers get a little more for theirs.
    world.players.lock().players.get_mut(&2).unwrap().class = 10;
    assert_eq!(world.strike(2, DEVICE, 1_000), 2_000);
    // Whoever passes by takes health from it and gets nothing.
    let mut passer_by = world.join(3, 70, 60.0);
    assert_eq!(world.strike(3, DEVICE, 100), 200);
    world.until(8);
    assert_eq!((alice.points(), boris.points()), (vec![50], vec![585]));
    assert!(passer_by.points().is_empty());

    // The last blow is not worth more than the health that is left.
    assert_eq!(world.strike(1, DEVICE, 1_000_000), 3_200);
    world.until(10);
    assert_eq!(alice.points(), [800]);
    assert_eq!(world.percent(), 50);
    let told = alice.opcodes();
    assert!(
        told.contains(&S_EVENT_DIALOG::OPCODE),
        "the step at half of the progress"
    );
}

/// Two missions of one map call a flag, a timer and a counter alike. Only the second waits for
/// them, and only the first ever sets them off. The map waits for the flag as well.
#[test]
fn missions_and_their_map_keep_their_flags_timers_and_counters_apart() {
    let mission = |id: i32, area: u32, events: &str| {
        format!(
            r#"{{"zoneId": 9088, "id": {id}, "area": {area}, "minLevel": 5, "maxLevel": 9,
            "members": 9, "teleportMembers": 5, "lastsS": 60, "staysS": 5,
            "schedule": {{"group": {id}, "place": 0, "places": 1, "everyS": 900, "firstS": 1}},
            "start": {{"x": 60.0, "y": 0.0, "z": 0.0}}, "events": [{events}],
            "territories": [{{"id": {area}, "fence": [[-500, -500], [500, -500], [500, 500],
                [-500, 500]], "minZ": -100, "maxZ": 100, "eventOnly": true}}]}}"#
        )
    };
    let count = r#"{"killCount": {"name": "k", "start": true}}"#;
    let sets = format!(
        r#"{{"zoneId": 9088, "trigger": "initialize", "tasks": [{{"action": {count}}},
            {{"action": {{"timer": {{"name": "t", "action": "start", "forward": true, "value": 0,
                "hidden": true}}}}}},
            {{"action": {{"spawn": 71}}, "waitMs": 1000}},
            {{"action": {{"flag": {{"name": "f", "value": 1}}}}}},
            {{"action": {{"killNpc": {{"huntingZoneId": 88, "templateId": 6000}}}}}}]}}"#
    );
    let waits = |dialog: i32| {
        let on = [
            r#"{"flag": "f"}"#,
            r#"{"timer": {"name": "t", "value": 2}}"#,
            r#"{"killCount": {"name": "k", "value": 1}}"#,
        ];
        let events = on.map(|trigger| {
            format!(
                r#"{{"zoneId": 9088, "trigger": {trigger}, "tasks": [
                    {{"action": {{"dialog": {dialog}}}}}]}}"#
            )
        });
        events.join(",")
    };
    let content = format!(
        r#"{{"fieldMissions": [{}, {}], "dungeonEvents": [{}], "eventTerritories": [
            {{"id": 71, "npcs": [{{"npc": {{"huntingZoneId": 88, "templateId": 6000}},
                "x": 120.0, "y": 0.0, "z": 0.0}}], "eventOnly": true}}]}}"#,
        mission(2, 70, &format!("{sets},{}", waits(1))),
        mission(3, 72, &waits(2)),
        waits(3),
    );
    let mut world = World::with(catalog_with(&content));
    let _alice = world.join(1, 5, 60.0);
    world.until(8);
    let events = world.registry.catalog.clone().unwrap();
    let events = events.combat.dungeon_events();
    let space = WorldSpace::Shared(ZONE);
    let fired = |layer: Layer, index: usize| world.registry.events.has_run(layer, index);
    let ran = |mission: usize| {
        let layer = Layer::of_mission(space, mission);
        let all = events.of_mission(mission);
        all.filter(|(index, _)| fired(layer, *index)).count()
    };
    assert_eq!((ran(0), ran(1)), (4, 0));
    let of_map = events.in_zone(ZONE);
    assert!(
        !of_map
            .into_iter()
            .any(|(index, _)| fired(space.into(), index))
    );
    // The missions are over after 66 seconds, and nothing of them is left.
    world.until(70);
    assert!(world.registry.events.is_idle());
}

#[test]
fn what_nobody_can_strike_gives_no_points() {
    let safe = r#""untouchable": [{"huntingZoneId": 88, "templateId": 6000}], "points""#;
    let hunt = HUNT.replacen(r#""points""#, safe, 1);
    let mut world = World::with(crate::game::npcs::events::tests::catalog_of(&hunt, BALANCE));
    let mut alice = world.join(1, 5, 60.0);
    world.until(3);
    assert_eq!(world.strike(1, DEVICE, 100), 0);
    world.until(5);
    assert!(alice.points().is_empty() && world.percent() == 0);
}

#[test]
fn its_monsters_leave_those_alone_who_only_pass_by() {
    let mut world = World::with(crate::game::npcs::events::tests::catalog_of(HUNT, BALANCE));
    let _inboxes = [world.join(1, 5, 60.0), world.join(3, 70, 60.0)];
    world.until(3);
    let spares = |world: &World, id: i32| {
        let mut npcs = world.registry.npcs.values();
        let device = npcs.find(|npc| npc.template.key == DEVICE).unwrap();
        device.spares(&world.players.lock().players[&id])
    };
    assert!(!spares(&world, 1) && spares(&world, 3));
    // Whoever strikes first has to take what comes back.
    world.strike(3, DEVICE, 10);
    assert!(!spares(&world, 3));
}

#[test]
fn a_monster_that_was_dead_before_comes_back_no_sooner() {
    let mut world = World::with(crate::game::npcs::events::tests::catalog_of(HUNT, BALANCE));
    let _inbox = world.join(1, 5, 60.0);
    let later = world.begun + Duration::from_secs(500);
    for npc in world.registry.npcs.within_mut(WorldSpace::Shared(ZONE)) {
        (npc.alive, npc.hp, npc.respawn_at) = (false, 0, Some(later));
    }
    world.until(490);
    assert!(!world.stands(BOSS), "the mission was over after 66 seconds");
    world.until(502);
    assert!(world.stands(BOSS));
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_eyes_wide_open_can_be_won_and_pays_by_damage() {
    play_hunt((7003, 1), 62_600_018, &[1, 5], 142_560);
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_the_crustacean_can_be_cracked_and_pays_by_damage() {
    play_hunt((7014, 2), 62_100_020, &[1, 5], 86_130);
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_a_bad_day_at_bleakrock_ends_with_its_boss() {
    play_hunt((7012, 1), 62_700_022, &[2], 105_837);
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_the_shadow_of_the_gutrends_can_be_won() {
    play_hunt((7011, 1), 62_200_016, &[2], 353_565);
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_the_escape_from_balders_refuge_can_be_won() {
    play_hunt((7015, 1), 62_000_007, &[2], 374_220);
}

/// A hunt as GF's catalog has it, for as many players as `parties` says, who strike whatever can be struck.
/// All together they get `most` points for each of them, however many they are. The scene waits
/// for them at `arena`.
fn play_hunt(place: (i32, i32), arena: u32, parties: &[i32], most: i64) {
    let catalog = gf_catalog();
    let blow = if most > 200_000 { 2_000_000 } else { 500_000 };
    for &players in parties {
        let missions = catalog.combat.dungeon_events().missions();
        let wanted = |it: &&FieldMission| (it.zone_id, it.id) == place;
        let mission = missions.iter().find(wanted).unwrap().clone();
        let arena = catalog.combat.dungeon_events().territory(arena).unwrap();
        let corners = arena.fence.len() as f32;
        let middle = |axis: usize| arena.fence.iter().map(|at| at[axis]).sum::<f32>() / corners;
        let middle = [middle(0), middle(1), (arena.min_z + arena.max_z) / 2.0];
        let mut world = World::with_arc(catalog.clone());
        let space = WorldSpace::Shared(mission.zone_id);
        let mut inboxes: Vec<Inbox> = (1..=players)
            .map(|id| {
                let inbox = world.join(id, 68, middle[0]);
                let mut online = world.players.lock();
                let mut one = online.players.remove(&id).unwrap();
                (one.zone, one.y, one.z) = (place.0, middle[1], middle[2]);
                online.players.insert(id, one);
                inbox
            })
            .collect();
        let start = |world: &mut World| {
            let mut online = world.players.lock();
            world
                .registry
                .gm_mission(&mut online, &catalog, place, true)
        };
        assert!(start(&mut world));
        // The rest of the map takes time and has no part in this.
        world.registry.npcs.clear();
        let usage = crate::fallbacks::Usage::default();
        let mut points = vec![0_i64; players as usize];
        let (mut won, mut bosses) = (None, BTreeSet::new());
        let long = u64::from(mission.lasts_s + mission.stays_s) * 10;
        for tick in 0..long + 100 {
            {
                let seen: std::collections::HashSet<u64> =
                    world.registry.npcs.keys().copied().collect();
                let mut online = world.players.lock();
                for one in online.players.values_mut() {
                    (one.hp, one.visible_npcs) = (one.max_hp, seen.clone());
                    one.abnormalities.clear();
                }
            }
            let now = world.begun + Duration::from_millis(tick * 100);
            world.registry.tick_at(&world.players, &usage, None, now);
            // One blow a second.
            let standing = world.registry.npcs.within(space).find(|npc| {
                let struck = npc.alive && npc.mission.is_some() && npc.can_be_attacked();
                struck && !npc.untouchable && !npc.on_orders
            });
            let standing = standing.map(|npc| (npc.game_id, npc.template.key, npc.xyz));
            if let Some((id, key, xyz)) = standing {
                bosses.insert((key.hunting_zone_id, key.template_id));
                // They go where the fight is; a monster left alone goes home and heals.
                for one in world.players.lock().players.values_mut() {
                    [one.x, one.y, one.z] = xyz;
                }
                if tick % 10 == 0 {
                    for player in 1..=players {
                        world.registry.apply_damage(space, id, player, blow);
                    }
                }
            }
            for (sum, inbox) in points.iter_mut().zip(&mut inboxes) {
                *sum += inbox.points().iter().sum::<i64>();
                inbox.opcodes();
            }
            let running = world.registry.ongoing_missions(&catalog);
            if won.is_none() && running.first().is_some_and(|it| it.percent == 100) {
                won = Some(tick / 10);
            }
        }
        eprintln!("{place:?} with {players}: won after {won:?} s, bosses {bosses:?}, {points:?}");
        assert!(
            world
                .players
                .lock()
                .players
                .values()
                .all(|one| one.mission.is_none())
        );
        assert!(won.is_some(), "{place:?}");
        let sum: i64 = points.iter().sum();
        let whole = most * i64::from(players);
        // Where waves come, some monsters are struck beyond those that are needed.
        let more = if place.0 == 7011 || place.0 == 7012 {
            whole / 5
        } else {
            10
        };
        // The second medium mission raises its rate only some seconds after its boss has come.
        assert!(
            (whole - whole / 20..=whole + more).contains(&sum),
            "{sum} of {whole}"
        );
    }
}

/// The training as GF's catalog has it, with somebody who stands in the right corner at every
/// beat, somebody who never moves, and a passer-by without the level.
#[test]
#[ignore = "requires a local GF catalog"]
fn gf_a_flawless_training_gives_the_points_of_its_table() {
    let catalog = gf_catalog();
    let mut missions = catalog.combat.dungeon_events().missions().iter();
    let training = missions.find(|it| (it.zone_id, it.id) == (7001, 2));
    let mission = training.unwrap().clone();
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
