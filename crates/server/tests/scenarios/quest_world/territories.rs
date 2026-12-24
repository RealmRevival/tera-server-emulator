// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn reaching_movie_task_plays_it_and_recovers_the_quest_starting_item() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59912,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    put(
        &temp,
        "quests.json",
        r#"[{
        "QuestId":59912,"IsMission":true,"StartingItems":[{"ItemId":81258,"Amount":1}],
        "Tasks":[{"Id":1,"NextId":2,"Kind":8,"Objectives":[{"TerritoryId":8,"RequiredCount":1}],
          "Area":{"ZoneId":5,"TerritoryId":8,"MinZ":-4500,"MaxZ":-4300,
          "Fence":[{"X":16400,"Y":1200},{"X":16600,"Y":1200},{"X":16600,"Y":1300},{"X":16400,"Y":1300}]}},
         {"Id":2,"NextId":3,"Kind":9,"MovieId":3003},
         {"Id":3,"Kind":6,"Objectives":[{"ItemId":81258,"RequiredCount":1}]}]
    }]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    move_to(&mut client, 16500.0).await;
    assert_eq!(client.receive_next::<S_PLAY_MOVIE>().await.Movie, 3003);
    client
        .send(C_END_MOVIE {
            Movie: 3003,
            ..Default::default()
        })
        .await;
    let recovered = client.receive_next::<S_ITEMLIST>().await;
    assert_eq!(
        (recovered.Items[0].Id, recovered.Items[0].Amount),
        (81258, 1)
    );
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let changed = client.receive::<S_INVEN_CHANGEDSLOT>().await;
    assert_eq!(changed.Pocket, 0);
    assert_eq!(changed.Slots, [ChangedSlot { Slot: 0 }]);
    client
        .send(C_END_MOVIE {
            Movie: 3003,
            ..Default::default()
        })
        .await;
    ping(&mut client).await;
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!((bag[0].template, bag[0].amount), (81258, 1));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn territory_quests_start_on_entry_and_credit_only_new_crossings() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let area = |territory, x1, x2| {
        format!(
            r#"{{
        "ZoneId":5,"TerritoryId":{territory},"MinZ":-4450,"MaxZ":-4350,
        "Fence":[{{"X":{x1},"Y":1200}},{{"X":{x1},"Y":1300}},{{"X":{x2},"Y":1300}},{{"X":{x2},"Y":1200}}]
    }}"#
        )
    };
    let start = area(1, 16200, 16300);
    let first = area(2, 16400, 16600);
    let last = area(3, 16700, 16900);
    let quests = format!(
        r#"[{{
        "QuestId": 1001, "IsMission": true, "StartArea": {start}, "AutoComplete": true,
        "Tasks": [
            {{"Id":1,"NextId":2,"Kind":8,"Objectives":[{{"TerritoryId":2,"RequiredCount":2}}],
              "Area":{first},"GrantedItems":[{{"ItemId":500,"Amount":2}}]}},
            {{"Id":2,"Kind":8,"Objectives":[{{"TerritoryId":3,"RequiredCount":1}}],"Area":{last},
              "ConsumedItems":[{{"ItemId":500,"Amount":1}}],"GrantedItems":[{{"ItemId":501,"Amount":1}}]}}
        ]
    }}, {{
        "QuestId":1002,"IsMission":true,"RequiredQuestId":1001,"StartArea":{start},
        "Tasks":[{{"Id":1,"Kind":8,"Objectives":[{{"TerritoryId":1,"RequiredCount":1}}],"Area":{start}}}]
    }}, {{
        "QuestId":1003,"IsMission":false,"RequiresExplicitStart":true,"StartArea":{start},
        "Tasks":[{{"Id":1,"Kind":8,"Objectives":[{{"TerritoryId":1,"RequiredCount":1}}],"Area":{start}}}]
    }}]"#
    );
    put(&temp, "quests.json", quests);
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(client.journal.Quests.len(), 1);
    assert_eq!(client.journal.Quests[0].Id, 1001);
    assert_eq!(client.journal.Quests[0].Goals[0].Count, 0);

    move_to(&mut client, 16500.0).await;
    // The first crossing only counts.
    let update = client.receive_next::<S_UPDATE_QUEST>().await;
    assert_eq!((update.Id, update.Goals[0].Count), (1001, 1));
    move_to(&mut client, 16540.0).await;
    ping(&mut client).await;
    move_to(&mut client, 16260.0).await;
    move_to(&mut client, 16500.0).await;
    let row = next_quest_snapshot(&mut client).await.Quests.remove(0);
    assert_eq!((row.Step, row.Goals[0].Count), (2, 0));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let reward = client.receive::<S_ITEMLIST>().await.Items.remove(0);
    assert_eq!((reward.Id, reward.Amount), (500, 2));
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client
        .write(frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap())
        .await;
    client.expect(opcode::S_PREPARE_RETURN_TO_LOBBY).await;
    client.expect(opcode::S_RETURN_TO_LOBBY).await;
    drop(client);

    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(client.journal.Quests[0].Step, 2);
    move_to(&mut client, 16800.0).await;
    // The mission completes on its own: it leaves the tracker and joins the mission list.
    assert_eq!(client.receive_next::<S_DELETE_QUEST>().await.Id, 1001);
    assert_eq!(
        client.receive::<S_COMPLETED_MISSION_INFO>().await.Missions[0].QuestId,
        1001
    );
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(
        bag.Items
            .iter()
            .map(|item| (item.Id, item.Amount))
            .collect::<Vec<_>>(),
        [(500, 1), (501, 1)]
    );
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    move_to(&mut client, 16260.0).await;
    let follow_up = next_quest_snapshot(&mut client).await.Quests.remove(0);
    assert_eq!((follow_up.Id, follow_up.Goals[0].Count), (1002, 1));
    move_to(&mut client, 16800.0).await;
    ping(&mut client).await;
    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let journal = store.quest_journal(1).unwrap();
    assert_eq!(journal.len(), 2);
    assert_eq!((journal[0].step, journal[0].target_count), (0, 1));
    assert!(journal[0].completed);
    assert_eq!(
        (journal[1].id, journal[1].step, journal[1].completed),
        (1002, 0, false)
    );
    assert_eq!(store.quest_completion_times(1).unwrap().len(), 1);
    assert_eq!(store.items(1, Container::Inventory).unwrap()[0].amount, 1);
}

#[tokio::test]
async fn single_entry_territory_task_advances_when_already_inside() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let area = r#"{
        "ZoneId":5,"TerritoryId":59900659,"MinZ":-4450,"MaxZ":-4350,
        "Fence":[{"X":16100,"Y":1100},{"X":16100,"Y":1400},{"X":16400,"Y":1400},{"X":16400,"Y":1100}]
    }"#;
    let quests = format!(
        r#"[{{
        "QuestId": 59912, "IsMission": true,
        "Tasks": [
            {{"Id":1,"NextId":2,"Kind":8,"Objectives":[{{"TerritoryId":59900659,"RequiredCount":1}}],"Area":{area}}},
            {{"Id":2,"Kind":1,"Objectives":[{{"Targets":[{{"HuntingZoneId":599,"TemplateId":148}}],"RequiredCount":1}}]}}
        ]
    }}]"#
    );
    put(&temp, "quests.json", quests);
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    // Character connects at (16250, 1250, -4400) before the territory task is active,
    // then becomes active on step 1 while already inside territory 59900659.
    // The quest starts through the server (a GM start), which owns the store: writes of
    // other connections would not reach its cached journal.
    let mut client = TestClient::connect(address, "first", 1).await;
    client
        .send(C_CHAT {
            Message: "/@start_quest 59912".into(),
            Channel: 0,
        })
        .await;
    loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).ok() == Some(opcode::S_CHAT) {
            break;
        }
    }
    // Moving while already inside territory 59900659 advances step 1 -> 2 without leaving first.
    move_to(&mut client, 16270.0).await;
    let row = next_quest_snapshot(&mut client).await.Quests.remove(0);
    assert_eq!((row.Id, row.Step), (59912, 2));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn an_escort_follows_the_player_and_ends_in_its_goal_territory() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 7001,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    put(
        &temp,
        "npcs.tsv",
        "header
5	900	77	1	100	1	1	Serabi	0	0	0	0	0	0	0	0	0	0	0	0	[]
",
    );
    put(
        &temp,
        "quests.json",
        r#"[{
        "QuestId":7001,"IsMission":true,"AutoComplete":true,
        "Tasks":[{"Id":1,"Kind":22,"Objectives":[{"Targets":[{"HuntingZoneId":5,"TemplateId":900}],
            "TerritoryId":8,"RequiredCount":1}],
          "Area":{"ZoneId":5,"TerritoryId":8,"MinZ":-4500,"MaxZ":-4300,
          "Fence":[{"X":16400,"Y":1200},{"X":16600,"Y":1200},{"X":16600,"Y":1300},{"X":16400,"Y":1300}]}}]
    }]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    move_to(&mut client, 16300.0).await;
    let escort = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!(escort.TemplateId, 900);
    // The escorted NPC catches up with the player.
    loop {
        let step = client.receive_next::<S_NPC_LOCATION>().await;
        if step.GameId == escort.GameId && (step.DestX - 16300.0).abs() < 150.0 {
            break;
        }
    }
    move_to(&mut client, 16450.0).await;
    // The mission completes, and the escort leaves with it.
    assert_eq!(client.receive_next::<S_DELETE_QUEST>().await.Id, 7001);
    let gone = client.receive_next::<S_DESPAWN_NPC>().await;
    assert_eq!(gone.GameId, escort.GameId);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn an_escort_returns_after_a_map_change_without_getting_its_time_back() {
    const LIMIT: Duration = Duration::from_secs(12);
    /// How long the player walks before the map change.
    const WALK: Duration = Duration::from_secs(4);
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let quest = tera_database::QuestStart {
        id: 7001,
        step: 1,
        target_count: 1,
    };
    db.lock().accept_quest(1, quest).unwrap();
    put(
        &temp,
        "npcs.tsv",
        "header\n5\t900\t77\t1\t100\t1\t1\tSerabi\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t[]\n",
    );
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":7001,"IsMission":true,"Tasks":[{"Id":1,"Kind":22,"TimeLimitS":12,
            "Objectives":[{"Targets":[{"HuntingZoneId":5,"TemplateId":900}],
            "TerritoryId":8,"RequiredCount":1}]}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let started = tokio::time::Instant::now();
    let escort = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!(escort.TemplateId, 900);

    tokio::time::sleep(WALK).await;
    client
        .send(C_ADD_TELEPORT_TO_POS_LIST {
            Name: "Here".into(),
        })
        .await;
    client.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
    client.send(C_TELEPORT_TO_POS::default()).await;
    client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let back = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!(back.TemplateId, 900);
    assert_ne!(back.GameId, escort.GameId);
    // It comes with the new map, not with the restart at the end of the limit.
    assert!(started.elapsed() < LIMIT - Duration::from_millis(500));

    // The limit still counts from the first start.
    let quest = [("QuestName", "@quest:7001001")];
    assert_eq!(
        client.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        tera_protocol::sysmsg::format("SMT_FAILED_QUEST", &quest)
    );
    let elapsed = started.elapsed();
    assert!(elapsed < LIMIT + WALK, "{elapsed:?}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_defence_completes_when_its_time_runs_out() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 7002,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":7002,"IsMission":true,"AutoComplete":true,
        "Tasks":[{"Id":1,"Kind":24,"TimeLimitS":1,
            "Objectives":[{"Targets":[{"HuntingZoneId":5,"TemplateId":901}],"RequiredCount":1}]}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let started = tokio::time::Instant::now();
    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(client.receive_next::<S_DELETE_QUEST>().await.Id, 7002);
    assert!(started.elapsed() >= Duration::from_secs(1));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_timed_task_loses_its_progress_when_the_time_runs_out() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let hunt = tera_database::QuestStart {
        id: 7001,
        step: 1,
        target_count: 5,
    };
    let transition = tera_database::QuestTransition {
        next_step: 0,
        next_target_count: 0,
        complete: false,
        effects: tera_database::QuestEffects::default(),
    };
    {
        let mut store = db.lock();
        store.accept_quest(1, hunt).unwrap();
        store
            .record_objectives(1, 7001, 1, &[(0, 5)], &transition)
            .unwrap()
            .unwrap();
    }
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":7001,"IsMission":true,"Tasks":[{"Id":1,"Kind":2,"TimeLimitS":2,
            "Objectives":[{"Targets":[{"HuntingZoneId":5,"TemplateId":900}],"RequiredCount":5}]}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // The client shows the time that is left.
    let timer = client.receive_next::<S_CONTENTS_TIMER>().await;
    assert_eq!((timer.Shown, timer.Total, timer.Direction), (true, 2, 2));
    assert_eq!(db.lock().quest_journal(1).unwrap()[0].progress, 1);

    let again = client.receive_next::<S_CONTENTS_TIMER>().await;
    assert_eq!((again.Shown, again.Total, again.Seconds), (true, 2, 2));
    let quest = [("QuestName", "@quest:7001001")];
    assert_eq!(
        client.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        tera_protocol::sysmsg::format("SMT_FAILED_QUEST", &quest)
    );
    let row = next_quest_snapshot(&mut client).await.Quests.remove(0);
    assert_eq!((row.Id, row.Step, row.Goals[0].Count), (7001, 1, 0));
    assert_eq!(db.lock().quest_journal(1).unwrap()[0].progress, 0);
    drop(client);
    server.await.unwrap();
}
