// SPDX-License-Identifier: AGPL-3.0-only
//! Logging in inside a dungeon that everybody shares: only who was there before stays there.

use super::*;

/// 9830 with one event, which makes it start over by itself.
fn dungeon() -> RuntimeCatalog {
    let mut catalog = RuntimeCatalog::default();
    let content = r#"{"dungeonEvents": [{"zoneId": 9830, "trigger": "initialize", "tasks": [
        {"action": {"flag": {"name": "open", "value": 1}}}]}]}"#;
    catalog.apply_world_content(content).unwrap();
    catalog
}

#[tokio::test]
async fn a_login_inside_a_dungeon_that_started_over_begins_in_the_town_outside() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let inside = [22_984.0, -130_320.0, 12_251.0];
    assert!(db.lock().save_location(1, 9830, inside, 0).unwrap());
    let (address, server) = host_test_world(db, Arc::new(dungeon()), None, 2).await;

    // The server has never seen this player in there.
    let mut alice = TestClient::connect(address, "first", 1).await;
    assert_ne!(alice.entry.Zone, 9830);
    gm::run(&mut alice, "/@teleport 9830 22984 -130320 12251").await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    assert_eq!(alice.receive_next::<S_ENTER_DUNGEON>().await.Id, 9830);
    drop(alice);

    // Back at once: the dungeon is still the same.
    let alice = TestClient::connect(address, "first", 1).await;
    assert_eq!((alice.entry.Zone, alice.entry.X), (9830, inside[0]));
    drop(alice);
    server.await.unwrap();
}
