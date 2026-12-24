// SPDX-License-Identifier: AGPL-3.0-only
//! Jump gears: who is thrown, where it lands, and that nobody gets ahead with it.

use super::*;

/// A gear of the floating islands and one of a dungeon that asks for an effect.
const ISLANDS: i32 = 2000;
const GEAR: i32 = 200_900_001;
const ON_IT: [f32; 3] = [111_357.0, -119_031.0, 14_712.0];
const LANDING: [f32; 3] = [112_252.8, -132_183.5, 18_159.1];
/// One second on the gear and six in the air.
const FLIGHT: Duration = Duration::from_secs(7);

fn stand_at(continent: i32, [x, y, z]: [f32; 3]) -> String {
    format!("UPDATE characters SET zone_id={continent}, x={x:?}, y={y:?}, z={z:?}")
}

/// Alice and Boris on the gear, with the movement checks players have.
async fn on_the_gear() -> (Database, tempfile::TempDir, TestClient, TestClient) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(&stand_at(ISLANDS, ON_IT)).unwrap();
    let address = host_checked_world(db.clone(), Arc::default(), 3).await;
    let alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    (db, temp, alice, boris)
}

fn off(kind: i32, gear: i32) -> C_USE_JUMPGEAR {
    C_USE_JUMPGEAR {
        Kind: kind,
        Gear: gear,
    }
}

fn landed() -> C_ARRIVE_AT_JUMPGEAR_DESTINATION {
    C_ARRIVE_AT_JUMPGEAR_DESTINATION {
        Kind: GEAR,
        Heading: 77,
        // Where it claims to be counts for nothing.
        X: 1.0,
        ..Default::default()
    }
}

fn walk(x: f32) -> C_PLAYER_LOCATION {
    let [_, y, z] = LANDING;
    C_PLAYER_LOCATION {
        X: x,
        Y: y,
        Z: z,
        DestX: x,
        DestY: y,
        DestZ: z,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_jump_gear_throws_its_user_and_both_see_it() {
    let (_db, _temp, mut alice, mut boris) = on_the_gear().await;
    // Another kind than the gear is, and a gear far away.
    for wrong in [off(GEAR + 1, GEAR), off(GEAR, 200_900_105)] {
        assert!(all::<S_USE_JUMPGEAR>(&ask(&mut alice, wrong).await).is_empty());
    }
    alice.send(off(GEAR, GEAR)).await;
    for client in [&mut alice, &mut boris] {
        let thrown = client.receive_next::<S_USE_JUMPGEAR>().await;
        assert_eq!((thrown.GameId, thrown.Kind), (player_game_id(1), GEAR));
        assert_eq!([thrown.DestX, thrown.DestY, thrown.DestZ], LANDING);
    }
    tokio::time::sleep(FLIGHT / 2).await;
    alice
        .send(C_JUMPGEAR_LOCATION {
            Kind: GEAR,
            State: 1,
            X: 5.0,
            Progress: 0.4,
            ..Default::default()
        })
        .await;
    let seen = boris.receive_next::<S_JUMPGEAR_LOCATION>().await;
    assert_eq!((seen.State, seen.Progress), (1, 0.4));
    // The server knows where that is: past 2.5 of 6 seconds in the air.
    let part = (seen.Y - ON_IT[1]) / (LANDING[1] - ON_IT[1]);
    assert!((0.38..0.45).contains(&part), "{part}");
    // Nobody lands early, and nobody walks meanwhile.
    let early = ask(&mut alice, landed()).await;
    assert!(all::<S_ARRIVE_AT_JUMPGEAR_DESTINATION>(&early).is_empty());
    alice.send(walk(ON_IT[0])).await;
    tokio::time::sleep(FLIGHT / 2).await;
    alice.send(landed()).await;
    for client in [&mut alice, &mut boris] {
        let there = client
            .receive_next::<S_ARRIVE_AT_JUMPGEAR_DESTINATION>()
            .await;
        assert_eq!([there.X, there.Y, there.Z], LANDING);
        assert_eq!(there.Heading, 77);
    }
    // It goes on from there on foot, without having been too fast.
    for step in 1..=20 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        alice.send(walk(LANDING[0] + step as f32 * 20.0)).await;
    }
    ping_through(&mut alice).await;
}

#[tokio::test]
async fn who_says_nothing_is_put_down_at_the_landing() {
    let (_db, _temp, mut alice, mut boris) = on_the_gear().await;
    alice.send(off(GEAR, GEAR)).await;
    alice.receive_next::<S_USE_JUMPGEAR>().await;
    let since = tokio::time::Instant::now();
    for client in [&mut alice, &mut boris] {
        let put = client.receive_next::<S_INSTANT_MOVE>().await;
        assert_eq!([put.X, put.Y, put.Z], LANDING);
    }
    assert!((12..=14).contains(&since.elapsed().as_secs()));
    // The landing that comes after that is nothing new.
    let late = ask(&mut alice, landed()).await;
    assert!(all::<S_ARRIVE_AT_JUMPGEAR_DESTINATION>(&late).is_empty());
    alice.send(walk(LANDING[0] + 10.0)).await;
    ping_through(&mut alice).await;
}

#[tokio::test]
async fn who_leaves_in_the_air_is_found_at_the_landing() {
    let (db, _temp, mut alice, mut boris) = on_the_gear().await;
    alice.send(off(GEAR, GEAR)).await;
    alice.receive_next::<S_USE_JUMPGEAR>().await;
    drop(alice);
    boris.receive_next::<S_DESPAWN_USER>().await;
    // The character is free again once it has been saved.
    for _ in 0..200 {
        let saved = db.lock().select("first", 1).unwrap();
        if let Some(saved) = saved {
            assert_eq!((saved.zone, saved.xyz), (ISLANDS, LANDING));
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never saved");
}
