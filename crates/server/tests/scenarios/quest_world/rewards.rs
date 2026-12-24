// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn emun_document_opens_owned_letter_again_without_double_credit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59909,
                step: 2,
                target_count: 1,
            },
        )
        .unwrap();
    rusqlite::Connection::open(&path).unwrap().execute_batch("INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount) VALUES (101,1,81257,0,0,1);").unwrap();
    for (file, data) in [
        (
            "item_use.json",
            r#"[{"TemplateId":81257,"Category":"document","CombatItemType":"DOCUMENT"}]"#,
        ),
        (
            "villager_dialogues.json",
            r#"[{"HuntingZoneId":0,"TemplateId":81257,"TextId":1,"CloseButton":"Close Emun's Letter."}]"#,
        ),
        (
            "quests.json",
            r#"[{"QuestId":59909,"IsMission":true,"Tasks":[{"Id":2,"NextId":3,"Kind":6,"Objectives":[{"ItemId":81257,"RequiredCount":1}]},{"Id":3,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":101}],"RequiredCount":1}]}]}]"#,
        ),
    ] {
        put(&temp, file, data);
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let request = |key| C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: 81257,
        DbId: key,
        ..Default::default()
    };
    client.send(request(999)).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
    for _ in 0..2 {
        client.send(request(101)).await;
        let page = client.receive_next::<S_DIALOG>().await;
        // The client takes the title from the item in `Key1`: no speaker, and the item type.
        assert_eq!((page.GameId, page.Type, page.Key1), (0, 4, 81257));
        assert_eq!((page.Key2, page.TextId), (0, 1));
        let buttons: Vec<_> = page.Buttons.iter().map(|it| it.Text.as_str()).collect();
        assert_eq!(buttons, ["Close Emun's Letter."]);
        client
            .send(C_DIALOG {
                Id: page.Id,
                Index: 1,
                ..Default::default()
            })
            .await;
        client.receive_next::<S_DIALOG_CLOSE>().await;
    }
    assert!(
        db.lock()
            .quest_journal(1)
            .unwrap()
            .iter()
            .any(|r| r.id == 59909 && r.step == 3)
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn tutorial_contacts_give_doll_and_sewing_kit_before_sticky_grass() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59902,
                step: 4,
                target_count: 1,
            },
        )
        .unwrap();
    put(
        &dir,
        "quests.json",
        r#"[{"QuestId":59902,"IsMission":true,"Tasks":[
        {"Id":4,"NextId":5,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":201}],"RequiredCount":1}],"GrantedItems":[{"ItemId":81255,"Amount":1}]},
        {"Id":5,"NextId":6,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":119}],"RequiredCount":1}],"GrantedItems":[{"ItemId":81252,"Amount":1}]},
        {"Id":6,"NextId":7,"Kind":5,"Objectives":[{"CollectionId":402,"RequiredCount":1,"ItemId":81251}],"GrantedItems":[{"ItemId":81251,"Amount":1}],
         "RestoredItems":[{"ItemId":81252,"Amount":1},{"ItemId":81255,"Amount":1}]},
        {"Id":7,"Kind":6,"Objectives":[{"ItemId":81252,"RequiredCount":1}]}
    ]}]"#,
    );
    put(
        &dir,
        "quest_collections.json",
        r#"[{"TemplateId":402,"Locations":[{"ZoneId":5,"X":16270,"Y":1253,"Z":-4410}]}]"#,
    );
    let rules = dir.path().join("gameplay.json");
    std::fs::write(&rules,r#"{"QuestActors":[
        {"Name":"Zo-Zo","Template":{"HuntingZoneId":599,"TemplateId":201},"Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350},
        {"Name":"Helper","Template":{"HuntingZoneId":599,"TemplateId":119},"Position":{"ZoneId":5,"X":16280,"Y":1253,"Z":-4410},"Radius":350}
    ]}"#).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let grass = client.receive_next::<S_SPAWN_COLLECTION>().await;
    let actors = [
        client.receive_next::<S_SPAWN_NPC>().await,
        client.receive_next::<S_SPAWN_NPC>().await,
    ];
    for (npc, item, slots) in [(201, 81255, 1), (119, 81252, 2)] {
        let actor = actors.iter().find(|a| a.TemplateId == npc).unwrap();
        client
            .send(C_NPC_CONTACT {
                GameId: actor.GameId,
            })
            .await;
        let popup = client.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
        assert_eq!((popup.Item, popup.Amount), (item, 1));
        let bag = client.receive_next::<S_ITEMLIST>().await;
        assert_eq!(bag.Items.len(), slots);
        assert!(
            bag.Items
                .iter()
                .any(|entry| entry.Id == item && entry.Amount == 1)
        );
        client.receive_next::<S_DIALOG>().await;
    }
    client
        .send(C_COLLECTION_PICKSTART {
            GameId: grass.GameId,
        })
        .await;
    let popup = client.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (81251, 1));
    let info = client.receive::<S_QUEST_INFO>().await;
    assert_eq!(info.Quests[0].Step, 7);
    let mut items = db
        .lock()
        .items(1, Container::Inventory)
        .unwrap()
        .into_iter()
        .map(|item| (item.template, item.amount))
        .collect::<Vec<_>>();
    items.sort_unstable();
    assert_eq!(items, [(81251, 1), (81252, 1), (81255, 1)]);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn intermediate_talk_previews_and_pays_only_its_own_reward_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let before = db.lock().money(1).unwrap();
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4016,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    put(
        &dir,
        "quests.json",
        r#"[{"QuestId":4016,"IsMission":true,
        "Rewards":[{"Exp":198,"Money":19}],"Tasks":[
        {"Id":1,"NextId":2,"Kind":1,"DialogTextId":1,"RewardGroup":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]},
        {"Id":2,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1}]}
    ]}]"#,
    );
    let rules = dir.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"Guide","Template":{"HuntingZoneId":9,"TemplateId":93},
        "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let actor = client.receive_next::<S_SPAWN_NPC>().await;
    client
        .send(C_NPC_CONTACT {
            GameId: actor.GameId,
        })
        .await;
    let pick = |dialog: &S_DIALOG| C_DIALOG {
        Id: dialog.Id,
        Index: dialog.Buttons[0].Index,
        ..Default::default()
    };
    let menu = client.receive_next::<S_DIALOG>().await;
    client.send(pick(&menu)).await;
    let story = client.receive::<S_DIALOG>().await;
    let reward = &story.QuestRewards[0];
    assert_eq!((reward.Money, reward.Exp), (19, 198));
    assert_eq!(db.lock().money(1).unwrap(), before);
    client.send(pick(&story)).await;
    let money = client.receive_next::<S_SYSTEM_REWARD_MESSAGE>().await;
    let xp = client.receive::<S_SYSTEM_REWARD_MESSAGE>().await;
    assert_eq!((money.Rewards[0].Amount, xp.Rewards[0].Amount), (19, 198));
    // The bag follows the journal that explains its change.
    let bag = client.receive_next::<S_ITEMLIST>().await;
    assert_eq!(bag.Money, before + 19);
    client.receive_next::<S_DIALOG_CLOSE>().await;
    client.send(pick(&story)).await;
    client
        .send(C_NPC_CONTACT {
            GameId: actor.GameId,
        })
        .await;
    client.receive::<S_DIALOG>().await;
    drop(client);
    server.await.unwrap();
    assert_eq!(db.lock().money(1).unwrap(), before + 19);
}

#[tokio::test]
async fn turn_in_names_a_full_bag_and_pays_once_there_is_room() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let start = tera_database::QuestStart {
        id: 302,
        step: 1,
        target_count: 1,
    };
    db.lock().accept_quest(1, start).unwrap();
    // The last task is done: only the turn-in is left.
    db.lock()
        .record_objectives(1, 302, 1, &[(0, 1)], &Default::default())
        .unwrap()
        .unwrap();
    // Two copies of an item that does not stack.
    put(
        &dir,
        "quests.json",
        r#"[{"QuestId":302,"IsMission":true,
        "Rewards":[{"Exp":0,"Money":7,"Items":[{"ItemId":20341,"Amount":2}]}],"Tasks":[
        {"Id":1,"Kind":1,"RewardGroup":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}
    ]}]"#,
    );
    put(
        &dir,
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},"max_stacks":{"1":100}}"#,
    );
    let rules = dir.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"Guide","Template":{"HuntingZoneId":9,"TemplateId":93},
        "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let slots = db.lock().container_slots(1, Container::Inventory).unwrap();
    let stock: Vec<_> = (1..slots).map(|slot| (100 + slot, 1)).collect();
    db.lock().exchange(1, &stock, 0).unwrap().unwrap();
    let before = db.lock().money(1).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let actor = client.receive_next::<S_SPAWN_NPC>().await.GameId;

    // One free slot is not enough.
    turn_in(&mut client, actor).await;
    let full = tera_protocol::sysmsg::id("SMT_INVEN_FULL").unwrap();
    assert_eq!(
        client.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        format!("@{full}")
    );
    assert_eq!(db.lock().money(1).unwrap(), before);
    assert!(!db.lock().quest_journal(1).unwrap()[0].completed);
    // The menu opens again and still offers the turn-in.
    client.receive::<S_DIALOG>().await;

    db.lock().exchange(1, &[(101, -1)], 0).unwrap().unwrap();
    turn_in(&mut client, actor).await;
    assert_eq!(client.receive_next::<S_DELETE_QUEST>().await.Id, 302);
    let bag = client.receive_next::<S_ITEMLIST>().await;
    let paid = bag.Items.iter().filter(|item| item.Id == 20341);
    assert_eq!(paid.map(|item| item.Amount).collect::<Vec<_>>(), [1, 1]);
    assert_eq!(bag.Money, before + 7);
    drop(client);
    server.await.unwrap();
}

/// Chama `203:1013` comes with the end of 301, and the reward is what ends it.
#[tokio::test]
async fn whoever_takes_a_quest_waits_until_its_reward_finds_room() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let start = tera_database::QuestStart {
        id: 301,
        step: 1,
        target_count: 1,
    };
    db.lock().accept_quest(1, start).unwrap();
    // The last task is done: only the turn-in is left.
    db.lock()
        .record_objectives(1, 301, 1, &[(0, 1)], &Default::default())
        .unwrap()
        .unwrap();
    put(
        &dir,
        "quests.json",
        r#"[{"QuestId":301,"IsMission":true,
        "Rewards":[{"Exp":0,"Money":7,"Items":[{"ItemId":20341,"Amount":2}]}],"Tasks":[
        {"Id":1,"Kind":1,"RewardGroup":1,"Objectives":[{"Targets":[{"HuntingZoneId":203,"TemplateId":1013}],"RequiredCount":1}]}
    ]}]"#,
    );
    put(
        &dir,
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},"max_stacks":{"1":100}}"#,
    );
    put(
        &dir,
        "npcs.tsv",
        "header\n203\t1013\t500183\t40\t1000\t1.0\t1\tChama\n",
    );
    put(
        &dir,
        "spawns.tsv",
        "header\n5\t203\t1013\t16260\t1253\t-4410\n",
    );
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let slots = db.lock().container_slots(1, Container::Inventory).unwrap();
    let stock: Vec<_> = (0..slots).map(|slot| (100 + slot, 1)).collect();
    db.lock().exchange(1, &stock, 0).unwrap().unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 2).await;
    let full = tera_protocol::sysmsg::id("SMT_INVEN_FULL").unwrap();

    let mut client = TestClient::connect(address, "first", 1).await;
    let actor = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    turn_in(&mut client, actor).await;
    let refused = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refused, format!("@{full}"));
    let left = client.frames_so_far().await;
    let gone = |frame: &Vec<u8>| field_u16(frame, 2).unwrap() == opcode::S_DESPAWN_NPC;
    assert!(!left.iter().any(gone), "Chama went away with the reward");
    drop(client);

    // He is there after a new login as well, and pays once there is room.
    let mut client = TestClient::connect(address, "first", 1).await;
    let actor = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    db.lock()
        .exchange(1, &[(101, -1), (102, -1)], 0)
        .unwrap()
        .unwrap();
    turn_in(&mut client, actor).await;
    assert_eq!(client.receive_next::<S_DELETE_QUEST>().await.Id, 301);
    assert!(db.lock().quest_journal(1).unwrap()[0].completed);
    drop(client);
    server.await.unwrap();
}

/// Task 7 of 706 asks for five goods and lists 100 of the tool and of the material they are made
/// of. The player has one tool left and no material.
#[tokio::test]
async fn a_delivery_does_not_ask_for_what_its_goods_were_made_of() {
    const GOODS: u32 = 5026;
    const TOOL: u32 = 5025;
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let start = tera_database::QuestStart {
        id: 706,
        step: 7,
        target_count: 1,
    };
    db.lock().accept_quest(1, start).unwrap();
    std::fs::write(
        dir.path().join("quests.json"),
        r#"[{"QuestId":706,"IsMission":false,"Tasks":[
        {"Id":7,"NextId":8,"Kind":7,"DialogTextId":3,"CompleteButton":"Okay.","Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":5,"ItemId":5026}],
            "ConsumedItems":[{"ItemId":5026,"Amount":5},{"ItemId":5025,"Amount":100},{"ItemId":5024,"Amount":100}]},
        {"Id":8,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1}]}
    ]}]"#,
    )
    .unwrap();
    let rules = dir.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"Padraig","Template":{"HuntingZoneId":9,"TemplateId":93},
        "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let actor = client.receive_next::<S_SPAWN_NPC>().await.GameId;

    // Four goods are not enough, five are.
    for (goods, step) in [(4, 7), (1, 8)] {
        let given = [(GOODS, goods), (TOOL, 1)];
        db.lock().exchange(1, &given, 0).unwrap().unwrap();
        client.send(C_NPC_CONTACT { GameId: actor }).await;
        // The menu, then what Padraig says.
        for _ in 0..2 {
            let frames = client.frames_so_far().await;
            let is_page = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == opcode::S_DIALOG;
            let page = S_DIALOG::decode(frames.iter().rfind(is_page).unwrap()).unwrap();
            client
                .send(C_DIALOG {
                    Id: page.Id,
                    Index: page.Buttons[0].Index,
                    ..Default::default()
                })
                .await;
        }
        let frames = client.frames_so_far().await;
        assert_eq!(db.lock().quest_journal(1).unwrap()[0].step, step);
        // Whoever brings too little hears so.
        let quest = [("QuestName", "@quest:706001")];
        let refusal = tera_protocol::sysmsg::format("SMT_FAILED_QUEST_COMPENSATION", &quest);
        let told: Vec<S_SYSTEM_MESSAGE> = all(&frames);
        let refused = told.iter().any(|told| told.Message == refusal);
        assert_eq!(refused, step == 7, "{told:?}");
    }
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    assert!(
        !bag.iter()
            .any(|item| [GOODS, TOOL].contains(&item.template))
    );
    drop(client);
    server.await.unwrap();
}

/// Talks to `actor` and presses the first button of each page until the quest is handed in.
async fn turn_in(client: &mut TestClient, actor: u64) {
    client.send(C_NPC_CONTACT { GameId: actor }).await;
    let page = client.receive_next::<S_DIALOG>().await;
    client
        .send(C_DIALOG {
            Id: page.Id,
            Index: page.Buttons[0].Index,
            ..Default::default()
        })
        .await;
}
