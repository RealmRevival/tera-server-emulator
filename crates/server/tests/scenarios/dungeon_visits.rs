// SPDX-License-Identifier: AGPL-3.0-only
//! Logging in inside a dungeon: whoever still has its copy stays there.
//! The teleporters that stand in dungeons lead out.

use super::*;
use tera_database::Container;

/// 9017 with one event.
fn dungeon() -> RuntimeCatalog {
    let mut catalog = RuntimeCatalog::default();
    let content = r#"{"dungeonEvents": [{"zoneId": 9017, "trigger": "initialize", "tasks": [
        {"action": {"flag": {"name": "open", "value": 1}}}]}]}"#;
    catalog.apply_world_content(content).unwrap();
    catalog
}

#[tokio::test]
async fn a_login_without_a_copy_of_the_dungeon_begins_in_the_town_outside() {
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

/// 2100 ends with the last step out of it.
#[tokio::test]
async fn a_lost_connection_holds_a_dungeon_that_a_logout_ends() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    go(&mut alice, "2100 12345 4336 15047").await;
    drop(alice);
    let mut alice = TestClient::connect(address, "first", 1).await;
    assert_eq!(alice.entry.Zone, 2100);
    alice.write(frame(opcode::C_EXIT, &[]).unwrap()).await;
    alice.receive_next::<S_EXIT>().await;
    drop(alice);
    let alice = TestClient::connect(address, "first", 1).await;
    assert_eq!(alice.entry.Zone, 2000);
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

/// A teleportal outside of a dungeon for parties.
struct Gate {
    dungeon: i32,
    portal: (u16, u32),
    destination: i32,
    /// Where the dungeon lets players out.
    outside: i32,
    level: i32,
    item_level: i32,
}

const GATES: [Gate; 1] = [Gate {
    dungeon: 9053,
    portal: (75, 1501),
    destination: 7_515_011,
    outside: 7013,
    level: 68,
    item_level: 452,
}];

/// Takes the first way of the teleportal `gate` and loads the map.
async fn ride(client: &mut TestClient, gate: u64) -> i32 {
    client.send(C_NPC_CONTACT { GameId: gate }).await;
    // Its menu, then the list of places.
    for _ in 0..2 {
        let page = client.receive_next::<S_DIALOG>().await;
        let answer = C_DIALOG {
            Id: page.Id,
            Index: 1,
            ..Default::default()
        };
        client.send(answer).await;
    }
    let zone = client.receive_next::<S_LOAD_TOPO>().await.Zone;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    zone
}

/// A party stands before the teleportal and one of it does not meet the rules: the dungeon turns
/// that one away and tells why, and the others are in it.
#[tokio::test]
async fn a_party_goes_in_without_the_member_that_is_too_low() {
    for gate in GATES {
        let Gate {
            dungeon,
            portal: (zone, template),
            destination,
            outside,
            level,
            item_level,
        } = gate;
        // The sword counts by its enchant here: 115 and five for each step.
        for (low_level, low_enchant, reason) in [
            (level - 1, 120, format!("needs level {level}")),
            (level, 1, format!("needs item level {item_level}")),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("test.db");
            let db = empty_inventory_fixture(&path);
            let sql = rusqlite::Connection::open(&path).unwrap();
            for (owner, level, enchant) in [(1, level, 120), (2, low_level, low_enchant)] {
                sql.execute("UPDATE characters SET level=?2 WHERE id=?1", (owner, level))
                    .unwrap();
                sql.execute(
                    "INSERT INTO inventory_items (character_id,item_id,container,slot,amount,enchant)
                     VALUES (?1,30000,?2,1,1,?3)",
                    (owner, Container::Equipment as u32, enchant),
                )
                .unwrap();
            }
            let write =
                |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
            write("quests.json", "[]");
            write(
                "teleport_destinations.json",
                &format!(
                    r#"[{{"Id":{destination},"Continent":{dungeon},"Name":"In","Dungeon":true,
                        "Conditions":[]}}]"#
                ),
            );
            write(
                "gameplay.json",
                &format!(
                    r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":{zone},"TemplateId":{template}}},
                        "Name":"Teleportal","Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
                        "Spawns":[{{"ZoneId":5,"X":16270.0,"Y":1253.0,"Z":-4410.0}}]}}]}}"#
                ),
            );
            let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
            catalog
                .load_gameplay_rules(&temp.path().join("gameplay.json"))
                .unwrap();
            let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
            let mut alice = TestClient::connect(address, "first", 1).await;
            let gate = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
            let mut boris = TestClient::connect(address, "second", 2).await;
            assert_eq!(boris.receive_next::<S_SPAWN_NPC>().await.GameId, gate);
            form_party(&mut alice, &mut boris, "Boris").await;

            assert_eq!(ride(&mut alice, gate).await, dungeon);
            let entered = alice.receive_next::<S_ENTER_DUNGEON>().await.Id;
            assert_eq!(entered as i32, dungeon);
            assert_eq!(ride(&mut boris, gate).await, dungeon);
            let told = boris.receive_next::<S_CHAT>().await.Message;
            assert!(told.contains(&reason), "{dungeon}: {told}");
            assert_eq!(boris.receive_next::<S_LOAD_TOPO>().await.Zone, outside);
            // She is still in there, and both are still a party.
            let frames = alice.frames_so_far().await;
            let kinds = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
            let gone = [opcode::S_LOAD_TOPO, opcode::S_LEAVE_PARTY];
            assert!(!kinds.into_iter().any(|kind| gone.contains(&kind)));
            drop((alice, boris));
            server.await.unwrap();
        }
    }
}

const DUNGEON: i32 = 9017;
const INSIDE: &str = "9017 22984 -130320 12251";
const OUTSIDE: &str = "5 16260 1253 -4410";

/// Teleports and loads the map.
async fn go(client: &mut TestClient, place: &str) {
    gm::run(client, &format!("/@teleport {place}")).await;
    load(client).await;
}

async fn load(client: &mut TestClient) {
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    client.receive_next::<S_SPAWN_ME>().await;
}

/// Whom the client has been shown lately.
async fn seen(client: &mut TestClient) -> Vec<u64> {
    let frames = client.frames_so_far().await;
    let spawns = frames
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == S_SPAWN_USER::OPCODE);
    spawns
        .map(|frame| S_SPAWN_USER::decode(frame).unwrap().GameId)
        .collect()
}

async fn told(client: &mut TestClient, name: &str) {
    let text = tera_protocol::sysmsg::format(name, &[]);
    loop {
        // Whatever names it holds.
        let message = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        if message.split('\x0b').next() == Some(&text) {
            return;
        }
    }
}

#[tokio::test]
async fn a_party_shares_its_dungeon_and_whoever_leaves_it_goes_out() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(dungeon()), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;

    // Strangers do not meet in a dungeon.
    go(&mut alice, INSIDE).await;
    go(&mut boris, INSIDE).await;
    assert!(seen(&mut boris).await.is_empty() && seen(&mut alice).await.is_empty());
    go(&mut boris, OUTSIDE).await;
    let (_, message) = gm::run(&mut boris, "/@goto Alice").await;
    assert!(message.contains("Teleporting to Alice"), "{message}");
    load(&mut boris).await;
    assert_eq!(seen(&mut boris).await, [player_game_id(1)], "but a GM does");
    go(&mut boris, OUTSIDE).await;
    // His own one would be as good as hers for the party, so he gives it up.
    boris.send(C_RESET_ALL_DUNGEON {}).await;
    told(&mut boris, "SMT_RESET_DUNGEON_GET_OUT").await;

    // She invites him from inside, and he comes into hers.
    form_party(&mut alice, &mut boris, "Boris").await;
    go(&mut boris, INSIDE).await;
    assert_eq!(seen(&mut boris).await, [player_game_id(1)]);

    // He leaves the party, but not the dungeon. It is hers now, and he has a moment to go.
    boris.send(C_LEAVE_PARTY::default()).await;
    told(&mut boris, "SMT_LOST_DUNGEON_OWNERSHIP").await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let out = boris.receive_next::<S_LOAD_TOPO>().await;
    assert_ne!(out.Zone, DUNGEON);
    load(&mut boris).await;
    // She has stayed all the time.
    let frames = alice.frames_so_far().await;
    let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    assert_eq!(codes.filter(|&code| code == opcode::S_LOAD_TOPO).count(), 0);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_party_votes_to_begin_its_dungeons_anew() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(dungeon()), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    go(&mut alice, INSIDE).await;
    alice.send(C_RESET_ALL_DUNGEON {}).await;
    told(&mut alice, "SMT_DUNGEON_CANT_RESET").await;
    go(&mut alice, OUTSIDE).await;
    for (agrees, answer) in [
        (false, "SMT_REJECT_VOTE_PARTY_DUNGEONRESET"),
        (true, "SMT_RESET_DUNGEON_GET_OUT"),
    ] {
        alice.send(C_RESET_ALL_DUNGEON {}).await;
        assert!(
            alice
                .receive_next::<S_VOTE_RESET_ALL_DUNGEON>()
                .await
                .Leader
        );
        assert!(
            !boris
                .receive_next::<S_VOTE_RESET_ALL_DUNGEON>()
                .await
                .Leader
        );
        boris
            .send(C_VOTE_RESET_ALL_DUNGEON { Agrees: agrees })
            .await;
        // Whoever refuses knows, and the leader reads it.
        if agrees {
            boris.receive_next::<S_COMPLETE_VOTE>().await;
            told(&mut boris, answer).await;
            alice.receive_next::<S_COMPLETE_VOTE>().await;
        } else {
            boris
                .receive_next::<S_CANCEL_VOTE_RESET_ALL_DUNGEON>()
                .await;
            alice
                .receive_next::<S_CANCEL_VOTE_RESET_ALL_DUNGEON>()
                .await;
        }
        told(&mut alice, answer).await;
        // She may not ask again at once.
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
    alice.send(C_RESET_ALL_DUNGEON {}).await;
    told(&mut alice, "SMT_YOU_CANT_RESET_DUNGEON_NO_NOTHING").await;
    drop((alice, boris));
    server.await.unwrap();
}
