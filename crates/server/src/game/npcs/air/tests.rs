// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashSet, sync::Arc};

use tokio::sync::mpsc;

use super::*;
use crate::game::npcs::events::tests::{BOSS, DEVICE, ZONE, catalog_from, player};
use crate::online::Players;

/// The rules 100 and 200 of the client, and one way that goes east for two seconds and back.
const RULES: &str = r#"[
    {"Id": 100, "Points": 1250, "Distance": 100.0, "IntervalMs": 10000, "InMission": true, "Flight": "Moving"},
    {"Id": 200, "Points": 10000, "Distance": 500.0, "IntervalMs": 1000, "Needs": 630510, "InMission": true, "Flight": "Flying"}]"#;
const WAYS: &str = r#"[{"Id": 9001, "Repeats": true, "Moves": [
    {"Accel": [0.0, 0.0, 0.0], "Limit": [100.0, 0.0, 0.0], "Seconds": 2.0},
    {"Accel": [0.0, 0.0, 0.0], "Limit": [-100.0, 0.0, 0.0], "Seconds": 2.0}]}]"#;

/// Eggs (the device) hang in the air from the start, and a ghost (the boss) flies among them.
/// Each counts while the flag of the first part is set, half as much with two players.
const MISSION: &str = r#"{"fieldMissions": [{
    "zoneId": 9088, "id": 2, "kind": 1, "area": 70, "minLevel": 5, "maxLevel": 9, "members": 3,
    "teleportMembers": 2, "lastsS": 60, "staysS": 5, "clearReward": 70030201,
    "schedule": {"group": 1, "place": 0, "places": 1, "everyS": 600, "firstS": 1},
    "start": {"x": 60.0, "y": 0.0, "z": 0.0},
    "points": [{"id": 1, "interaction": 1.0}],
    "pace": [[1, 1.0], [2, 0.5]],
    "events": [
        {"zoneId": 9088, "trigger": "initialize", "tasks": [
            {"action": {"missionPoint": {"id": 1, "on": true}}},
            {"action": {"flag": {"name": "first", "value": 1}}},
            {"action": {"spawn": 71}}]},
        {"zoneId": 9088, "trigger": {"npcInteraction": {"rule": 100, "flag": "first"}},
            "repeat": true, "tasks": [{"action": {"missionProgress": 1000}}]},
        {"zoneId": 9088, "trigger": {"npcGone": {"npc": {"huntingZoneId": 88, "templateId": 5000},
            "flag": "first"}}, "repeat": true, "tasks": [{"action": {"missionProgress": 7000}}]},
        {"zoneId": 9088, "trigger": {"missionMembers": {"min": 2, "max": 2}}, "repeat": true,
            "tasks": [{"action": {"flag": {"name": "two", "value": 1}}}]},
        {"zoneId": 9088, "trigger": {"missionMembers": {"min": 3, "max": 3}}, "repeat": true,
            "tasks": [{"action": {"flag": {"name": "two", "value": 0}}},
                {"action": {"flag": {"name": "three", "value": 1}}}]},
        {"zoneId": 9088, "trigger": {"missionTimer": 40}, "tasks": [
            {"action": {"flag": {"name": "first", "value": 0}}},
            {"action": {"missionProgressTo": 30000}},
            {"action": {"missionHealth": {"npc": {"huntingZoneId": 444, "templateId": 2001}}}},
            {"action": {"spawn": 72}},
            {"action": {"bring": {"territory": 72, "by": 0, "place": 1, "x": 0.0, "y": 50.0,
                "z": 20.0, "delayMs": 1000, "lastsMs": 3000}}}]},
        {"zoneId": 9088, "trigger": {"missionTimer": 30}, "tasks": [
            {"action": {"loseHealth": {"npc": {"huntingZoneId": 444, "templateId": 2001}, "percent": 50.0}}}]},
        {"zoneId": 9088, "trigger": {"missionTimer": 20}, "tasks": [
            {"action": {"loseHealth": {"npc": {"huntingZoneId": 444, "templateId": 2001}, "percent": 50.0}}}]},
        {"zoneId": 9088, "trigger": "missionEnd", "tasks": [{"action": {"despawn": 71}}]}],
    "territories": [
        {"id": 70, "fence": [[-500, -500], [500, -500], [500, 500], [-500, 500]],
            "minZ": -100, "maxZ": 900, "eventOnly": true},
        {"id": 71, "fence": [[-300, -300], [300, -300], [300, 300], [-300, 300]],
            "minZ": 200, "maxZ": 800, "inAir": true, "spacing": 100, "eventOnly": true, "npcs": [
            {"npc": {"huntingZoneId": 88, "templateId": 6000}, "x": 0.0, "y": 0.0, "z": 0.0,
                "count": 5, "random": true, "interaction": 100},
            {"npc": {"huntingZoneId": 88, "templateId": 5000}, "x": 0.0, "y": 0.0, "z": 0.0,
                "random": true, "interaction": 200, "flight": 9001, "respawn": {"afterMs": 5000}}]},
        {"id": 72, "eventOnly": true, "npcs": [
            {"npc": {"huntingZoneId": 444, "templateId": 2001}, "x": 100.0, "y": 0.0, "z": 600.0,
                "flight": 9001},
            {"npc": {"huntingZoneId": 88, "templateId": 6000}, "x": 0.0, "y": 0.0, "z": 0.0,
                "count": 0, "interaction": 100}]}]}]}"#;

const WHALE: tera_datacenter::QuestNpc = tera_datacenter::QuestNpc {
    hunting_zone_id: 444,
    template_id: 2001,
};

struct Sky {
    registry: NpcRegistry,
    catalog: Arc<RuntimeCatalog>,
    players: Players,
    begun: Instant,
    /// Milliseconds since then.
    clock: u64,
}

struct Pilot {
    frames: mpsc::Receiver<Vec<u8>>,
    events: mpsc::Receiver<WorkEvent>,
}

impl Sky {
    fn new() -> Self {
        let files = [
            ("abnormalities.json", "[]"),
            ("npc_interactions.json", RULES),
            ("npc_flights.json", WAYS),
        ];
        Self::with(Arc::new(catalog_from(MISSION, &files)))
    }

    fn with(catalog: Arc<RuntimeCatalog>) -> Self {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        Self {
            registry,
            catalog,
            players: Players::default(),
            begun: Instant::now(),
            clock: 0,
        }
    }

    fn join(&mut self, id: i32, level: i32) -> Pilot {
        let (mailbox, frames) = mpsc::channel(256);
        let (work, events) = mpsc::channel(64);
        let mut one = player(&self.registry, mailbox, work);
        (one.id, one.level) = (id, level);
        self.players.lock().players.insert(id, one);
        Pilot { frames, events }
    }

    fn now(&self) -> Instant {
        self.begun + Duration::from_millis(self.clock)
    }

    /// Runs the world for so long.
    fn pass(&mut self, milliseconds: u64) {
        let usage = crate::fallbacks::Usage::default();
        for _ in 0..milliseconds / 100 {
            self.clock += 100;
            let now = self.now();
            self.registry.tick_at(&self.players, &usage, None, now);
        }
    }

    fn all(&self, key: tera_datacenter::QuestNpc) -> Vec<(u64, [f32; 3])> {
        let npcs = self.registry.npcs.values();
        let mut there: Vec<_> = npcs
            .filter(|npc| npc.alive && npc.mission.is_some() && npc.template.key == key)
            .map(|npc| (npc.game_id, npc.xyz))
            .collect();
        there.sort_by_key(|(id, _)| *id);
        there
    }

    /// The player takes the NPC from right beside it, in flight and with the right colour,
    /// unless `change` says otherwise.
    fn take(
        &mut self,
        id: i32,
        npc: u64,
        change: impl Fn(&mut Taker<'_>),
    ) -> Result<Taken, NotTaken> {
        let here = self.registry.npcs.get(&npc).map_or([0.0; 3], |npc| npc.xyz);
        let now = self.now();
        let mut who = Taker {
            player: id,
            here,
            flies: true,
            rested: true,
            carries: &|id| id == 630_510,
        };
        change(&mut who);
        let online = self.players.lock();
        self.registry.take(&online, &self.catalog, npc, &who, now)
    }

    fn progress(&self) -> i32 {
        self.registry.ongoing_missions(&self.catalog)[0].percent
    }

    fn flagged(&self, name: &str) -> bool {
        let layer = Layer::of_mission(WorldSpace::Shared(ZONE), 0);
        self.registry.events.is_flagged(layer, name)
    }
}

impl Pilot {
    fn rewards(&mut self) -> Vec<(u32, i64)> {
        let events = std::iter::from_fn(|| self.events.try_recv().ok());
        events
            .filter_map(|event| match event {
                WorkEvent::MissionClear { reward, points } => Some((reward, points)),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn eggs_hang_in_the_air_with_room_around_them_and_each_player_has_its_own() {
    let mut sky = Sky::new();
    let _one = sky.join(1, 5);
    sky.pass(3_000);
    let eggs = sky.all(DEVICE);
    assert_eq!(eggs.len(), 5);
    for (id, [x, y, z]) in &eggs {
        assert!(x.abs() <= 300.0 && y.abs() <= 300.0, "{x} {y}");
        assert!((200.0..=800.0).contains(z), "{z}");
        let apart = |[a, b, c]: [f32; 3]| (a - x).hypot(b - y).hypot(c - z);
        assert!(
            eggs.iter()
                .all(|(other, at)| other == id || apart(*at) >= 100.0)
        );
    }

    let taken = sky.take(1, eggs[0].0, |_| {}).unwrap();
    assert_eq!((taken.points, taken.rate), (1_250, 1.0));
    assert_eq!(taken.interval, Duration::from_secs(10));
    sky.pass(500);
    // It is still there for everybody else.
    assert_eq!(sky.all(DEVICE).len(), 5);

    // The one who took it does not see it until the time is over.
    let (space, mut seen) = (WorldSpace::Shared(ZONE), HashSet::new());
    let look = |sky: &mut Sky, taken: &[u64], seen: &mut HashSet<u64>| {
        let until = Instant::now() + Duration::from_secs(10);
        let taken = taken.iter().map(|&id| (id, until)).collect();
        let (known, who) = (Default::default(), crate::game::npcs::tests::anyone());
        sky.registry
            .spawn_near_but(space, &sky.catalog, [0.0; 3], seen, (&known, who), &taken)
    };
    let first = look(&mut sky, &[], &mut seen);
    let eggs_of = |sights: &[crate::game::npcs::VisibleWorldNpc]| {
        let mut eggs = sights.iter().filter(|one| one.npc == DEVICE);
        assert!(eggs.all(|one| one.packet.FlightInteractionType == 100));
        sights.iter().filter(|one| one.npc == DEVICE).count()
    };
    assert_eq!(eggs_of(&first.spawned), 5);
    let is_ghost =
        |one: &&crate::game::npcs::VisibleWorldNpc| one.packet.FlightInteractionType == 200;
    let ghost = first.spawned.iter().find(is_ghost).unwrap();
    assert_eq!(ghost.flight.len(), 1, "how it flies");
    let second = look(&mut sky, &[eggs[0].0], &mut seen);
    assert_eq!(second.despawned.len(), 1);
    assert_eq!(second.despawned[0].game_id, eggs[0].0);
    assert_eq!(eggs_of(&look(&mut sky, &[], &mut seen).spawned), 1);
}

#[test]
fn whoever_does_not_fit_takes_nothing_and_hears_why() {
    let mut sky = Sky::new();
    let _pilots = [sky.join(1, 5), sky.join(2, 4)];
    sky.pass(3_000);
    let (egg, ghost) = (sky.all(DEVICE)[0].0, sky.all(BOSS)[0].0);
    let refused = |result: Result<Taken, NotTaken>| result.unwrap_err();
    let on_foot = |who: &mut Taker<'_>| who.flies = false;
    assert_eq!(refused(sky.take(1, egg, on_foot)), NotTaken::NotMoving);
    assert_eq!(refused(sky.take(1, ghost, on_foot)), NotTaken::NotFlying);
    assert_eq!(refused(sky.take(1, 1, |_| {})), NotTaken::Nothing);
    let far = |who: &mut Taker<'_>| who.here[2] += 301.0;
    assert_eq!(refused(sky.take(1, egg, far)), NotTaken::TooFar);
    assert!(sky.take(1, ghost, far).is_ok_and(|taken| taken.points > 0));
    let again = |who: &mut Taker<'_>| who.rested = false;
    assert_eq!(refused(sky.take(1, egg, again)), NotTaken::TooSoon);
    // Without the level it takes no part.
    assert_eq!(refused(sky.take(2, egg, |_| {})), NotTaken::NoPart);
}

#[test]
fn a_ghost_wants_the_right_colour_goes_once_and_comes_back() {
    let mut sky = Sky::new();
    let _pilots = [sky.join(1, 5), sky.join(2, 5)];
    sky.pass(3_000);
    let ghost = sky.all(BOSS)[0].0;
    let wrong = |who: &mut Taker<'_>| who.carries = &|id| id == 630_410;
    assert_eq!(sky.take(1, ghost, wrong), Err(NotTaken::LacksEffect));
    assert_eq!(sky.take(1, ghost, |_| {}).unwrap().points, 10_000);
    // Two shoot at the same moment.
    assert_eq!(sky.take(2, ghost, |_| {}), Err(NotTaken::UsedUp));
    sky.pass(300);
    assert!(sky.all(BOSS).is_empty());
    // Of the 7 percent half counts for two players.
    assert_eq!(sky.progress(), 3);
    sky.pass(4_500);
    assert!(sky.all(BOSS).is_empty());
    sky.pass(500);
    let back = sky.all(BOSS);
    assert!(back.len() == 1 && back[0].0 != ghost);
}

#[test]
fn whatever_players_take_at_the_same_moment_counts() {
    let mut sky = Sky::new();
    let _pilots = [sky.join(1, 5), sky.join(2, 5)];
    sky.pass(3_000);
    for (egg, _) in sky.all(DEVICE) {
        for id in [1, 2] {
            sky.take(id, egg, |_| {}).unwrap();
        }
    }
    sky.pass(100);
    assert_eq!(sky.progress(), 5, "ten eggs of half a percent");
}

#[test]
fn a_ghost_flies_its_way_and_begins_it_again() {
    let mut sky = Sky::new();
    let mut pilot = sky.join(1, 5);
    sky.pass(3_000);
    let (ghost, _) = sky.all(BOSS)[0];
    let spot = |sky: &Sky| sky.registry.npcs[&ghost].spawn_xyz;
    let from = spot(&sky);
    let began = {
        let air = sky.registry.npcs[&ghost].air.as_ref().unwrap();
        air.flight.as_ref().unwrap().began
    };
    let mut players = sky.players.lock();
    players
        .players
        .get_mut(&1)
        .unwrap()
        .visible_npcs
        .insert(ghost);
    drop(players);
    while pilot.frames.try_recv().is_ok() {}
    for _ in 0..80 {
        sky.pass(100);
        let since = sky.now().saturating_duration_since(began).as_secs_f32() % 4.0;
        let east = if since < 2.0 { since } else { 4.0 - since } * 100.0;
        let [x, y, z] = sky.registry.npcs[&ghost].xyz;
        assert!((x - from[0] - east).abs() < 1.0, "{since}: {x}");
        assert!((y - from[1]).abs() + (z - from[2]).abs() < 0.1);
    }
    let frames = std::iter::from_fn(|| pilot.frames.try_recv().ok());
    let news = frames
        .filter(|frame| tera_protocol::field_u16(frame, 2).unwrap() == S_SET_FLY_MOVE_INFO::OPCODE);
    let news: Vec<_> = news
        .map(|frame| S_SET_FLY_MOVE_INFO::decode(&frame).unwrap())
        .collect();
    assert!(
        (1..=3).contains(&news.len()),
        "once a round: {}",
        news.len()
    );
    assert_eq!((news[0].Flight, news[0].Starts.len()), (9_001, 2));
    assert_eq!(news[0].Starts[1].SpeedX, -100.0);
}

#[test]
fn a_scene_lets_go_of_something_that_does_not_last() {
    let mut sky = Sky::new();
    let _pilot = sky.join(1, 5);
    sky.pass(20_000);
    assert!(sky.all(WHALE).is_empty() && sky.all(DEVICE).len() == 5);
    sky.pass(2_000);
    let (_, [_, y, z]) = sky.all(WHALE)[0];
    assert_eq!((y, z), (0.0, 600.0));
    // The place it is made after is not filled by itself. One second later it is there.
    assert_eq!(sky.all(DEVICE).len(), 5);
    sky.pass(1_000);
    let eggs = sky.all(DEVICE);
    assert_eq!(eggs.len(), 6);
    let [_, y, z] = eggs[5].1;
    assert!((y.abs() - 50.0).abs() < 0.1 && z == 620.0, "{y} {z}");
    sky.pass(3_500);
    assert_eq!(sky.all(DEVICE).len(), 5);
}

#[test]
fn every_number_of_players_on_the_way_counts() {
    let mut sky = Sky::new();
    let _pilots = [sky.join(1, 5), sky.join(2, 5), sky.join(3, 5)];
    sky.pass(3_000);
    // Three come at once; what the second would have begun, the third ends.
    assert!(!sky.flagged("two") && sky.flagged("three"));
    sky.players.lock().players.remove(&3);
    sky.pass(1_000);
    assert!(sky.flagged("two"));
}

#[test]
fn the_whole_progress_brings_a_reward_even_after_a_lost_connection() {
    let mut sky = Sky::new();
    let (mut one, mut two) = (sky.join(1, 5), sky.join(2, 5));
    let mut idle = sky.join(3, 5);
    sky.pass(3_000);
    let earn = |sky: &mut Sky, id, points| {
        let mut online = sky.players.lock();
        sky.registry.earn_in_passing(&mut online, id, points);
    };
    earn(&mut sky, 1, 150_000);
    earn(&mut sky, 2, 70_000);
    sky.pass(30_000);
    assert_eq!(sky.progress(), 65, "half of the health after the first 30");
    sky.players.lock().players.remove(&2);
    sky.pass(10_000);
    assert_eq!(sky.progress(), 100);
    assert!(one.rewards().is_empty(), "only at the end");
    let egg = sky.all(DEVICE)[0].0;
    sky.pass(20_000);
    assert_eq!(one.rewards(), [(70_030_201, 150_000)]);
    assert!(idle.rewards().is_empty());
    // The scene is over: nothing gives points any more, and the eggs are gone.
    assert!(sky.all(DEVICE).is_empty());
    assert_eq!(sky.take(1, egg, |_| {}), Err(NotTaken::Nothing));

    assert!(two.rewards().is_empty());
    sky.pass(20_000);
    let mut two = sky.join(2, 5);
    sky.pass(1_000);
    assert_eq!(two.rewards(), [(70_030_201, 70_000)]);
    sky.pass(5_000);
    assert!(two.rewards().is_empty() && one.rewards().is_empty());
}

/// Somebody who plays the mission as people do: it flies to the nearest egg of the colour it
/// collects, and with five of them to the next ghost that wants them.
struct Player {
    id: i32,
    at: [f32; 3],
    /// How many eggs of each colour it has, and until when.
    eggs: [(u32, Instant); 2],
    /// The colour it is ready to shoot, and until when.
    ready: Option<(usize, Instant)>,
    rests: std::collections::HashMap<u64, Instant>,
    row: (u32, u32, Instant),
    points: i64,
    shots: u32,
    taken: u32,
}

/// The green and the red effect of five eggs.
const COLOURS: [u32; 2] = [630_410, 630_510];

impl Player {
    fn play(&mut self, sky: &mut Sky, step: f32) {
        let now = sky.now();
        self.ready = self.ready.filter(|(_, until)| *until > now);
        for eggs in &mut self.eggs {
            if eggs.1 <= now {
                eggs.0 = 0;
            }
        }
        let carried = self.ready.map(|(colour, _)| COLOURS[colour]);
        let mut wanted: Option<(f32, u64, f32)> = None;
        for npc in sky.registry.npcs.values().filter(|npc| npc.alive) {
            let rule = npc.interaction_rule();
            let Some(own) = sky.catalog.npc_interaction(rule) else {
                continue;
            };
            let rested = self
                .rests
                .get(&npc.game_id)
                .is_none_or(|until| *until <= now);
            if !rested || carried.is_some() && own.needs != carried {
                continue;
            }
            if carried.is_none() {
                let colour = usize::from(matches!(rule, 101 | 103));
                if own.needs.is_some() || self.eggs[1 - colour].0 > self.eggs[colour].0 {
                    continue;
                }
            }
            let away = (0..3).map(|axis| (npc.xyz[axis] - self.at[axis]).powi(2));
            let away = away.sum::<f32>().sqrt();
            if wanted.is_none_or(|(best, ..)| away < best) {
                wanted = Some((away, npc.game_id, own.distance));
            }
        }
        let Some((away, id, reach)) = wanted else {
            return;
        };
        let to = sky.registry.npcs[&id].xyz;
        let share = (step / away.max(1.0)).min(1.0);
        for axis in 0..3 {
            self.at[axis] += (to[axis] - self.at[axis]) * share;
        }
        let mut online = sky.players.lock();
        let one = online.players.get_mut(&self.id).unwrap();
        [one.x, one.y, one.z] = self.at;
        if away - step > reach {
            return;
        }
        let who = Taker {
            player: self.id,
            here: self.at,
            flies: true,
            rested: true,
            carries: &|id| carried == Some(id),
        };
        let taken = sky.registry.take(&online, &sky.catalog, id, &who, now);
        let Ok(taken) = taken else {
            return;
        };
        self.rests.insert(id, now + taken.interval);
        self.taken += 1;
        let combo = tera_assets::interaction_combo(taken.object.combo).unwrap();
        let (kind, count, until) = self.row;
        let goes_on = kind == taken.object.combo && now < until;
        let count = if goes_on { count + 1 } else { 1 };
        let chain = Duration::from_millis(u64::from(combo.chain_ms));
        self.row = (taken.object.combo, count, now + chain);
        let points = ((taken.points + combo.extra(count)) as f64 * taken.rate) as i64;
        self.points += points;
        sky.registry.earn_in_passing(&mut online, self.id, points);
        let lasts = now + Duration::from_secs(60);
        match taken.object.abnormality {
            630_515 => {
                self.ready = None;
                self.shots += 1;
            }
            given => {
                let colour = usize::from(given == 630_500);
                self.eggs[colour] = (self.eggs[colour].0 + 1, lasts);
                if self.eggs[colour].0 >= 5 {
                    self.eggs[colour].0 = 0;
                    self.ready = Some((colour, lasts));
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_the_rhapsody_of_wind_and_fire_can_be_won_alone() {
    play_in_the_air((7003, 2), 1);
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_the_rhapsody_of_wind_and_fire_can_be_won_by_five() {
    play_in_the_air((7003, 2), 5);
}

#[test]
#[ignore = "requires a local GF catalog"]
fn gf_the_rhapsody_of_wind_and_fire_can_be_won_by_thirty() {
    play_in_the_air((7003, 2), 30);
}

/// A mission in the air as GF's catalog has it.
fn play_in_the_air(place: (i32, i32), count: i32) {
    let catalog = crate::game::npcs::missions::tests::gf_catalog();
    let missions = catalog.combat.dungeon_events().missions();
    let mission = missions.iter().find(|it| (it.zone_id, it.id) == place);
    let mission = mission.unwrap().clone();
    let area = catalog
        .combat
        .dungeon_events()
        .territory(mission.area)
        .unwrap();
    let mut sky = Sky::with(catalog.clone());
    let mut inboxes = Vec::new();
    let mut pilots = Vec::new();
    for id in 1..=count {
        inboxes.push(sky.join(id, 68));
        let start = &mission.start;
        let at = [start.x, start.y, start.z];
        assert!(area.contains(at));
        let mut online = sky.players.lock();
        let mut one = online.players.remove(&id).unwrap();
        (one.zone, [one.x, one.y, one.z]) = (place.0, at);
        online.players.insert(id, one);
        let now = sky.now();
        pilots.push(Player {
            id,
            at: [at[0], at[1], at[2] + 500.0],
            eggs: [(0, now); 2],
            ready: None,
            rests: Default::default(),
            row: (0, 0, now),
            points: 0,
            shots: 0,
            taken: 0,
        });
    }
    let mut online = sky.players.lock();
    let begins = sky.registry.gm_mission(&mut online, &catalog, place, true);
    assert!(begins);
    drop(online);
    // The rest of the map takes time and has no part in this.
    sky.registry.npcs.clear();
    let (mut whole, mut most) = (None, 0);
    let mut slowest = Duration::ZERO;
    // Other missions of the map have their turns meanwhile.
    let index = missions.iter().position(|it| (it.zone_id, it.id) == place);
    let its_npcs = |sky: &Sky| {
        let npcs = sky.registry.npcs.values();
        npcs.filter(|npc| npc.mission == index).count()
    };
    for tick in 0..u64::from(mission.lasts_s + mission.stays_s) * 10 + 50 {
        let begun = std::time::Instant::now();
        sky.pass(100);
        slowest = slowest.max(begun.elapsed());
        for pilot in &mut pilots {
            pilot.play(&mut sky, 75.0);
        }
        for inbox in &mut inboxes {
            while inbox.frames.try_recv().is_ok() {}
            while inbox.events.try_recv().is_ok() {}
        }
        most = most.max(its_npcs(&sky));
        let running = sky.registry.ongoing_missions(&catalog);
        if whole.is_none() && running.first().is_some_and(|it| it.percent == 100) {
            whole = Some(tick / 10);
        }
    }
    let points: Vec<_> = pilots
        .iter()
        .map(|it| (it.points, it.taken, it.shots))
        .collect();
    eprintln!(
        "{place:?} with {count}: whole after {whole:?} s, at most {most} NPCs, slowest tick {slowest:?}, {:?}",
        &points[..points.len().min(6)]
    );
    assert!(whole.is_some());
    assert_eq!(its_npcs(&sky), 0, "all of it is gone");
}
