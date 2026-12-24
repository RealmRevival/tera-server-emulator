// SPDX-License-Identifier: AGPL-3.0-only
//! Logging in inside a dungeon that everybody shares: only who was there before stays there.
//! The teleporters that stand in dungeons lead out.

use super::*;

/// 9017 with one event, which makes it start over by itself.
fn dungeon() -> RuntimeCatalog {
    let mut catalog = RuntimeCatalog::default();
    let content = r#"{"dungeonEvents": [{"zoneId": 9017, "trigger": "initialize", "tasks": [
        {"action": {"flag": {"name": "open", "value": 1}}}]}]}"#;
    catalog.apply_world_content(content).unwrap();
    catalog
}

#[tokio::test]
async fn a_login_inside_a_dungeon_that_started_over_begins_in_the_town_outside() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let inside = [22_984.0, -130_320.0, 12_251.0];
    assert!(db.lock().save_location(1, 9017, inside, 0).unwrap());
    let (address, server) = host_test_world(db, Arc::new(dungeon()), None, 2).await;

    // The server has never seen this player in there.
    let mut alice = TestClient::connect(address, "first", 1).await;
    assert_ne!(alice.entry.Zone, 9017);
    gm::run(&mut alice, "/@teleport 9017 22984 -130320 12251").await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    assert_eq!(alice.receive_next::<S_ENTER_DUNGEON>().await.Id, 9017);
    drop(alice);

    // Back at once: the dungeon is still the same.
    let alice = TestClient::connect(address, "first", 1).await;
    assert_eq!((alice.entry.Zone, alice.entry.X), (9017, inside[0]));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn the_teleporter_in_a_dungeon_leads_out() {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| put(&temp, name, text);
    write("quests.json", "[]");
    write(
        "teleport_destinations.json",
        r#"[{"Id":4173501,"Continent":7001,"Name":"Outside","Dungeon":false,"Conditions":[]}]"#,
    );
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":417,"TemplateId":3501},"Name":"Exit Teleportal",
            "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,"Spawns":[]}]}"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    // It belongs to no event; its territory is filled when the dungeon opens.
    let content = r#"{"eventTerritories": [{"id": 1, "placedIn": [9017], "npcs": [
        {"npc": {"huntingZoneId": 417, "templateId": 3501}, "x": 41600.0, "y": 70009.0,
            "z": 2214.0}]}]}"#;
    catalog.apply_world_content(content).unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    gm::run(&mut alice, "/@teleport 9017 41576 70009 2214").await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let exit = alice.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!((exit.HuntingZoneId, exit.TemplateId), (417, 3501));
    alice
        .send(C_NPC_CONTACT {
            GameId: exit.GameId,
        })
        .await;
    // Its menu, then the list of places.
    for _ in 0..2 {
        let page = alice.receive_next::<S_DIALOG>().await;
        let answer = C_DIALOG {
            Id: page.Id,
            Index: 1,
            ..Default::default()
        };
        alice.send(answer).await;
    }
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, 7001);
    drop(alice);
    server.await.unwrap();
}

/// The page of a request shows how often the player has cleared its dungeon.
#[tokio::test]
async fn the_page_of_a_request_counts_the_clears_of_its_dungeon() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO character_dungeon_clears(character_id, continent_id, clears)
             VALUES (1, 9087, 12), (2, 9088, 3);",
        )
        .unwrap();
    let (address, server) = host_test_world(db, Arc::default(), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    for (dungeon, clears) in [(9087, 12), (9088, 0)] {
        alice
            .send(C_EVENT_MATCHING_DUNGEON_DETAIL_INFO {
                Request: 5,
                Dungeon: dungeon,
            })
            .await;
        let page = alice
            .receive_next::<S_EVENT_MATCHING_DUNGEON_DETAIL_INFO>()
            .await;
        let expected = S_EVENT_MATCHING_DUNGEON_DETAIL_INFO {
            Request: 5,
            Dungeon: dungeon,
            Clears: clears,
            Resurrections: 0,
            Skilled: clears > 0,
        };
        assert_eq!(page, expected);
    }
    drop(alice);
    server.await.unwrap();
}
