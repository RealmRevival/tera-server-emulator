// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn counted_gather_requires_two_collections_before_delivery() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4013,
                step: 1,
                target_count: 3,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":4013,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":13,"Objectives":[{"CollectionId":42,"RequiredCount":2},
              {"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quest_collections.json"),
        r#"[{"TemplateId":42,"Locations":[
            {"ZoneId":5,"X":16270,"Y":1253,"Z":-4410},
            {"ZoneId":5,"X":16280,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    let rules = temp.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"Guide","Template":{"HuntingZoneId":9,"TemplateId":93},
              "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let first = client.receive::<S_SPAWN_COLLECTION>().await;
    let second = client.receive::<S_SPAWN_COLLECTION>().await;
    let guide = client.receive::<S_SPAWN_NPC>().await;
    let contact = C_NPC_CONTACT {
        GameId: guide.GameId,
    };
    for (node, progress) in [(first, 1), (second, 2)] {
        client
            .send(C_COLLECTION_PICKSTART {
                GameId: node.GameId,
            })
            .await;
        client.expect(opcode::S_COLLECTION_PICKSTART).await;
        assert_eq!(client.receive::<S_COLLECTION_PICKEND>().await.Type, 3);
        assert_eq!(
            client.receive::<S_DESPAWN_COLLECTION>().await.GameId,
            node.GameId
        );
        assert_eq!(
            client.receive::<S_PLAYER_CHANGE_EXP>().await.GainedTotalExp,
            196
        );
        // A collection only counts: the quest's task stays, so it is updated, not resent.
        let update = client.receive::<S_UPDATE_QUEST>().await;
        assert_eq!((update.Id, update.DbId), (4013, 4013));
        let store = Store::open(&path).unwrap();
        assert_eq!(store.quest_journal(1).unwrap()[0].progress, progress);
        if progress == 1 {
            client.send(contact.clone()).await;
            // Nothing to deliver yet: the menu has no quest entry (and no Goodbye button).
            let menu = client.receive::<S_DIALOG>().await;
            assert!(menu.Buttons.is_empty());
        }
    }
    assert_eq!(client.receive::<S_QUEST_VILLAGER_INFO>().await.Marker, 19);
    client.send(contact).await;
    next_quest_snapshot(&mut client).await;
    assert_eq!(client.receive::<S_QUEST_VILLAGER_INFO>().await.Marker, 4);
    assert!(
        client.receive::<S_DIALOG>().await.Buttons[0]
            .Text
            .starts_with("Complete ")
    );
    assert_eq!(
        Store::open(&path).unwrap().quest_journal(1).unwrap()[0].step,
        0
    );
    server.abort();
}

#[tokio::test]
async fn moving_cancels_work_object_preparation() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4001,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
            "QuestId": 4001,
            "IsMission": true,
            "Tasks": [{
                "Id": 1,
                "Kind": 3,
                "Objectives": [{"WorkObjectId": 81809, "RequiredCount": 1}]
            }]
        }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("work_objects.json"),
        r#"[{
            "TemplateId": 81809,
            "QuestId": 4001,
            "FirstTask": 1,
            "LastTask": 1,
            "DespawnAfterWork": false,
            "PrepareMs": 10000,
            "SocialMotionId": 78,
            "Locations": [{"ZoneId": 5, "X": 16270.0, "Y": 1253.0, "Z": -4410.0}]
        }]"#,
    )
    .unwrap();

    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let work = client.receive::<S_SPAWN_WORKOBJECT>().await;
    client.expect(opcode::S_SET_WORKOBJECT).await;
    client
        .send(C_PREPARE_WORKOBJECT {
            GameId: work.GameId,
        })
        .await;
    let busy = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!(busy.State, 1);
    client.expect(opcode::S_PREPARE_WORKOBJECT).await;
    client.expect(opcode::S_SOCIAL).await;

    // The client reports the start of a walk from the current spot toward a distant
    // destination; that alone interrupts the 10 s preparation.
    client
        .send(C_PLAYER_LOCATION {
            X: 16262.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16420.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    let done = client.receive::<S_PREPARE_DONE_WORKOBJECT>().await;
    assert!(!done.Success);
    let ready = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!((ready.GameId, ready.State), (work.GameId, 2));
    client.expect(opcode::S_SOCIAL_CANCEL).await;

    drop(client);
    server.await.unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.quest_journal(1).unwrap()[0].step, 1);
}

#[tokio::test]
async fn quest_collections_keep_remaining_nodes_after_gathering() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":4014,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":5,"NextId":2,"Objectives":[{"CollectionId":43,"RequiredCount":1,"ItemId":81251}],"GrantedItems":[{"ItemId":81251,"Amount":1}],
             "RestoredItems":[{"ItemId":81252,"Amount":1},{"ItemId":81255,"Amount":1}]},
            {"Id":2,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quest_collections.json"),
        r#"[{"TemplateId":43,"Locations":[
            {"ZoneId":5,"X":16270,"Y":1253,"Z":-4410},
            {"ZoneId":5,"X":16280,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;

    // Without the quest the grass is visible but cannot be gathered.
    let mut client = TestClient::connect(address, "first", 1).await;
    let first = client.receive::<S_SPAWN_COLLECTION>().await;
    let second = client.receive::<S_SPAWN_COLLECTION>().await;
    client
        .send(C_COLLECTION_PICKSTART {
            GameId: first.GameId,
        })
        .await;
    assert!(
        tokio::time::timeout(
            Duration::from_millis(300),
            client.receive_next::<S_COLLECTION_PICKSTART>()
        )
        .await
        .is_err()
    );
    drop(client);

    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4014,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    let mut client = TestClient::connect(address, "first", 1).await;
    let first = client.receive::<S_SPAWN_COLLECTION>().await;
    let remaining = client.receive::<S_SPAWN_COLLECTION>().await;
    assert_ne!(remaining.GameId, second.GameId);
    client
        .send(C_COLLECTION_PICKSTART {
            GameId: first.GameId,
        })
        .await;
    client.expect(opcode::S_COLLECTION_PICKSTART).await;
    assert_eq!(client.receive::<S_COLLECTION_PICKEND>().await.Type, 3);
    let harvested = client.receive::<S_DESPAWN_COLLECTION>().await;
    assert_eq!(harvested.GameId, first.GameId);
    assert!(harvested.Collected);
    assert_eq!(
        client.receive::<S_PLAYER_CHANGE_EXP>().await.GainedTotalExp,
        196
    );
    let finished = client.receive::<S_UPDATE_QUEST>().await;
    assert!(finished.StepCompleted);
    assert_eq!(
        (
            finished.Id,
            finished.Goals[0].Count,
            finished.CollectionCount
        ),
        (4014, 1, 1)
    );
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (81251, 1));
    let info = client.receive::<S_QUEST_INFO>().await;
    assert_eq!((info.Quests[0].Id, info.Quests[0].Step), (4014, 2));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Items.len(), 1);
    assert_eq!((bag.Items[0].Id, bag.Items[0].Amount), (81251, 1));
    assert!(!bag.Items[0].Damaged);
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let changed = client.receive::<S_INVEN_CHANGEDSLOT>().await;
    assert_eq!(changed.Slots.len(), 1);
    assert_eq!(changed.Slots[0].Slot, bag.Items[0].Slot as i32);
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    client
        .send(C_COLLECTION_PICKSTART {
            GameId: remaining.GameId,
        })
        .await;
    assert!(
        tokio::time::timeout(
            Duration::from_millis(300),
            client.receive_next::<S_COLLECTION_PICKSTART>()
        )
        .await
        .is_err()
    );
    server.abort();
}

#[tokio::test]
async fn persistent_work_objects_are_visible_before_their_quest() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.path().join("work_objects.json"),
        r#"[{"TemplateId":81809,"QuestId":59901,"FirstTask":2,"LastTask":2,"DespawnAfterWork":false,"PrepareMs":100,
             "Locations":[{"ZoneId":5,"X":16290,"Y":1253,"Z":-4410}]},
            {"TemplateId":81810,"QuestId":59901,"FirstTask":2,"LastTask":2,"PrepareMs":100,
             "Locations":[{"ZoneId":5,"X":16295,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // Tiaran's Root stays in the world without interaction; the object that despawns after its
    // work keeps following the task window and is not sent.
    let root = client.receive::<S_SPAWN_WORKOBJECT>().await;
    assert_eq!((root.TemplateId, root.Status), (81809, 0));
    assert_eq!(client.receive::<S_SET_WORKOBJECT>().await.State, 0);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(300),
            client.receive_next::<S_SPAWN_WORKOBJECT>()
        )
        .await
        .is_err()
    );
    server.abort();
}
