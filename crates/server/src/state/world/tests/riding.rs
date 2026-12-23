// SPDX-License-Identifier: AGPL-3.0-only
//! Limits of a flight, with a clock that stands still unless a test moves it.

use super::*;
use std::io;
use tokio::time::advance;

const HORSE: u32 = 111_110;
/// Two books teach the same winged mount.
const WINGS: u32 = 117_003;
const SAME_WINGS: u32 = 117_004;
const SLOW: u32 = 70_001;
const LEVEL: i32 = 1;
const BOOST: i32 = 4;
const DESCENT: i32 = 7;
const LANDING: i32 = 8;

async fn rider(dir: &tempfile::TempDir, players: online::Players) -> (Database, Visit) {
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let wings = r#""VehicleId":206,"Mount":{"Speed":270,"Wings":{"Energy":1000.0,
        "Recovery":100.0,"Cost":26.0,"BoostCost":100.0,"DescentCost":13.0,"Speed":500.0}}"#;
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
                "StatEffects":[{{"Type":5,"Method":3,"Value":0.5}}]}}]"#
        ),
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    let mut visit = select_first(&db, players).await.unwrap().unwrap();
    visit.catalog = catalog;
    visit.set_movement_checks(true);
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    tokio::time::pause();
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

#[tokio::test]
async fn a_flight_goes_no_farther_than_its_time_allows() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut visit) = rider(&dir, Default::default()).await;
    visit.set_mount(206, WINGS).unwrap();
    let start = visit.location().1[0];
    // Nobody lands who has not taken off.
    for _ in 0..100 {
        assert!(fly(&mut visit, LANDING, 400.0, 0.0).unwrap().is_empty());
    }
    assert_eq!(visit.location().1[0], start);
    // Two seconds of its highest speed at once, however long it has waited, and no more.
    advance(seconds(60.0)).await;
    fly(&mut visit, BOOST, 900.0, 50.0).unwrap();
    assert_eq!(visit.location().1[0], start + 900.0);
    let back = fly(&mut visit, BOOST, 400.0, 0.0).unwrap();
    assert_eq!(codes(&back), [opcode::S_INSTANT_MOVE]);
    assert_eq!(visit.location().1[0], start + 900.0);
    // What was on its way when it was put back is not held against it.
    for _ in 0..20 {
        assert!(fly(&mut visit, BOOST, 400.0, 0.0).unwrap().is_empty());
    }
    // It goes on at the speed of the mount.
    for _ in 0..4 {
        advance(seconds(1.0)).await;
        fly(&mut visit, BOOST, 500.0, 0.0).unwrap();
    }
    assert_eq!(visit.location().1[0], start + 2_900.0);
    // Whoever keeps it up is a runner who is too fast.
    let mut told = 0;
    let end = loop {
        advance(seconds(1.1)).await;
        match fly(&mut visit, BOOST, 5_000.0, 0.0) {
            Ok(frames) => told += codes(&frames).len(),
            Err(error) => break error,
        }
    };
    assert_eq!((told, end.kind()), (1, io::ErrorKind::ConnectionAborted));
}

#[tokio::test]
async fn short_hops_are_no_faster_than_riding() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut visit) = rider(&dir, Default::default()).await;
    visit.set_mount(206, WINGS).unwrap();
    let start = visit.location().1[0];
    // Ten seconds of hops, twenty a second, each as far as it gets.
    for _ in 0..200 {
        advance(seconds(0.05)).await;
        for east in [100.0, 50.0, 10.0] {
            let _ = fly(&mut visit, LEVEL, east, 0.0);
        }
        let _ = fly(&mut visit, LANDING, 0.0, 0.0);
    }
    let way = visit.location().1[0] - start;
    // 1,000 that it had saved up, and 270 a second with what runners are allowed on top.
    assert!(way <= 1_000.0 + 10.0 * 270.0 * 1.3, "{way}");
}

#[tokio::test]
async fn without_energy_nobody_stays_up() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut visit) = rider(&dir, Default::default()).await;
    visit.set_mount(206, WINGS).unwrap();
    fly(&mut visit, LEVEL, 0.0, 900.0).unwrap();
    // Up costs as much as level flight, even if the client calls it a descent.
    fly(&mut visit, DESCENT, 0.0, 1.0).unwrap();
    advance(seconds(39.0)).await;
    fly(&mut visit, LEVEL, 0.0, 0.0).unwrap();
    let empty = visit.beat_wings().unwrap();
    assert_eq!(
        codes(&empty),
        [
            opcode::S_PLAYER_CHANGE_FLIGHT_ENERGY,
            opcode::S_CANT_FLY_ANYMORE
        ]
    );
    // It glides down at 30 degrees, but not at the same height for ever.
    for _ in 0..4 {
        advance(seconds(1.0)).await;
        assert!(fly(&mut visit, DESCENT, 170.0, -100.0).unwrap().is_empty());
    }
    let mut level = 0.0;
    let thrown = loop {
        advance(seconds(1.0)).await;
        let frames = fly(&mut visit, DESCENT, 200.0, 0.0).unwrap();
        if !frames.is_empty() {
            break frames;
        }
        level += 200.0;
    };
    assert!(codes(&thrown).contains(&opcode::S_UNMOUNT_VEHICLE));
    assert!((600.0..=1_000.0).contains(&level), "{level}");
    assert!(visit.mount_id == 0 && visit.airborne() && !visit.soaring());
}

#[tokio::test]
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

#[tokio::test]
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

#[tokio::test]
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

#[tokio::test]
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

#[tokio::test]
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
    // A step on the ground ends that.
    let step = C_PLAYER_LOCATION {
        X: x,
        Y: y,
        Z: z,
        DestX: x,
        DestY: y,
        DestZ: z,
        ..Default::default()
    };
    visit
        .handle(opcode::C_PLAYER_LOCATION, &step.encode().unwrap())
        .unwrap();
    assert!(!visit.airborne());
}
