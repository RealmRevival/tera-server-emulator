// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Sends `command` through chat and reads until its confirmation line. Returns the opcodes sent
/// before the confirmation and the confirmation text.
async fn run(client: &mut TestClient, command: &str) -> (Vec<u16>, String) {
    client
        .send(C_CHAT {
            Message: command.into(),
            Channel: 0,
        })
        .await;
    let mut seen = Vec::new();
    loop {
        let packet = client.read().await;
        let code = field_u16(&packet, 2).unwrap();
        if code == opcode::S_CHAT {
            let chat = S_CHAT::decode(&packet).unwrap();
            return (seen, chat.Message);
        }
        seen.push(code);
    }
}

#[tokio::test]
async fn gm_commands_change_level_quests_vitals_and_guards_over_encrypted_transport() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":59901,"IsMission":false,"Tasks":[
            {"Id":1,"NextId":2,"Kind":15,"Objectives":[{"SkillId":220100,"RequiredCount":1}]},
            {"Id":2,"NextId":3,"Kind":15,"Objectives":[{"SkillId":220100,"RequiredCount":1}]},
            {"Id":3,"Kind":15,"Objectives":[{"SkillId":220100,"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    let (seen, message) = run(&mut client, "!level 70").await;
    assert!(message.contains("Level 1 -> 70"), "{message}");
    assert!(seen.contains(&opcode::S_USER_LEVELUP));
    assert!(seen.contains(&opcode::S_PLAYER_CHANGE_EXP));
    let (_, message) = run(&mut client, "!level 71").await;
    assert!(message.contains("between 1 and 70"), "{message}");

    let (_, message) = run(&mut client, "!start_quest 59901").await;
    assert!(message.contains("task 1"), "{message}");
    let (_, message) = run(&mut client, "!next_task 59901").await;
    assert!(message.contains("task 2"), "{message}");
    let (_, message) = run(&mut client, "!jump_task 59901 3").await;
    assert!(message.contains("task 3"), "{message}");
    let (_, message) = run(&mut client, "!next_task 59901").await;
    assert!(message.contains("last task"), "{message}");
    let (_, message) = run(&mut client, "!get_quest 59901").await;
    assert!(message.contains("task 3"), "{message}");
    let (_, message) = run(&mut client, "!complete_quest 59901").await;
    assert!(message.contains("Completed quest #59901"), "{message}");

    let (_, message) = run(&mut client, "/@nodie on").await;
    assert!(message.contains("HP stays above 0"), "{message}");
    let (_, message) = run(&mut client, "/@nodie on").await;
    assert!(message.contains("HP stays above 0"), "{message}");
    let (_, message) = run(&mut client, "!nocool maybe").await;
    assert!(message.contains("on or off"), "{message}");
    let (seen, _) = run(&mut client, "!killme").await;
    assert!(seen.contains(&opcode::S_CREATURE_LIFE));
    assert!(seen.contains(&opcode::S_SHOW_REVIVE_UI));
    let (seen, message) = run(&mut client, "!resurrection").await;
    assert!(seen.contains(&opcode::S_CREATURE_LIFE), "{message}");

    let (_, message) = run(&mut client, "!start_quest 59901").await;
    assert!(message.contains("task 1"), "{message}");
    let (_, message) = run(&mut client, "/@clear_quest").await;
    assert!(message.contains("Forgot 1 quests"), "{message}");
    let (_, message) = run(&mut client, "!complete_quest 59901").await;
    assert!(message.contains("Completed quest #59901"), "{message}");
    let (_, message) = run(&mut client, "!setmoney 5000").await;
    assert!(message.contains("5000 copper"), "{message}");
    let (_, message) = run(&mut client, "!makemoney 250").await;
    assert!(message.contains("5250 copper"), "{message}");
    let (_, message) = run(&mut client, "!dr_open").await;
    assert!(message.contains("not implemented yet"), "{message}");
    let (_, message) = run(&mut client, "!no_such_command").await;
    assert!(message.contains("Unknown GM command"), "{message}");

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let progression = store.progression(1).unwrap().unwrap();
    assert_eq!((progression.level, progression.money), (70, 5250));
    let quest = &store.quest_journal(1).unwrap()[0];
    assert_eq!((quest.id, quest.completed), (59901, true));
}

#[tokio::test]
async fn workshop_commands_use_owned_stacks_and_persistent_pockets() {
    use tera_database::Container;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .exchange(1, &[(800, 6), (901, 1)], 0)
        .unwrap()
        .unwrap();
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{"901":10},"categories":{"901":"staff"},"cooldowns":{}}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.apply_world_content(r#"{"workshop":{"pocketCost":200,"unbindCost":10,"repairPerPoint":2,"reviveWear":5,
        "recipes":[{"operation":"combine","input":800,"required":3,"output":801,"amount":1,"cost":5},
                   {"operation":"dismantle","input":801,"required":1,"output":800,"amount":2,"cost":1}]}}"#).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    for args in [
        "combine 0",
        "dismantle 2",
        "bind 1",
        "unbind 1",
        "expand",
        "filter 800",
        "collect",
    ] {
        let (_, reply) = run(&mut client, &format!("!gear {args}")).await;
        assert!(reply.contains("updated"), "{args} {reply}");
    }
    for args in ["expand", "dismantle 0", "unbind 1", "apply 1", "collect"] {
        assert!(
            run(&mut client, &format!("!gear {args}"))
                .await
                .1
                .contains("rejected")
        );
    }
    assert_eq!(db.lock().money(1).unwrap(), 99784);
    assert_eq!(db.lock().pocket_filter(2).unwrap(), None);
    client
        .send(C_SHOW_ITEMLIST {
            Pocket: 1,
            ..Default::default()
        })
        .await;
    client.expect(opcode::S_INVEN_USERDATA).await;
    let list = client.receive::<S_ITEMLIST>().await;
    assert_eq!(
        (list.Pocket, list.NumPockets, list.Items[0].Amount),
        (1, 2, 5)
    );
    client
        .send(C_MOVE_ITEM {
            GameId: player_game_id(1),
            FromPocket: 1,
            ..Default::default()
        })
        .await;
    client.receive_next::<S_INVEN_USERDATA>().await;
    for _ in 0..3 {
        client.expect(opcode::S_ITEMLIST).await;
    }
    assert!(db.lock().items(1, Container::Pocket).unwrap().is_empty());
    let gear = db.lock().items(1, Container::Inventory).unwrap()[1].db_id;
    client
        .send(C_USE_ITEM {
            ItemId: 901,
            DbId: gear as u64,
            ..Default::default()
        })
        .await;
    client.receive_next::<S_USER_EXTERNAL_CHANGE>().await;
    assert!(run(&mut client, "!gear save 1").await.1.contains("updated"));
    db.lock().revive_with_wear(1, 100, 10, 5).unwrap();
    client
        .send(C_UNEQUIP_ITEM {
            GameId: player_game_id(1),
            ProfileSlot: 1,
            InvenSlot: 1,
            ..Default::default()
        })
        .await;
    client.receive_next::<S_USER_EXTERNAL_CHANGE>().await;
    assert!(
        run(&mut client, "!gear repair 1")
            .await
            .1
            .contains("updated")
    );
    assert_eq!(db.lock().money(1).unwrap(), 99774);
    let (frames, reply) = run(&mut client, "!gear apply 1").await;
    assert!(reply.contains("updated"));
    assert!(frames.contains(&opcode::S_USER_EXTERNAL_CHANGE));
    drop(client);
    server.await.unwrap();
    let db = Store::open(&path).unwrap();
    assert_eq!(db.pocket_filter(1).unwrap(), Some(800));
    let equipped = db.items(1, Container::Equipment).unwrap();
    assert_eq!((equipped[0].db_id, equipped[0].wear), (gear, 0));
}

#[tokio::test]
async fn saved_positions_and_summons_teleport_players() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let catalog = Arc::new(RuntimeCatalog::default());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;

    for name in ["Home", "Camp"] {
        alice
            .send(C_ADD_TELEPORT_TO_POS_LIST { Name: name.into() })
            .await;
    }
    alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
    let list = alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
    assert_eq!(list.Locations.len(), 2);
    alice.send(C_DELETE_TELEPORT_TO_POS_LIST { Index: 0 }).await;
    let list = alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
    assert_eq!(list.Locations.len(), 1);
    assert_eq!(list.Locations[0].Name, "Camp");

    let (_, message) = run(&mut alice, "!summon Boris").await;
    assert!(message.contains("Boris"), "{message}");
    let ask = boris.receive_next::<S_ASK_TELEPORT>().await;
    assert_eq!(ask.Name, "Alice");
    boris.send(C_REPLY_TELEPORT { Accept: 1 }).await;
    boris.receive_next::<S_LOAD_TOPO>().await;

    alice.send(C_TELEPORT_TO_POS { Index: 0 }).await;
    assert_eq!(
        alice.receive_next::<S_LOAD_TOPO>().await.Zone,
        list.Locations[0].Zone
    );
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

/// Travels to continent 9017 and finishes loading it.
async fn enter_dungeon(client: &mut TestClient) {
    let (seen, _) = run(client, "!teleport 9017 0 0 0").await;
    assert!(seen.contains(&opcode::S_LOAD_TOPO));
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
}

#[tokio::test]
async fn dungeon_entries_count_per_day_and_turn_away_the_extra_entry() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // 9017 allows one entry a day.
    enter_dungeon(&mut alice).await;
    assert_eq!(alice.receive_next::<S_ENTER_DUNGEON>().await.Id, 9017);
    alice.send(C_DUNGEON_COOL_TIME_LIST {}).await;
    let list = alice.receive_next::<S_DUNGEON_COOL_TIME_LIST>().await;
    let entry = list
        .Dungeons
        .iter()
        .find(|dungeon| dungeon.Id == 9017)
        .unwrap();
    assert_eq!(entry.EntriesDay, 0);

    let (seen, _) = run(&mut alice, "!teleport 5 16260 1253 -4410").await;
    assert!(seen.contains(&opcode::S_LOAD_TOPO));
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    enter_dungeon(&mut alice).await;
    let refused = alice.receive_next::<S_CHAT>().await;
    assert!(
        refused.Message.contains("No entries left"),
        "{}",
        refused.Message
    );
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, 5);
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;

    alice.send(C_RESET_ALL_DUNGEON {}).await;
    let list = alice.receive_next::<S_DUNGEON_COOL_TIME_LIST>().await;
    let entry = list
        .Dungeons
        .iter()
        .find(|dungeon| dungeon.Id == 9017)
        .unwrap();
    assert_eq!(entry.EntriesDay, 1);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn dungeons_turn_away_characters_below_their_level_or_item_level() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // 3036 needs level 70 and item level 484.
    let try_enter = async |client: &mut TestClient| -> String {
        let (seen, _) = run(client, "!teleport 3036 0 0 0").await;
        assert!(seen.contains(&opcode::S_LOAD_TOPO));
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        let refused = client.receive_next::<S_CHAT>().await.Message;
        assert_eq!(client.receive_next::<S_LOAD_TOPO>().await.Zone, 5);
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        refused
    };
    assert!(try_enter(&mut alice).await.contains("level 70"));
    run(&mut alice, "!level 70").await;
    assert!(try_enter(&mut alice).await.contains("item level 484"));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_npc_commands_spawn_enrage_kill_and_remove_npcs() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "header\n9\t92\t31\t1\t1000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t[]\n",
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let (_, message) = run(&mut alice, "!spawnnpc 9:92 3").await;
    assert!(message.contains("Spawned 3 NPC(s)."), "{message}");
    let (_, message) = run(&mut alice, "!spawnnpc 9:999").await;
    assert!(message.contains("not in the catalog"), "{message}");
    let (_, message) = run(&mut alice, "!pausenpc 500").await;
    assert!(message.contains("3 NPC(s)"), "{message}");
    let (_, message) = run(&mut alice, "!vaporize").await;
    assert!(message.contains("Removed NPC 9:92."), "{message}");
    let (_, message) = run(&mut alice, "!kill 500").await;
    assert!(message.contains("2 NPC(s)"), "{message}");
    let (_, message) = run(&mut alice, "!vaporize").await;
    assert!(message.contains("No NPC nearby."), "{message}");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_item_commands_list_delete_and_expand_the_inventory() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    run(&mut alice, "!item_add 6552 5").await;
    let (_, message) = run(&mut alice, "!item_list").await;
    assert!(message.contains("#6552x5"), "{message}");
    let (_, message) = run(&mut alice, "!item_del 6552 3").await;
    assert!(message.contains("x3"), "{message}");
    let (_, message) = run(&mut alice, "!item_list").await;
    assert!(message.contains("#6552x2"), "{message}");
    let (_, message) = run(&mut alice, "!showinven Boris").await;
    assert!(message.contains("empty"), "{message}");
    let (_, message) = run(&mut alice, "!increaseinvensize").await;
    assert!(message.contains("expanded"), "{message}");
    let (_, message) = run(&mut alice, "!increaseinvensize").await;
    assert!(message.contains("already"), "{message}");
    drop(alice);
    drop(boris);
    server.await.unwrap();
}
