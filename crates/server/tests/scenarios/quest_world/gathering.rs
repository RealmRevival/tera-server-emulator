// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// The next frame, which must be a `P`. The node picked first may grow again before it.
async fn beside_growth<P: Packet>(client: &mut TestClient) -> P {
    loop {
        let frame = client.read().await;
        let read = field_u16(&frame, 2).unwrap();
        if read != opcode::S_SPAWN_COLLECTION {
            assert_eq!(read, P::OPCODE);
            return P::decode(&frame).unwrap();
        }
    }
}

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
            {"Id":1,"Kind":13,"Objectives":[{"CollectionId":402,"RequiredCount":2},
              {"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quest_collections.json"),
        r#"[{"TemplateId":402,"Locations":[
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
        beside_growth::<S_COLLECTION_PICKSTART>(&mut client).await;
        assert_eq!(
            beside_growth::<S_COLLECTION_PICKEND>(&mut client)
                .await
                .Type,
            3
        );
        assert_eq!(
            beside_growth::<S_DESPAWN_COLLECTION>(&mut client)
                .await
                .GameId,
            node.GameId
        );
        assert_eq!(
            beside_growth::<S_PLAYER_CHANGE_EXP>(&mut client)
                .await
                .GainedTotalExp,
            196
        );
        // A collection only counts: the quest's task stays, so it is updated, not resent.
        let update = beside_growth::<S_UPDATE_QUEST>(&mut client).await;
        assert_eq!((update.Id, update.DbId), (4013, 4013));
        let store = Store::open(&path).unwrap();
        assert_eq!(store.quest_journal(1).unwrap()[0].progress, progress);
        if progress == 1 {
            client.send(contact.clone()).await;
            // Nothing to deliver yet: the menu has no quest entry (and no Goodbye button).
            let menu = beside_growth::<S_DIALOG>(&mut client).await;
            assert!(menu.Buttons.is_empty());
        }
    }
    assert_eq!(
        beside_growth::<S_QUEST_VILLAGER_INFO>(&mut client)
            .await
            .Marker,
        19
    );
    client.send(contact).await;
    next_quest_snapshot(&mut client).await;
    assert_eq!(
        beside_growth::<S_QUEST_VILLAGER_INFO>(&mut client)
            .await
            .Marker,
        4
    );
    assert!(
        beside_growth::<S_DIALOG>(&mut client).await.Buttons[0]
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
            {"Id":1,"Kind":5,"NextId":2,"Objectives":[{"CollectionId":402,"RequiredCount":1,"ItemId":81251}],"GrantedItems":[{"ItemId":81251,"Amount":1}],
             "RestoredItems":[{"ItemId":81252,"Amount":1},{"ItemId":81255,"Amount":1}]},
            {"Id":2,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quest_collections.json"),
        r#"[{"TemplateId":402,"Locations":[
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
    // Nothing else follows, except the gathered node, which returns after three seconds.
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_RESPONSE_GAMESTAT_PONG => break,
            opcode::S_SPAWN_COLLECTION => {
                let back = S_SPAWN_COLLECTION::decode(&packet).unwrap();
                assert_eq!((back.X, back.Y), (first.X, first.Y));
            }
            other => panic!("{:?}", opcode::name(other)),
        }
    }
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

/// Gathering reaches 70 units and a work object 100, unless the object names its own distance.
#[tokio::test]
async fn interactions_start_only_within_their_authored_distance() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4015,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":4015,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":13,"Objectives":[{"CollectionId":42,"RequiredCount":1},
              {"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}]},
            {"QuestId":4016,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":3,"Objectives":[{"WorkObjectId":8101,"RequiredCount":1}]}]},
            {"QuestId":4017,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":3,"Objectives":[{"WorkObjectId":8102,"RequiredCount":1}]}]}]"#,
    )
    .unwrap();
    for id in [4016, 4017] {
        db.lock()
            .accept_quest(
                1,
                tera_database::QuestStart {
                    id,
                    step: 1,
                    target_count: 1,
                },
            )
            .unwrap();
    }
    std::fs::write(
        temp.path().join("quest_collections.json"),
        r#"[{"TemplateId":42,"Locations":[{"ZoneId":5,"X":16331,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("work_objects.json"),
        r#"[{"TemplateId":8101,"QuestId":4016,"FirstTask":1,"LastTask":1,"PrepareMs":60000,
             "Locations":[{"ZoneId":5,"X":16361,"Y":1253,"Z":-4410}]},
            {"TemplateId":8102,"QuestId":4017,"FirstTask":1,"LastTask":1,"PrepareMs":60000,
             "InteractionDistance":200.0,
             "Locations":[{"ZoneId":5,"X":16459,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let (mut node, mut works) = (None, std::collections::HashMap::new());
    while node.is_none() || works.len() < 2 {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            opcode::S_SPAWN_COLLECTION => {
                node = Some(S_SPAWN_COLLECTION::decode(&frame).unwrap().GameId);
            }
            opcode::S_SPAWN_WORKOBJECT => {
                let work = S_SPAWN_WORKOBJECT::decode(&frame).unwrap();
                works.insert(work.TemplateId, work.GameId);
            }
            _ => {}
        }
    }
    let pick = C_COLLECTION_PICKSTART {
        GameId: node.unwrap(),
    };
    let work = |template| C_PREPARE_WORKOBJECT {
        GameId: works[&template],
    };

    // 71 units from the node and 101 from the plain object, 199 from the one that allows 200.
    client.send(pick.clone()).await;
    client.send(work(8101)).await;
    client.send(work(8102)).await;
    loop {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            opcode::S_COLLECTION_PICKSTART => panic!("gathered from 71 units away"),
            opcode::S_PREPARE_WORKOBJECT => {
                let started = S_PREPARE_WORKOBJECT::decode(&frame).unwrap();
                assert_eq!(started.WorkObject, works[&8102]);
                break;
            }
            _ => {}
        }
    }

    // Walking ends the first work. One unit closer than before the others are in reach, and an
    // ordinary quest node takes six seconds.
    move_to(&mut client, 16300.0).await;
    move_to(&mut client, 16261.0).await;
    client.send(work(8101)).await;
    assert_eq!(
        client
            .receive_next::<S_PREPARE_WORKOBJECT>()
            .await
            .WorkObject,
        works[&8101]
    );
    client.send(pick).await;
    assert_eq!(
        client
            .receive_next::<S_COLLECTION_PICKSTART>()
            .await
            .Duration,
        6_000
    );
    server.abort();
}

/// The way up in the Imperial fortress serves no task; it opens for players on its mission.
#[tokio::test]
async fn a_door_opens_on_its_quest_and_leads_into_the_dungeon() {
    let temp = tempfile::tempdir().unwrap();
    let door = tera_assets::doors()
        .iter()
        .find(|door| door.template_id == 19106)
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":19110,"IsMission":true,"Tasks":[{"Id":1,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":5,"TemplateId":900}],"RequiredCount":1}]}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    for on_quest in [false, true] {
        let db = empty_inventory_fixture(&temp.path().join(format!("{on_quest}.db")));
        db.lock().save_location(1, door.zone, door.xyz, 0).unwrap();
        if on_quest {
            let quest = tera_database::QuestStart {
                id: door.quest,
                step: 1,
                target_count: 1,
            };
            db.lock().accept_quest(1, quest).unwrap();
        }
        let (address, server) = host_test_world(db, catalog.clone(), None, 1).await;
        let mut client = TestClient::connect(address, "first", 1).await;
        let work = client.receive_next::<S_SPAWN_WORKOBJECT>().await;
        assert_eq!(
            (work.TemplateId, work.Status),
            (19106, if on_quest { 2 } else { 0 })
        );
        if on_quest {
            client
                .send(C_PREPARE_WORKOBJECT {
                    GameId: work.GameId,
                })
                .await;
            let script = client.receive_next::<S_START_ACTION_SCRIPT>().await;
            assert_eq!(script.ScriptId, 40_000);
            // The player leaves when the script ends, longer than the client waits for a frame.
            tokio::time::sleep(Duration::from_millis(door.script_ms - 1_000)).await;
            assert_eq!(client.receive_next::<S_LOAD_TOPO>().await.Zone, 9821);
        }
        server.abort();
    }
}
