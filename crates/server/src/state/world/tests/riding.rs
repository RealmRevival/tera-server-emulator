// SPDX-License-Identifier: AGPL-3.0-only
//! Limits of a flight, with a clock that stands still unless a test moves it.

use super::super::movement;
use super::*;
use std::io;
use tokio::time::advance;

const HORSE: u32 = 111_110;
/// Two books teach the same winged mount.
const WINGS: u32 = 117_003;
const SAME_WINGS: u32 = 117_004;
const SLOW: u32 = 70_001;
/// Flight speed up by half, and no harm by falls.
const SWIFT: u32 = 70_002;
const LEVEL: i32 = 1;
const BOOST: i32 = 4;
const DESCENT: i32 = 7;
const LANDING: i32 = 8;

async fn rider(dir: &tempfile::TempDir, players: online::Players) -> (Database, Visit) {
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let wings = r#""VehicleId":206,"Mount":{"Speed":270,"Wings":{"Energy":1000.0,
        "Recovery":100.0,"Cost":26.0,"BoostCost":100.0,"DescentCost":13.0,"LevelSpeed":270.0,"Speed":500.0,"Slope":0.5,"Sinks":125.0}}"#;
    std::fs::write(
        dir.path().join("item_use.json"),
        format!(
            r#"[{{"TemplateId":70,"Category":"skillbook","LinkSkillId":{HORSE},"VehicleId":1,
                "Mount":{{"Speed":250}}}},
            {{"TemplateId":71002,"Category":"skillbook","LinkSkillId":{WINGS},{wings}}},
            {{"TemplateId":71003,"Category":"skillbook","LinkSkillId":{SAME_WINGS},{wings}}}]"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("abnormalities.json"),
        format!(
            r#"[{{"Id":{SLOW},"DurationMs":60000,"IsBuff":false,"Kind":1,
                "StatEffects":[{{"Type":5,"Method":3,"Value":0.5}}]}},
              {{"Id":{SWIFT},"DurationMs":60000,"IsBuff":true,"Kind":2,
                "StatEffects":[{{"Type":44,"Method":2,"Value":0.5}}],
                "TooltipValues":[{{"EffectType":278,"Value":0.0}}]}}]"#
        ),
    )
    .unwrap();
    // Two cards for the boost, one for the speed of mounts.
    std::fs::write(
        dir.path().join("passivities.json"),
        r#"[{"Id":7,"Type":68,"Method":3,"Value":0.956,"Condition":0},
            {"Id":8,"Type":68,"Method":3,"Value":0.544,"Condition":0},
            {"Id":9,"Type":249,"Method":2,"Value":3,"Condition":0}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    let mut visit = select_first(&db, players).await.unwrap().unwrap();
    visit.catalog = catalog;
    visit.set_movement_checks(true);
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    (db, visit)
}

fn seconds(count: f32) -> std::time::Duration {
    std::time::Duration::from_secs_f32(count)
}

/// Reports a flight `east` and `up` of where the player is.
fn fly(visit: &mut Visit, kind: i32, east: f32, up: f32) -> io::Result<Vec<Vec<u8>>> {
    let [x, y, z] = visit.location().1;
    let report = C_PLAYER_FLYING_LOCATION {
        Type: kind,
        X: x + east,
        Y: y,
        Z: z + up,
        ..Default::default()
    };
    visit.handle(opcode::C_PLAYER_FLYING_LOCATION, &report.encode().unwrap())
}

fn codes(frames: &[Vec<u8>]) -> Vec<u16> {
    let code = |frame: &Vec<u8>| u16::from_le_bytes([frame[2], frame[3]]);
    frames.iter().map(code).collect()
}

/// What a client does by itself: it moves at a speed, reports ten times a second, and its
/// reports arrive when the connection lets them.
struct Pilot {
    visit: Visit,
    place: [f32; 3],
    /// What is still under way.
    late: Vec<(u16, Vec<u8>)>,
}

/// Which way a pilot goes: east and up, for a way of 1.
const EAST: [f32; 2] = [1.0, 0.0];
const UP: [f32; 2] = [0.0, 1.0];
const GLIDE: [f32; 2] = [0.866, -0.5];
/// The kind for somebody on the ground.
const WALK: i32 = 0;

impl Pilot {
    /// In the saddle on the ground of the tests' continent.
    async fn new(dir: &tempfile::TempDir) -> (Database, Self) {
        let (db, mut visit) = rider(dir, Default::default()).await;
        visit.state.zone = crate::game::terrain::walled_continent();
        visit.state.xyz = [0.0; 3];
        visit.set_mount(206, WINGS).unwrap();
        let place = [0.0; 3];
        let late = Vec::new();
        (db, Self { visit, place, late })
    }

    fn report(&self, kind: i32) -> (u16, Vec<u8>) {
        let [x, y, z] = self.place;
        if kind == WALK {
            return (opcode::C_PLAYER_LOCATION, step(self.place, 0));
        }
        let report = C_PLAYER_FLYING_LOCATION {
            Type: kind,
            X: x,
            Y: y,
            Z: z,
            ..Default::default()
        };
        (opcode::C_PLAYER_FLYING_LOCATION, report.encode().unwrap())
    }

    /// Goes on for a tenth of a second; the report waits.
    async fn move_on(&mut self, kind: i32, speed: f32, [east, up]: [f32; 2]) {
        advance(seconds(0.1)).await;
        // The floor of the continent ends at 2,000: whoever flies comes back.
        self.place[0] += speed * 0.1 * east;
        self.place[2] = (self.place[2] + speed * 0.1 * up).max(0.0);
        let report = self.report(kind);
        self.late.push(report);
    }

    fn arrive(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        for (code, packet) in std::mem::take(&mut self.late) {
            frames.extend(self.visit.handle(code, &packet)?);
        }
        Ok(frames)
    }

    /// Goes on for so many seconds. The timer of the server runs as it does in a session.
    async fn go(
        &mut self,
        count: f32,
        kind: i32,
        speed: f32,
        way: [f32; 2],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        for _ in 0..(count * 10.0).round() as u32 {
            self.move_on(kind, speed, way).await;
            frames.extend(self.arrive()?);
            frames.extend(self.timer()?);
        }
        Ok(frames)
    }

    /// The same with a connection that stands still until the end.
    async fn lag(
        &mut self,
        count: f32,
        kind: i32,
        speed: f32,
        way: [f32; 2],
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        for _ in 0..(count * 10.0).round() as u32 {
            self.move_on(kind, speed, way).await;
            frames.extend(self.timer()?);
        }
        frames.extend(self.arrive()?);
        Ok(frames)
    }

    fn timer(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        if self.visit.energy_deadline().is_none_or(|due| due > now) {
            return Ok(Vec::new());
        }
        let frames = self.visit.beat_wings()?;
        if codes(&frames).contains(&opcode::S_INSTANT_MOVE) {
            self.place = self.visit.location().1;
        }
        Ok(frames)
    }

    /// Where it flies does not matter to most tests, but the floor ends somewhere.
    fn back_to_the_middle(&mut self) {
        self.place[0] = 0.0;
        self.visit.state.xyz = self.place;
        self.visit.way.arrived(None);
    }

    fn spent(&mut self) -> f32 {
        let left = self.visit.beat_wings().unwrap();
        1_000.0 - f32::from_le_bytes(left[0][4..8].try_into().unwrap())
    }

    fn hp(&self) -> i64 {
        self.visit.vitals().hp
    }

    /// Spends all energy at `height` above the floor.
    async fn run_dry(&mut self, height: f32) {
        self.go(height / 250.0, LEVEL, 250.0, UP).await.unwrap();
        while !self.visit.flying_is_over() {
            self.go(0.1, LEVEL, 0.0, EAST).await.unwrap();
        }
    }
}

/// A report of somebody on foot.
fn step([x, y, z]: [f32; 3], move_type: i32) -> Vec<u8> {
    let step = C_PLAYER_LOCATION {
        X: x,
        Y: y,
        Z: z,
        DestX: x,
        DestY: y,
        DestZ: z,
        MoveType: move_type,
        ..Default::default()
    };
    step.encode().unwrap()
}

fn cheats(result: io::Result<Vec<Vec<u8>>>) -> bool {
    result.is_err_and(|error| error.kind() == io::ErrorKind::ConnectionAborted)
}

#[tokio::test(start_paused = true)]
async fn a_hover_before_each_step_hides_no_run() {
    for (speed, caught) in [(270.0, false), (1_400.0, true)] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        let mut found = false;
        for _ in 0..800 {
            // Up and down again at the same place, and a step.
            for (kind, east) in [(LEVEL, 0.0), (LANDING, 0.0), (WALK, speed)] {
                found |= cheats(pilot.go(0.1, kind, east, EAST).await);
            }
            if found {
                break;
            }
            if pilot.place[0] > 1_500.0 {
                pilot.back_to_the_middle();
            }
        }
        assert_eq!(found, caught, "at {speed}");
    }
}

#[tokio::test(start_paused = true)]
async fn hops_cost_what_a_boost_costs() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    // At 500 a second in short hops: what is beyond level flight is paid for.
    let mut dry = false;
    for _ in 0..600 {
        let up = pilot.go(0.1, LEVEL, 500.0, EAST).await.unwrap();
        pilot.go(0.1, LANDING, 500.0, EAST).await.unwrap();
        dry |= codes(&up).contains(&opcode::S_CANT_FLY_ANYMORE);
        if pilot.place[0] > 1_500.0 {
            pilot.back_to_the_middle();
        }
    }
    assert!(dry, "{} spent", pilot.visit.energy_spent());
}

#[tokio::test(start_paused = true)]
async fn whom_a_teleport_takes_out_of_the_air_runs_on() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    let zone = pilot.visit.location().0;
    for round in 0..5 {
        pilot.visit.set_mount(206, WINGS).unwrap();
        pilot.go(4.0, LEVEL, 250.0, UP).await.unwrap();
        pilot.go(3.0, BOOST, 500.0, EAST).await.unwrap();
        // What was under way still arrives.
        pilot.move_on(BOOST, 500.0, EAST).await;
        pilot
            .visit
            .teleport_to(zone, [-1_800.0, 0.0, 0.0], 0)
            .unwrap();
        assert!(pilot.arrive().unwrap().is_empty());
        pilot.visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
        pilot.place = [-1_800.0, 0.0, 0.0];
        let speed = pilot.visit.run_speed();
        for _ in 0..3 {
            pilot.go(18.0, WALK, speed, EAST).await.unwrap();
            pilot.go(18.0, WALK, -speed, EAST).await.unwrap();
        }
        assert!(!pilot.visit.airborne() && pilot.hp() > 0, "round {round}");
        pilot.go(5.0, WALK, speed, EAST).await.unwrap();
        pilot.back_to_the_middle();
    }
}

#[tokio::test(start_paused = true)]
async fn lag_neither_disconnects_nor_throws_off_an_honest_flier() {
    for lag in [1.0, 2.0, 3.0, 4.0, 5.0] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        for _ in 0..6 {
            let full = pilot.hp();
            // On the ground, into the air, a boost that begins and ends in between.
            pilot.lag(lag, WALK, 270.0, EAST).await.unwrap();
            pilot.lag(lag, LEVEL, 270.0, UP).await.unwrap();
            pilot.move_on(LEVEL, 270.0, EAST).await;
            pilot.lag(lag, BOOST, 500.0, EAST).await.unwrap();
            pilot.move_on(BOOST, 500.0, EAST).await;
            pilot.move_on(LEVEL, 270.0, EAST).await;
            pilot.lag(lag, LEVEL, 270.0, EAST).await.unwrap();
            pilot.back_to_the_middle();
            // Down to the ground, and on.
            pilot.lag(lag, DESCENT, 500.0, [0.0, -1.0]).await.unwrap();
            pilot.go(3.0, DESCENT, 500.0, [0.0, -1.0]).await.unwrap();
            pilot.go(0.1, LANDING, 0.0, EAST).await.unwrap();
            assert!(!pilot.visit.airborne(), "{lag} s");
            pilot.go(12.0, WALK, 0.0, EAST).await.unwrap();
            assert!(pilot.visit.mount_id != 0 && pilot.hp() == full, "{lag} s");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_honest_glide_without_energy_ends_on_the_ground_whatever_the_lag() {
    for lag in [0.1, 1.0, 3.0, 5.0] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        let full = pilot.hp();
        pilot.run_dry(2_000.0).await;
        // The client heard of it late, and sinks as slowly as it can.
        while pilot.place[2] > 0.0 {
            pilot.lag(lag, DESCENT, 250.0, GLIDE).await.unwrap();
        }
        assert!(pilot.visit.soaring(), "{lag} s");
        pilot.go(0.1, LANDING, 0.0, EAST).await.unwrap();
        pilot.go(2.0, WALK, 0.0, EAST).await.unwrap();
        assert!(!pilot.visit.airborne() && pilot.visit.mount_id != 0);
        assert_eq!(pilot.hp(), full);
    }
}

#[tokio::test(start_paused = true)]
async fn without_energy_everybody_comes_down_and_pays() {
    for trick in [
        "hangs",
        "is silent",
        "lands",
        "walks",
        "mounts",
        "falls for ever",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        pilot.run_dry(1_000.0).await;
        let full = pilot.hp();
        for _ in 0..60 {
            if !pilot.visit.airborne() {
                break;
            }
            match trick {
                "hangs" => pilot.go(1.0, DESCENT, 0.0, EAST).await.unwrap(),
                "is silent" => {
                    advance(seconds(1.0)).await;
                    pilot.timer().unwrap()
                }
                "lands" => pilot.go(1.0, LANDING, 0.0, EAST).await.unwrap(),
                "walks" => pilot.go(1.0, WALK, 0.0, EAST).await.unwrap(),
                "mounts" => {
                    pilot.go(1.0, LEVEL, 0.0, EAST).await.unwrap();
                    if pilot.visit.falls() {
                        assert!(pilot.visit.set_mount(206, WINGS).unwrap().is_empty());
                    }
                    Vec::new()
                }
                _ => {
                    pilot.go(1.0, LEVEL, 0.0, EAST).await.unwrap();
                    let fall = step(pilot.place, 2);
                    pilot
                        .visit
                        .handle(opcode::C_PLAYER_LOCATION, &fall)
                        .unwrap()
                }
            };
        }
        assert!(!pilot.visit.airborne(), "{trick}");
        assert_eq!(pilot.visit.mount_id, 0, "{trick}");
        assert!(pilot.visit.location().1[2].abs() < 0.1, "{trick}");
        // 600 beyond the free 400: 20 times 3%.
        let max = pilot.visit.vitals().max_hp;
        assert_eq!(
            full - pilot.hp(),
            movement::fall_cost(1_000.0, max),
            "{trick}"
        );
        assert!(movement::fall_cost(1_000.0, max) > 0);
    }
}

#[tokio::test(start_paused = true)]
async fn cards_make_the_boost_cheaper_and_mounts_faster() {
    let mut costs = Vec::new();
    for (kind, speed) in [(BOOST, 500.0), (LEVEL, 250.0)] {
        for cards in [vec![], vec![7, 8, 9]] {
            let dir = tempfile::tempdir().unwrap();
            let (_db, mut pilot) = Pilot::new(&dir).await;
            pilot.visit.stat_inputs.card_passives = cards;
            pilot.go(2.0, LEVEL, 250.0, UP).await.unwrap();
            for _ in 0..4 {
                pilot.go(1.0, kind, speed, EAST).await.unwrap();
                pilot.back_to_the_middle();
            }
            costs.push(pilot.spent());
        }
    }
    let [boost, cheaper, level, same] = costs[..] else {
        unreachable!()
    };
    // Four seconds at 100: the shares of 4.4% and 45.6% add up to half of it.
    assert!((boost - cheaper - 200.0).abs() < 15.0, "{costs:?}");
    assert_eq!(level, same, "level flight costs what it did");

    let dir = tempfile::tempdir().unwrap();
    let (_db, mut visit) = rider(&dir, Default::default()).await;
    visit.set_mount(1, HORSE).unwrap();
    assert_eq!(visit.mount_speed(), Some(250));
    visit.stat_inputs.card_passives = vec![7, 9];
    assert_eq!(visit.mount_speed(), Some(253));
}

#[tokio::test(start_paused = true)]
async fn a_boost_costs_the_same_whatever_the_client_calls_it() {
    let mut costs = Vec::new();
    for (kind, way) in [
        (BOOST, EAST),
        (LEVEL, EAST),
        // As good as level, but a little lower with every report.
        (DESCENT, [1.0, -0.000_2]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        pilot.go(2.0, LEVEL, 250.0, UP).await.unwrap();
        // Ten seconds of level flight could still be had for nothing; use them up first.
        for _ in 0..8 {
            pilot.go(1.0, kind, 500.0, way).await.unwrap();
            pilot.back_to_the_middle();
        }
        pilot.go(4.0, WALK, 0.0, EAST).await.unwrap();
        costs.push(pilot.visit.energy_spent());
    }
    let boost = costs[0];
    assert!(boost >= 8.0 * 126.0 - 60.0, "{costs:?}");
    // Level flight costs 26, the way beyond it as much as the boost less what was unused.
    for other in &costs[1..] {
        assert!(*other >= 8.0 * 26.0, "{costs:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn whoever_goes_on_boosting_without_saying_so_runs_dry() {
    for (kind, way) in [(LEVEL, EAST), (DESCENT, [1.0, -0.000_2])] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        pilot.go(2.0, LEVEL, 250.0, UP).await.unwrap();
        let mut lasted = 0;
        while !pilot.visit.flying_is_over() {
            pilot.go(1.0, kind, 500.0, way).await.unwrap();
            pilot.back_to_the_middle();
            lasted += 1;
        }
        // Level flight alone would last 38 s, an honest boost 8.
        assert!(lasted <= 24, "{lasted} s");
    }
    // Who only dives pays less than for level flight.
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    pilot.go(8.0, LEVEL, 250.0, UP).await.unwrap();
    let before = pilot.spent();
    pilot.go(3.5, DESCENT, 500.0, GLIDE).await.unwrap();
    let dive = pilot.spent() - before;
    assert!((40.0..60.0).contains(&dive), "{dive}");
}

#[tokio::test(start_paused = true)]
async fn what_makes_a_mount_fly_faster_is_no_cheating_and_costs_no_more() {
    let mut costs = Vec::new();
    for swift in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        if swift {
            pilot.visit.apply_abnormality(SWIFT, 60_000).unwrap();
        }
        pilot.go(2.0, LEVEL, 250.0, UP).await.unwrap();
        // The speed that reports are measured by.
        assert_eq!(pilot.visit.pace(true), if swift { 750.0 } else { 500.0 });
        let before = pilot.spent();
        // Faster than the mount is by itself without a boost, and for longer than the ten seconds
        // of way that a flier has in reserve.
        for _ in 0..10 {
            for way in [EAST, [-1.0, 0.0]] {
                pilot.go(1.0, LEVEL, 480.0, way).await.unwrap();
            }
        }
        costs.push(pilot.spent() - before);
    }
    // Without the effect it can only have been a boost, and that costs.
    assert!((515.0..525.0).contains(&costs[1]), "{costs:?}");
    assert!(costs[0] > costs[1] + 30.0, "{costs:?}");
}

#[tokio::test(start_paused = true)]
async fn who_is_protected_falls_for_nothing() {
    for protected in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        if protected {
            pilot.visit.apply_abnormality(SWIFT, 60_000).unwrap();
        }
        pilot.go(4.0, LEVEL, 250.0, UP).await.unwrap();
        let full = pilot.hp();
        pilot.visit.set_mount(0, WINGS).unwrap();
        let max = pilot.visit.vitals().max_hp;
        assert_eq!(pilot.visit.hp_after_fall(full, max) == full, protected);
        advance(seconds(2.0)).await;
        pilot
            .visit
            .handle(opcode::C_PLAYER_LOCATION, &step([0.0; 3], 0))
            .unwrap();
        assert!(!pilot.visit.falls());
        assert_eq!(pilot.hp() == full, protected);
    }
}

#[tokio::test(start_paused = true)]
async fn a_fall_is_paid_once_however_it_ends() {
    const HEIGHT: f32 = 1_000.0;
    for end in ["fallen", "stopped", "left", "staggered", "cast"] {
        let dir = tempfile::tempdir().unwrap();
        let (_db, mut pilot) = Pilot::new(&dir).await;
        pilot.go(4.0, LEVEL, 250.0, UP).await.unwrap();
        let (full, max) = (pilot.hp(), pilot.visit.vitals().max_hp);
        let cost = movement::fall_cost(HEIGHT, max);
        pilot.visit.set_mount(0, WINGS).unwrap();
        assert!(pilot.visit.falls());
        let say = |visit: &mut Visit, z: f32, kind| {
            visit
                .handle(opcode::C_PLAYER_LOCATION, &step([0.0, 0.0, z], kind))
                .unwrap();
        };
        // "It stands" in the middle of the air counts for nothing.
        say(&mut pilot.visit, 900.0, 7);
        assert!(pilot.visit.falls() && pilot.hp() == full);
        if end == "fallen" {
            for z in [600.0, 300.0, 50.0] {
                advance(seconds(0.5)).await;
                say(&mut pilot.visit, z, 2);
            }
        }
        if end == "staggered" {
            push_along(&mut pilot.visit, 60);
            advance(seconds(1.0)).await;
            let place = [0.0, 0.0, 0.0];
            pilot.visit.set_action_position(place, 0);
            pilot.visit.last_reaction(true);
        }
        match end {
            "left" => {
                // Just above the ground, where nothing would be left of the fall.
                advance(seconds(1.0)).await;
                say(&mut pilot.visit, 20.0, 2);
                assert_eq!(pilot.visit.hp_after_fall(full, max), (full - cost).max(1));
                continue;
            }
            "cast" => {
                advance(seconds(1.0)).await;
                say(&mut pilot.visit, 1.0, 2);
                pilot.visit.settle_fall().unwrap();
            }
            _ => say(&mut pilot.visit, 0.0, 7),
        }
        assert!(!pilot.visit.airborne(), "{end}");
        assert_eq!(full - pilot.hp(), cost, "{end}");
        // Once.
        say(&mut pilot.visit, 0.0, 7);
        advance(seconds(60.0)).await;
        assert!(pilot.timer().unwrap().is_empty());
        assert_eq!(full - pilot.hp(), cost, "{end}");
    }
}

#[tokio::test(start_paused = true)]
async fn slows_and_roots_hold_a_mount_in_the_air() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    pilot.go(2.0, LEVEL, 250.0, UP).await.unwrap();
    pilot.visit.apply_abnormality(SLOW, 60_000).unwrap();
    // The client slows down with it, though a little late.
    pilot.lag(3.0, LEVEL, 270.0, EAST).await.unwrap();
    pilot.back_to_the_middle();
    pilot.go(10.0, LEVEL, 135.0, EAST).await.unwrap();
    pilot.back_to_the_middle();
    let mut lasted = 0;
    while !cheats(pilot.go(1.0, LEVEL, 500.0, EAST).await) {
        pilot.back_to_the_middle();
        lasted += 1;
        assert!(lasted < 20);
    }
}

#[tokio::test(start_paused = true)]
async fn a_flier_lands_on_a_slope_and_is_found_there() {
    use crate::game::terrain::ground_below;
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    let zone = pilot.visit.location().0;
    let middle = [1_400.0, 1_300.0, 200.0];
    assert!((ground_below(zone, middle).unwrap() - 200.0).abs() < 1.0);
    let start = |pilot: &mut Pilot, up: f32| {
        pilot.place = [middle[0], middle[1], middle[2] + up];
        pilot.visit.state.xyz = pilot.place;
        pilot.visit.way.arrived(None);
    };
    pilot.go(0.1, LEVEL, 0.0, EAST).await.unwrap();
    start(&mut pilot, 900.0);
    // Whoever leaves the game above it is found on it, and not where it took off.
    let found = pilot.visit.ground_place();
    assert!((found[2] - 200.0).abs() < 1.0, "{found:?}");
    // Nobody lands far above it, but a little above or below what the data has is near enough.
    pilot.go(0.1, LANDING, 0.0, EAST).await.unwrap();
    assert!(pilot.visit.soaring());
    for off in [40.0, -30.0] {
        start(&mut pilot, off);
        pilot.go(0.1, LEVEL, 0.0, EAST).await.unwrap();
        assert!(pilot.visit.soaring());
        pilot.go(0.1, LANDING, 0.0, EAST).await.unwrap();
        assert!(!pilot.visit.airborne(), "{off}");
        assert_eq!(pilot.visit.mount_id, 206);
    }
    // On a roof without a way down nobody is left.
    start(&mut pilot, 0.0);
    pilot.go(0.1, LEVEL, 0.0, EAST).await.unwrap();
    pilot.visit.state.xyz = [-1_250.0, -1_250.0, 700.0];
    let found = pilot.visit.ground_place();
    assert_eq!(
        found[..2],
        middle[..2],
        "{found:?} {}",
        pilot.visit.soaring()
    );
}

#[tokio::test(start_paused = true)]
async fn a_landing_in_the_air_leaves_nobody_there() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    pilot.go(4.0, LEVEL, 250.0, UP).await.unwrap();
    for kind in [LANDING, WALK] {
        pilot.go(0.5, kind, 0.0, EAST).await.unwrap();
        assert!(pilot.visit.soaring());
        assert!(pilot.visit.ground_place()[2].abs() < 0.1);
    }
    // Nobody gets on in the fall, so what counts is where it took off.
    let off = pilot.visit.flying_from();
    pilot.visit.set_mount(0, WINGS).unwrap();
    pilot.visit.set_mount(206, WINGS).unwrap();
    assert_eq!((pilot.visit.mount_id, pilot.visit.flying_from()), (0, off));
    // No energy comes back on the way.
    let spent = pilot.visit.energy_spent();
    advance(seconds(3.0)).await;
    let down = step([0.0; 3], 7);
    pilot
        .visit
        .handle(opcode::C_PLAYER_LOCATION, &down)
        .unwrap();
    pilot.visit.set_mount(206, WINGS).unwrap();
    assert_eq!(pilot.visit.energy_spent(), spent);
}

#[tokio::test(start_paused = true)]
async fn who_claims_to_swim_in_the_air_gets_no_energy_back() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    pilot.run_dry(1_000.0).await;
    let swim = step(pilot.place, 8);
    for _ in 0..30 {
        advance(seconds(1.0)).await;
        let report = pilot.visit.handle(opcode::C_PLAYER_LOCATION, &swim);
        assert!(report.unwrap().is_empty() && pilot.timer().unwrap().is_empty());
    }
    assert_eq!(pilot.visit.energy_spent(), 1_000.0);
    let up = pilot.go(0.1, LEVEL, 0.0, EAST).await.unwrap();
    assert!(codes(&up).contains(&opcode::S_CANT_FLY_ANYMORE) && !pilot.visit.soaring());
    // On the ground it does come back.
    pilot
        .visit
        .handle(opcode::C_PLAYER_LOCATION, &step([0.0; 3], 7))
        .unwrap();
    pilot.place = [0.0; 3];
    pilot.go(11.0, WALK, 0.0, EAST).await.unwrap();
    assert_eq!(pilot.visit.energy_spent(), 0.0);
}

#[tokio::test(start_paused = true)]
async fn reports_from_before_the_server_puts_a_player_down_are_no_jump() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    // Out of the air beside a roof 1,250 away: it comes down where it took off.
    pilot.run_dry(2_000.0).await;
    pilot.visit.set_mount(0, WINGS).unwrap();
    let mut frames = Vec::new();
    while pilot.visit.falls() {
        advance(seconds(1.0)).await;
        frames.extend(pilot.timer().unwrap());
    }
    assert!(codes(&frames).contains(&opcode::S_INSTANT_MOVE));
    for _ in 0..3 {
        pilot.go(1.0, WALK, 0.0, EAST).await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn climbing_reports_move_no_flier_and_no_farther_than_a_run() {
    let climb = |[x, y, z]: [f32; 3]| {
        let report = C_BROADCAST_CLIMBING { X: x, Y: y, Z: z };
        report.encode().unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut pilot) = Pilot::new(&dir).await;
    pilot.go(1.0, LEVEL, 250.0, UP).await.unwrap();
    let before = pilot.visit.location();
    let far = climb([50_000.0, 0.0, 0.0]);
    pilot
        .visit
        .handle(opcode::C_BROADCAST_CLIMBING, &far)
        .unwrap();
    assert_eq!(pilot.visit.location(), before);
    pilot.go(1.0, DESCENT, 250.0, [0.0, -1.0]).await.unwrap();
    pilot.go(0.1, LANDING, 0.0, EAST).await.unwrap();
    pilot.visit.set_mount(0, WINGS).unwrap();
    // The client climbs 60 a second.
    for up in 1..100 {
        advance(seconds(0.5)).await;
        let report = climb([0.0, 0.0, up as f32 * 30.0]);
        pilot
            .visit
            .handle(opcode::C_BROADCAST_CLIMBING, &report)
            .unwrap();
    }
    assert!(cheats(
        pilot.visit.handle(opcode::C_BROADCAST_CLIMBING, &far)
    ));
}

#[tokio::test(start_paused = true)]
async fn a_rider_hit_while_its_session_is_busy_is_thrown_off_with_its_next_report() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (_db, mut visit) = rider(&dir, players.clone()).await;
    let owner = visit.character().Id;
    visit.set_mount(1, HORSE).unwrap();
    let work = || players.lock().players[&owner].work_mailbox.clone();
    while work().try_send(online::WorkEvent::RefreshNpcs).is_ok() {}
    players.lock().players.get_mut(&owner).unwrap().suffer(1);
    let here = step(visit.location().1, 7);
    let frames = visit.handle(opcode::C_PLAYER_LOCATION, &here).unwrap();
    assert!(codes(&frames).contains(&opcode::S_UNMOUNT_VEHICLE));
    // And not once more after it got on again.
    visit.set_mount(1, HORSE).unwrap();
    visit.handle(opcode::C_PLAYER_LOCATION, &here).unwrap();
    assert_eq!(visit.mount_id, 1);
}

#[tokio::test(start_paused = true)]
async fn the_client_hears_of_its_energy_however_often_it_reports() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut visit) = rider(&dir, Default::default()).await;
    visit.set_mount(206, WINGS).unwrap();
    let told = tokio::time::Instant::now();
    fly(&mut visit, LEVEL, 0.0, 10.0).unwrap();
    for _ in 0..9 {
        advance(seconds(0.1)).await;
        fly(&mut visit, LEVEL, 10.0, 0.0).unwrap();
    }
    assert_eq!(visit.energy_deadline(), Some(told + seconds(1.0)));
}

#[tokio::test(start_paused = true)]
async fn a_flight_to_nowhere_does_not_count() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut visit) = rider(&dir, Default::default()).await;
    visit.set_mount(206, WINGS).unwrap();
    let start = visit.location().1;
    let [x, y, z] = start;
    let report = C_PLAYER_FLYING_LOCATION {
        Type: LEVEL,
        X: x + 10.0,
        Y: y,
        Z: z,
        DestX: f32::NAN,
        ..Default::default()
    };
    let report = report.encode().unwrap();
    visit
        .handle(opcode::C_PLAYER_FLYING_LOCATION, &report)
        .unwrap();
    assert_eq!((visit.location().1, visit.soaring()), (start, false));
}

#[tokio::test(start_paused = true)]
async fn a_loss_of_hp_throws_the_rider_off_and_a_slow_holds_the_mount() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (_db, mut visit) = rider(&dir, players.clone()).await;
    let owner = visit.character().Id;
    let suffer = |damage| {
        let mut online = players.lock();
        online.players.get_mut(&owner).unwrap().suffer(damage);
    };
    // On foot nothing happens.
    suffer(1);
    visit.set_mount(1, HORSE).unwrap();
    assert_eq!(visit.run_speed(), 250.0);
    suffer(0);
    assert!(visit.work_inbox.try_recv().is_err());
    suffer(1);
    let event = visit.work_inbox.try_recv();
    assert!(matches!(event, Ok(online::WorkEvent::Unseated)));

    visit.apply_abnormality(SLOW, 60_000).unwrap();
    assert_eq!(visit.run_speed(), 125.0);
}

#[tokio::test(start_paused = true)]
async fn another_book_of_the_same_mount_is_another_ride() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut visit) = rider(&dir, Default::default()).await;
    visit.set_mount(206, WINGS).unwrap();
    assert!(visit.rides(WINGS) && !visit.rides(SAME_WINGS));
    visit.set_mount(206, SAME_WINGS).unwrap();
    assert!(!visit.rides(WINGS) && visit.rides(SAME_WINGS));
    visit.set_mount(0, SAME_WINGS).unwrap();
    assert!(!visit.rides(SAME_WINGS));
}

#[tokio::test(start_paused = true)]
async fn who_dies_or_leaves_over_unknown_ground_is_found_where_it_took_off() {
    let dir = tempfile::tempdir().unwrap();
    let players = online::Players::default();
    let (_db, mut visit) = rider(&dir, players.clone()).await;
    let owner = visit.character().Id;
    let start = visit.location().1;
    let [x, y, z] = start;
    let up = async |visit: &mut Visit| {
        visit.set_mount(206, WINGS).unwrap();
        for _ in 0..3 {
            advance(seconds(3.0)).await;
            fly(visit, LEVEL, 100.0, 500.0).unwrap();
        }
    };
    up(&mut visit).await;
    assert_eq!(visit.location().1, [x + 300.0, y, z + 1_500.0]);
    assert!(visit.soaring() && players.lock().players[&owner].targetable());
    assert_eq!(visit.ground_place(), start);
    assert_eq!(visit.hp_after_fall(1_000, 1_000), 1_000);

    visit.show_death().unwrap();
    assert_eq!(visit.location().1, start);
    assert_eq!(visit.mount_id, 0);
    assert!(!visit.airborne() && !players.lock().players[&owner].off_ground());

    // Who gets off up there and leaves the game falls all the same, 1,500 units.
    up(&mut visit).await;
    visit.set_mount(0, WINGS).unwrap();
    assert!(visit.airborne() && !visit.soaring());
    assert_eq!(visit.ground_place(), start);
    assert_eq!(visit.hp_after_fall(1_000, 10_000), 1);
    assert_eq!(visit.hp_after_fall(200_000, 100_000), 200_000 - 108_000);
    // Where the server knows no ground, whoever says it stands does.
    visit
        .handle(opcode::C_PLAYER_LOCATION, &step([x, y, z], 7))
        .unwrap();
    assert!(!visit.airborne());
}

/// What one report costs the server while so many others stand around. Run with
/// `cargo test --release -p tera-server a_report_among_hundreds -- --ignored --nocapture`.
#[tokio::test(start_paused = true)]
#[ignore = "a benchmark"]
async fn a_report_among_hundreds() {
    const REPORTS: u32 = 2_000;
    for others in [0, 100, 300, 600] {
        let dir = tempfile::tempdir().unwrap();
        let players = online::Players::default();
        let (_db, visit) = rider(&dir, players.clone()).await;
        let zone = visit.location().0;
        let mut inboxes = Vec::new();
        for id in 0..others {
            let mut other = crate::npcs::tick_bench::player(1_000 + id, zone, Default::default());
            let (mailbox, inbox) = tokio::sync::mpsc::channel(64);
            other.mailbox = mailbox;
            inboxes.push(inbox);
            players.lock().players.insert(other.id, other);
        }
        let place = visit.location().1;
        let (mut pilot, mut costs) = (
            Pilot {
                visit,
                place,
                late: Vec::new(),
            },
            Vec::new(),
        );
        pilot.visit.set_mount(206, WINGS).unwrap();
        for kind in [WALK, LEVEL] {
            let mut spent = std::time::Duration::ZERO;
            for round in 0..REPORTS {
                pilot
                    .move_on(kind, if round % 40 < 20 { 250.0 } else { -250.0 }, EAST)
                    .await;
                if kind == LEVEL && round % 100 == 0 {
                    pilot.visit.set_mount(0, 0).unwrap();
                    pilot.visit.stand();
                    pilot.visit.set_mount(206, WINGS).unwrap();
                    pilot.visit.flying = Default::default();
                }
                let begun = std::time::Instant::now();
                pilot.arrive().unwrap();
                spent += begun.elapsed();
                for inbox in &mut inboxes {
                    while inbox.try_recv().is_ok() {}
                }
                while pilot.visit.inbox.try_recv().is_ok() {}
            }
            costs.push(spent / REPORTS);
        }
        println!(
            "{others} others: {:?} on the ground, {:?} in the air",
            costs[0], costs[1]
        );
    }
}
