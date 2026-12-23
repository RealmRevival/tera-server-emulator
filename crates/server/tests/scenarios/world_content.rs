// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn adjacent_world_guides_keep_their_own_headings() {
    let mut catalog = RuntimeCatalog::default();
    catalog
        .apply_world_content(
            r#"{"npcPlacements":[
        {"continentId":5,"huntingZoneId":599,"templateId":212,"x":100,"y":0,"z":0,"heading":1000},
        {"continentId":5,"huntingZoneId":599,"templateId":212,"x":150,"y":0,"z":0,"heading":2000}
    ]}"#,
        )
        .unwrap();
    let placements = catalog.combat.spawns(5);
    assert_eq!(
        placements
            .iter()
            .map(|spawn| spawn.heading)
            .collect::<Vec<_>>(),
        [1000, 2000]
    );
}
use tera_database::QuestStart;

#[tokio::test]
async fn world_content_phases_filter_npcs_and_quest_collections_spawn_sticky_grass() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    // Character 1 is on quest 59902 step 6 (Gather Sticky Grass #402).
    db.lock()
        .accept_quest(
            1,
            QuestStart {
                id: 59902,
                step: 6,
                target_count: 1,
            },
        )
        .unwrap();

    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         599\t122\t400020\t1\t5000\t1.0\t1\tAnyaCrying\n\
         599\t116\t400020\t1\t5000\t1.0\t1\tAnyaAfterDoll\n\
         599\t201\t905721\t1\t5000\t1.0\t1\tTornZoZo\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t599\t122\t16280.0\t1253.0\t-4410.0\n\
         5\t599\t116\t16290.0\t1253.0\t-4410.0\n\
         5\t599\t201\t16300.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
            "QuestId": 59902,
            "IsMission": true,
            "Tasks": [
                {"Id": 6, "NextId": 7, "Kind": 5, "Objectives": [{"CollectionId": 402, "RequiredCount": 1}]},
                {"Id": 7, "Kind": 1, "Objectives": [{"Targets": [{"HuntingZoneId": 599, "TemplateId": 122}], "RequiredCount": 1}]}
            ]
        }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quest_collections.json"),
        r#"[{"TemplateId": 402, "Locations": [{"ZoneId": 5, "X": 16310.0, "Y": 1253.0, "Z": -4410.0}]}]"#,
    )
    .unwrap();
    let world_content = temp.path().join("world_content.json");
    std::fs::write(
        &world_content,
        r#"{
            "npcPhases": [
                {"npc": {"huntingZoneId": 599, "templateId": 116}, "shapeId": 400020, "appear": {"questId": 59902, "taskId": 8}, "hide": {"questId": 59902, "taskId": 10}},
                {"npc": {"huntingZoneId": 599, "templateId": 122}, "shapeId": 400020, "hide": {"questId": 59902, "taskId": 8}},
                {"npc": {"huntingZoneId": 599, "templateId": 201}, "shapeId": 905721, "appear": {"questId": 59902, "taskId": 4}, "hide": {"questId": 59902, "taskId": 4}, "hideAfterTask": true}
            ]
        }"#,
    )
    .unwrap();

    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_world_content(&world_content).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Sticky Grass (402) spawns from quest_collections.json!
    let col = client.receive::<S_SPAWN_COLLECTION>().await;
    assert_eq!(col.TemplateId, 402);

    // Only AnyaCrying (122) spawns; AnyaAfterDoll (116, task 8+) and TornZoZo (201, hidden after task 4) are filtered out!
    let npc = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!(npc.TemplateId, 122);

    // Confirm no extra NPCs spawned by pinging.
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn needle_and_thread_use_item_repairs_doll_and_swaps_phased_anya() {
    verify_needle_and_thread(false).await;
    verify_needle_and_thread(true).await;
}

async fn verify_needle_and_thread(native_contract: bool) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    {
        let mut store = db.lock();
        store
            .accept_quest(
                1,
                QuestStart {
                    id: 59902,
                    step: 7,
                    target_count: 1,
                },
            )
            .unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO inventory_items (db_id, character_id, item_id, container, slot, amount)
             VALUES (101, 1, 81251, 0, 0, 1), (102, 1, 81255, 0, 1, 1), (103, 1, 81252, 0, 2, 1);",
        )
        .unwrap();
    }
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         599\t122\t400020\t1\t5000\t1.0\t1\tAnyaCrying\n\
         599\t116\t400020\t1\t5000\t1.0\t1\tAnyaAfterDoll\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t599\t122\t16280.0\t1253.0\t-4410.0\n\
         5\t599\t116\t16290.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
            "QuestId": 59902,
            "IsMission": true,
            "Tasks": [
                {
                    "Id": 7,
                    "NextId": 8,
                    "Kind": 6,
                    "ItemUseDurationMs": 1500,
                    "ItemUseSocial": 37,
                    "Objectives": [{"ItemId": 81252, "RequiredCount": 1}],
                    "ConsumedItems": [{"ItemId": 81251, "Amount": 1}, {"ItemId": 81255, "Amount": 1}],
                    "GrantedItems": [{"ItemId": 81253, "Amount": 1}]
                },
                {
                    "Id": 8,
                    "Kind": 7,
                    "Objectives": [{"Targets": [{"HuntingZoneId": 599, "TemplateId": 116}], "ItemId": 81253, "RequiredCount": 1}]
                }
            ]
        }]"#,
    )
    .unwrap();
    let world_content = temp.path().join("world_content.json");
    std::fs::write(
        &world_content,
        r#"{
            "npcPhases": [
                {"npc": {"huntingZoneId": 599, "templateId": 116}, "shapeId": 400020, "appear": {"questId": 59902, "taskId": 8}, "hide": {"questId": 59902, "taskId": 10}},
                {"npc": {"huntingZoneId": 599, "templateId": 122}, "shapeId": 400020, "hide": {"questId": 59902, "taskId": 8}}
            ]
        }"#,
    )
    .unwrap();

    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{},"mix_timing":{"81252":{"duration_ms":5000,"social":37}}}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_world_content(&world_content).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Initially only AnyaCrying (122) is visible.
    let crying = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!(crying.TemplateId, 122);

    client
        .send(C_USE_ITEM {
            OwnerId: player_game_id(1),
            DbId: 99_999,
            ItemId: 81252,
            ..Default::default()
        })
        .await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;

    // Both C_MERGE_ITEM and C_USE_ITEM on a mix item open the native merge contract (type 33).
    let began = tokio::time::Instant::now();
    if native_contract {
        client
            .send(C_MERGE_ITEM {
                FirstSlot: 2,
                SecondSlot: 0,
                ..Default::default()
            })
            .await;
    } else {
        client
            .send(C_USE_ITEM {
                OwnerId: player_game_id(1),
                ItemId: 81252,
                ..Default::default()
            })
            .await;
    }
    let contract = client.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 33);
    let id = contract.Id;
    assert_eq!(client.receive::<S_SOCIAL>().await.Animation, 37);
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    assert_eq!(
        Store::open(&path).unwrap().quest_journal(1).unwrap()[0].step,
        7
    );
    client
        .send(C_MERGE_ITEM_EXECUTE { ContractId: id + 1 })
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    client.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    let result = client.receive::<S_MERGE_ITEM_EXECUTE_RESULT>().await;
    assert_eq!((result.ContractId, result.Success), (id, true));
    // It was asked for early and comes at the end of the bar.
    assert!(began.elapsed() >= Duration::from_millis(1_490));
    assert_eq!(client.receive::<S_CANCEL_CONTRACT>().await.Id, id);
    client.expect(opcode::S_SOCIAL_CANCEL).await;
    // The repaired doll is announced like any other quest item grant.
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (81253, 1));
    let journal = client.receive::<S_QUEST_INFO>().await;
    assert_eq!((journal.Quests[0].Id, journal.Quests[0].Step), (59902, 8));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert!(bag.Items.iter().any(|i| i.Id == 81253));
    assert!(!bag.Items.iter().any(|i| i.Id == 81251 || i.Id == 81255));
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    assert!(
        !client
            .receive::<S_INVEN_CHANGEDSLOT>()
            .await
            .Slots
            .is_empty()
    );
    let despawned = client.receive::<S_DESPAWN_NPC>().await;
    assert_eq!(despawned.GameId, crying.GameId);
    let after_doll = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!((after_doll.TemplateId, after_doll.QuestInfo), (116, 11));

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn repaired_doll_deduplicates_routes_to_work_object_teleport_and_charge_skill_chains_release()
{
    verify_doll_departure(false, false).await;
}

#[tokio::test]
async fn repaired_doll_clears_the_arrow_and_keeps_the_object_before_travel() {
    verify_doll_departure(true, false).await;
}

#[tokio::test]
async fn contacting_the_arrow_prepares_the_doll_instead_of_opening_a_dialog() {
    verify_doll_departure(true, true).await;
}

// Cover both a permanent object with a follow-up task (GF) and a terminal, despawning object.
async fn verify_doll_departure(permanent: bool, target_arrow: bool) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    db.lock()
        .accept_quest(
            1,
            QuestStart {
                id: 59902,
                step: 9,
                target_count: 1,
            },
        )
        .unwrap();

    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         599\t202\t905720\t1\t5000\t1.0\t1\tRepairedZoZo\n599\t197\t730250\t1\t1\t2.0\t1\tArrow\n599\t116\t400020\t1\t5000\t1.0\t1\tAnya\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("ambient_npcs.json"),
        r#"[{"Spawn":{"ContinentId":5,"HuntingZoneId":599,"TemplateId":202,"X":16290.0,"Y":1253.0,"Z":-4410.0},"Heading":0,"PatrolPoints":[]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        if permanent {
            r#"[{"QuestId":59902,"IsMission":true,"Tasks":[
                {"Id":9,"NextId":10,"Kind":3,"Objectives":[{"WorkObjectId":81813,"RequiredCount":1}]},
                {"Id":10,"Kind":1}
            ]}]"#
        } else {
            r#"[{"QuestId":59902,"IsMission":true,"AutoComplete":true,
                "Tasks":[{"Id":9,"Kind":3,"Objectives":[{"WorkObjectId":81813,"RequiredCount":1}]}]}]"#
        },
    )
    .unwrap();
    std::fs::write(
        temp.path().join("work_objects.json"),
        format!(r#"[{{"TemplateId":81813,"QuestId":59902,"FirstTask":9,"LastTask":9,
            "DespawnAfterWork":{},"PrepareMs":120,"Locations":[{{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}}]}}]"#, !permanent),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {"TemplateId": 10101, "SkillId": 30100, "HitOnRelease": true},
            {"TemplateId": 10101, "SkillId": 30110, "IsNonDamaging": true, "StageDurationsMs": [150]}
        ]"#,
    )
    .unwrap();
    let world_content = temp.path().join("world_content.json");
    std::fs::write(
        &world_content,
        r#"{
            "npcPhases": [
                {"npc":{"huntingZoneId":599,"templateId":116},"hide":{"questId":59902,"taskId":10}},
                {"npc":{"huntingZoneId":599,"templateId":197},"appear":{"questId":59902,"taskId":8},"appearAfterTask":true,"hide":{"questId":59902,"taskId":9},"hideAfterTask":true},
                {"npc":{"huntingZoneId":599,"templateId":202},"appear":{"questId":59902,"taskId":8},"appearAfterTask":true,"hide":{"questId":59902,"taskId":10}}
            ],
            "npcPlacements": [
                {"continentId": 5, "huntingZoneId": 599, "templateId": 116, "x": 16270.0, "y": 1253.0, "z": -4410.0},
                {"continentId": 5, "huntingZoneId": 599, "templateId": 197, "x": 16288.0, "y": 1253.0, "z": -4380.0},
                {"continentId": 5, "huntingZoneId": 599, "templateId": 202, "x": 16288.0, "y": 1253.0, "z": -4410.0}
            ],
            "workVisuals": [
                {"templateId": 81813, "npc": {"huntingZoneId": 599, "templateId": 202}}
            ],
            "workEffects": [
                {"templateId": 81813, "questId": 59902, "firstTask": 9, "lastTask": 9, "teleportId": 5990200, "departureScriptId": 5990001, "departureScriptMs": 100}
            ],
            "teleports": [
                {"id": 5990200, "zoneId": 9827, "destination": {"zoneId": 9827, "x": -12142, "y": -27790, "z": -4393}}
            ]
        }"#,
    )
    .unwrap();

    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_world_content(&world_content).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Only ONE 599:202 doll spawns (deduplicated against ambient_npcs.json), plus 599:197 arrow and work object 81813.
    let mut scene = [
        client.receive::<S_SPAWN_NPC>().await,
        client.receive::<S_SPAWN_NPC>().await,
        client.receive::<S_SPAWN_NPC>().await,
    ];
    scene.sort_by_key(|actor| actor.TemplateId);
    let [anya, arrow, doll] = scene;
    assert_eq!(
        (anya.TemplateId, arrow.TemplateId, doll.TemplateId),
        (116, 197, 202)
    );
    let work = client.receive::<S_SPAWN_WORKOBJECT>().await;
    assert_eq!(work.TemplateId, 81813);
    client.expect(opcode::S_SET_WORKOBJECT).await;

    // Charge skill 30100 press -> release chains into 30110!
    client
        .attack(C_PRESS_SKILL {
            SkillId: (1u64 << 28) | 30100,
            Press: true,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            Heading: 0,
        })
        .await;
    client.expect(opcode::S_USER_STATUS).await;
    let charge_stage = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(charge_stage.SkillId, (1u64 << 28) | 30100);
    client
        .attack(C_PRESS_SKILL {
            SkillId: (1u64 << 28) | 30100,
            Press: false,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            Heading: 0,
        })
        .await;
    let cancel_charge = client.receive::<S_ACTION_END>().await;
    assert_eq!(
        (cancel_charge.SkillId, cancel_charge.Type),
        ((1u64 << 28) | 30100, 4)
    );
    let release_stage = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(release_stage.SkillId, (1u64 << 28) | 30110);
    let release_end = client.receive::<S_ACTION_END>().await;
    assert_eq!(release_end.SkillId, (1u64 << 28) | 30110);

    // Both the doll and its floating arrow should prepare the same object exactly once.
    client
        .send(C_NPC_CONTACT {
            GameId: if target_arrow {
                arrow.GameId
            } else {
                doll.GameId
            },
        })
        .await;
    client.expect(opcode::S_SET_WORKOBJECT).await;
    let prep = client.receive::<S_PREPARE_WORKOBJECT>().await;
    assert_eq!(prep.WorkObject, work.GameId);
    if target_arrow {
        client
            .send(C_NPC_CONTACT {
                GameId: arrow.GameId,
            })
            .await;
    }
    client.expect(opcode::S_PREPARE_DONE_WORKOBJECT).await;
    if permanent {
        let journal = client.receive::<S_QUEST_INFO>().await;
        assert!(journal.Quests.iter().any(|q| q.Id == 59902 && q.Step == 10));
        let inactive = client.receive::<S_SET_WORKOBJECT>().await;
        assert_eq!((inactive.GameId, inactive.State), (work.GameId, 0));
    } else {
        assert_eq!(client.receive::<S_DELETE_QUEST>().await.Id, 59902);
        client.expect(opcode::S_COMPLETED_MISSION_INFO).await;
        assert_eq!(
            client.receive::<S_DESPAWN_WORKOBJECT>().await.GameId,
            work.GameId
        );
    }
    // The yellow arrow marker (599:197) vanishes before the departure script (#42), while the
    // doll (599:202) and Anya (599:116) stay visible until S_LOAD_TOPO (#21).
    let arrow_despawn = client.receive::<S_DESPAWN_NPC>().await;
    assert_eq!(arrow_despawn.GameId, arrow.GameId);
    let depart = client.receive::<S_START_ACTION_SCRIPT>().await;
    assert_eq!(depart.ScriptId, 5990001);
    let topo = client.receive::<S_LOAD_TOPO>().await;
    assert_eq!(topo.Zone, 9827);

    drop(client);
    server.await.unwrap();
}
