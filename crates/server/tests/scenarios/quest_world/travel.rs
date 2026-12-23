// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn work_object_advances_into_movie_and_atomic_quest_teleport() {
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
            "AutoComplete": true,
            "Tasks": [
                {
                    "Id": 1,
                    "NextId": 2,
                    "Kind": 3,
                    "Objectives": [{"WorkObjectId": 81809, "RequiredCount": 1}]
                },
                {
                    "Id": 2,
                    "NextId": 3,
                    "Kind": 9,
                    "MovieId": 3002
                },
                {
                    "Id": 3,
                    "Kind": 10,
                    "Destination": {"ZoneId": 9827, "X": 100.0, "Y": 200.0, "Z": 300.0},
                    "ArrivalHeading": 1200
                }
            ]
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
            "PrepareMs": 120,
            "SocialMotionId": 78,
            "StartScriptId": 101,
            "EndScriptId": 102,
            "GrantItems": [{"ItemId": 500, "Amount": 1}],
            "Locations": [{"ZoneId": 5, "X": 16270.0, "Y": 1253.0, "Z": -4410.0}]
        }]"#,
    )
    .unwrap();

    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Work object spawns on world entry.
    let work = client.receive::<S_SPAWN_WORKOBJECT>().await;
    assert_eq!(work.TemplateId, 81809);
    let ready = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!(
        (ready.GameId, ready.State, work.Status),
        (work.GameId, 2, 2)
    );

    // Prepare work object.
    client
        .send(C_PREPARE_WORKOBJECT {
            GameId: work.GameId,
        })
        .await;
    let busy = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!((busy.GameId, busy.State), (work.GameId, 1));
    client.expect(opcode::S_PREPARE_WORKOBJECT).await;
    let start_script = client.receive::<S_START_ACTION_SCRIPT>().await;
    assert_eq!(start_script.ScriptId, 101);
    let social = client.receive::<S_SOCIAL>().await;
    assert_eq!(social.Animation, 78);

    // After 120ms: done, social cancel, end script, inventory grant, journal refresh,
    // play movie 3002 and disable the used object while keeping its model.
    let done = client.receive::<S_PREPARE_DONE_WORKOBJECT>().await;
    assert!(done.Success);
    client.expect(opcode::S_SOCIAL_CANCEL).await;
    let end_script = client.receive::<S_START_ACTION_SCRIPT>().await;
    assert_eq!(end_script.ScriptId, 102);
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!(popup.Item, 500);
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Items[0].Id, 500);
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    assert!(
        !client
            .receive::<S_INVEN_CHANGEDSLOT>()
            .await
            .Slots
            .is_empty()
    );
    let after_work = next_quest_snapshot(&mut client).await;
    assert_eq!(after_work.Quests[0].Step, 2);
    let movie = client.receive::<S_PLAY_MOVIE>().await;
    assert_eq!(movie.Movie, 3002);
    let inactive = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!((inactive.GameId, inactive.State), (work.GameId, 0));
    client
        .send(C_PREPARE_WORKOBJECT {
            GameId: work.GameId,
        })
        .await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;

    // Acknowledge movie end -> triggers Task 3 (Teleport to zone 9827) and auto-completes 4001.
    client
        .send(C_END_MOVIE {
            Movie: 3002,
            ..Default::default()
        })
        .await;
    let at_teleport = next_quest_snapshot(&mut client).await;
    assert_eq!(at_teleport.Quests[0].Step, 3);
    // The teleport completes 4001, which leaves the tracker.
    assert_eq!(
        client.receive_next::<S_DELETE_QUEST>().await.Id,
        at_teleport.Quests[0].Id as u32
    );
    client.expect(opcode::S_COMPLETED_MISSION_INFO).await;
    let topo = client.receive::<S_LOAD_TOPO>().await;
    assert_eq!(
        (topo.Zone, topo.X, topo.Y, topo.Z),
        (9827, 100.0, 200.0, 300.0)
    );

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let rows = store.quest_journal(1).unwrap();
    assert!(rows[0].completed);
    let items = store.items(1, Container::Inventory).unwrap();
    assert_eq!((items[0].template, items[0].amount), (500, 1));
}

#[tokio::test]
async fn dialog_quest_teleport_spawns_destination_npc_after_load_topo_fin() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
            "QuestId": 59909, "Title": "For Anya's Sake", "IsMission": true,
            "Tasks": [
                {"Id": 3, "NextId": 4, "Kind": 1, "DialogTextId": 4, "Objectives": [{"Targets": [{"HuntingZoneId": 599, "TemplateId": 101}], "RequiredCount": 1}]},
                {"Id": 4, "NextId": 5, "Kind": 10, "Destination": {"ZoneId": 5, "X": 29295.0, "Y": 12756.0, "Z": -1923.0}},
                {"Id": 5, "Kind": 1, "DialogTextId": 5, "Objectives": [{"Targets": [{"HuntingZoneId": 599, "TemplateId": 161}], "RequiredCount": 1}]}
            ]
        }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
         599\t101\t522010\t65\t10000\t1.0\t1\tDougal\n\
         599\t161\t720480\t40\t10000\t1.0\t1\tBertell\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "zone_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t599\t101\t16280.0\t1253.0\t-4410.0\n\
         5\t599\t161\t29603.0\t12948.0\t-1877.0\n",
    )
    .unwrap();
    let world_content = temp.path().join("world_content.json");
    std::fs::write(
        &world_content,
        r#"{
            "npcPhases": [
                {"npc": {"huntingZoneId": 599, "templateId": 101}, "shapeId": 522010, "appear": {"questId": 59909, "taskId": 3}, "hide": {"questId": 59909, "taskId": 3}, "hideAfterTask": true},
                {"npc": {"huntingZoneId": 599, "templateId": 161}, "shapeId": 720480, "appear": {"questId": 59909, "taskId": 4}}
            ]
        }"#,
    )
    .unwrap();
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59909,
                step: 3,
                target_count: 1,
            },
        )
        .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_world_content(&world_content).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    let dougal = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!(dougal.TemplateId, 101);
    client.expect(opcode::S_QUEST_VILLAGER_INFO).await;
    client.expect(opcode::S_WORLD_QUEST_VILLAGER_INFO).await;

    client
        .send(C_NPC_CONTACT {
            GameId: dougal.GameId,
        })
        .await;
    let menu = client.receive::<S_DIALOG>().await;
    client
        .send(C_DIALOG {
            Id: menu.Id,
            Index: menu.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let story = client.receive::<S_DIALOG>().await;
    assert_eq!((story.Type, story.QuestTaskId), (3, 3));
    client
        .send(C_DIALOG {
            Id: story.Id,
            Index: story.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    // Completing Task 3 advances into Task 4 (same-zone teleport); destination NPC (Bertell)
    // must NOT spawn before C_LOAD_TOPO_FIN.
    let topo = client.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!(topo.Zone, 5);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(200),
            client.receive_next::<S_SPAWN_NPC>()
        )
        .await
        .is_err()
    );
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let bertell = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!((bertell.HuntingZoneId, bertell.TemplateId), (599, 161));
    drop(client);
    server.await.unwrap();
}

/// Walgrey waits at the village until the World Tree is done and at the camp from then on; the
/// people of two missions that GF lacks are nowhere, and Emun is not on their spot either.
#[tokio::test]
async fn people_of_the_story_stand_in_one_place_and_only_when_it_is_theirs() {
    for (done, expected) in [
        (&[][..], &[][..]),
        (&[59906], &[132]),
        (&[59906, 59909, 59912, 59910], &[142, 194]),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = test_store(&path);
        for &id in done {
            let start = tera_database::QuestStart {
                id,
                step: 1,
                target_count: 1,
            };
            db.lock().accept_quest(1, start).unwrap();
        }
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute("UPDATE character_quests SET completed=1", [])
            .unwrap();
        // Walgrey twice, Emun twice, an Anya of a missing mission, and Deplen in the village.
        let people = [
            (132, 530960),
            (194, 530960),
            (142, 530011),
            (145, 530011),
            (183, 400020),
            (127, 530210),
        ];
        let mut npcs = "header\n".to_owned();
        let mut spawns = "header\n".to_owned();
        for (place, (template, shape)) in people.into_iter().enumerate() {
            npcs += &format!("599\t{template}\t{shape}\t40\t1000\t1.0\t1\tN{template}\n");
            spawns += &format!(
                "5\t599\t{template}\t{}\t1253\t-4410\n",
                16_300 + 100 * place
            );
        }
        std::fs::write(temp.path().join("npcs.tsv"), npcs).unwrap();
        std::fs::write(temp.path().join("spawns.tsv"), spawns).unwrap();
        let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
        let mut client = TestClient::connect(address, "first", 1).await;
        let mut seen: Vec<_> = client
            .frames_so_far()
            .await
            .iter()
            .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_NPC)
            .map(|frame| S_SPAWN_NPC::decode(frame).unwrap().TemplateId)
            .collect();
        seen.sort_unstable();
        assert_eq!(seen, expected, "after {done:?}");
        drop(client);
        server.await.unwrap();
    }
}
