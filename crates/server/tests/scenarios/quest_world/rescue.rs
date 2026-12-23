// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn flare_uses_the_embedded_rescue_stage_once_and_stays_until_turn_in() {
    rescue_flare(true).await;
}

#[tokio::test]
async fn flare_follows_shrine_entry_exit_and_reentry_without_relogin() {
    rescue_flare(false).await;
}

async fn rescue_flare(in_shrine: bool) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59912,
                step: 10,
                target_count: 1,
            },
        )
        .unwrap();
    // Deplen's rescue spot lies in the World Tree Shrine; the western approach does not.
    let (x, y, z) = if in_shrine {
        (33376, 11047, -1882)
    } else {
        (29990, 11426, -1882)
    };
    rusqlite::Connection::open(&path).unwrap().execute_batch(&format!(
        "UPDATE characters SET zone_id=5,x={x},y={y},z={z} WHERE id=1; INSERT INTO inventory_items (db_id, character_id, item_id, container, slot, amount) VALUES (101,1,81258,0,0,1);"
    )).unwrap();
    // GF leaves the use task untyped. The embedded stage restores the action.
    std::fs::write(
        temp.path().join("item_use.json"),
        r#"[{"TemplateId":81258,"Category":"quest","CombatItemType":"DISPOSAL","LinkSkillId":60401100}]"#,
    )
    .unwrap();
    std::fs::write(temp.path().join("quests.json"),r#"[{"QuestId":59912,"IsMission":true,"Tasks":[
        {"Id":10,"NextId":11,"Kind":0,"Objectives":[{"ItemId":81258,"RequiredCount":1}]},
        {"Id":11,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":151}],"RequiredCount":1}]}
    ]}]"#).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let request = C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: 81258,
        DbId: 101,
        ..Default::default()
    };
    // World entry hands the client the shrine's item rules, enabling the Flare Gun there only.
    let enabled = client
        .item_rules
        .iter()
        .any(|rules| rules.ApplyEnabled && rules.Enabled.iter().any(|e| e.ItemId == 81258));
    assert_eq!(enabled, in_shrine);
    if !in_shrine {
        client.send(request.clone()).await;
        client.receive_next::<S_SYSTEM_MESSAGE>().await;
        // Cross the western fence at x=30015, including one move within the shrine.
        for (x, expected) in [
            (30035.0, Some(true)),
            (30050.0, None),
            (29990.0, Some(false)),
            (30035.0, Some(true)),
        ] {
            client.item_rules.clear();
            client
                .send(C_PLAYER_LOCATION {
                    X: x,
                    Y: y as f32,
                    Z: z as f32,
                    DestX: x,
                    DestY: y as f32,
                    DestZ: z as f32,
                    ..Default::default()
                })
                .await;
            client
                .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
                .await;
            client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
            let updates: Vec<_> = client
                .item_rules
                .iter()
                .filter(|rules| rules.Enabled.iter().any(|e| e.ItemId == 81258))
                .map(|rules| rules.ApplyEnabled)
                .collect();
            assert_eq!(updates, expected.as_slice(), "shrine movement to {x}");
            if expected == Some(false) {
                client.send(request.clone()).await;
                client.receive_next::<S_SYSTEM_MESSAGE>().await;
                assert!(
                    db.lock()
                        .quest_journal(1)
                        .unwrap()
                        .iter()
                        .any(|r| r.id == 59912 && r.step == 10)
                );
            }
        }
    }
    client.send(request.clone()).await;
    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(stage.SkillId, (1u64 << 28) | 60_401_100);
    let journal = client.receive_next::<S_QUEST_INFO>().await;
    assert!(journal.Quests.iter().any(|q| q.Id == 59912 && q.Step == 11));
    // A second use no longer matches the replaced task.
    client.send(request).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
    let step = db
        .lock()
        .quest_journal(1)
        .unwrap()
        .iter()
        .find(|r| r.id == 59912)
        .unwrap()
        .step;
    assert_eq!(step, 11);
    assert_eq!(
        db.lock().items(1, Container::Inventory).unwrap()[0].template,
        81258
    );
    drop(client);
    server.await.unwrap();
}

/// #30: Bertell and the two soldiers he looks after stay when the player accepts the rescue, and
/// leave once the player has set out.
#[tokio::test]
async fn bertell_and_his_patients_stay_until_the_rescuer_sets_out() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59909,
                step: 5,
                target_count: 1,
            },
        )
        .unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "UPDATE characters SET zone_id=5,x=29576,y=12850,z=-1891 WHERE id=1;
             UPDATE character_quests SET completed=1;",
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":59912,"Title":"For Valorous Service","IsMission":true,"RequiredQuestId":59909,
            "StartNpc":{"HuntingZoneId":599,"TemplateId":161},"OfferTextId":1,
            "Tasks":[{"Id":1,"NextId":2,"Kind":8,"Objectives":[{"TerritoryId":8,"RequiredCount":1}],
              "Area":{"ZoneId":5,"TerritoryId":8,"MinZ":-2500,"MaxZ":-1500,"Fence":[
                {"X":30020,"Y":12000},{"X":31000,"Y":12000},{"X":31000,"Y":14000},{"X":30020,"Y":14000}]}},
             {"Id":2,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":151}],"RequiredCount":1}]}]
        }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "header\n\
         599\t161\t720480\t40\t10000\t1.0\t1\tBertell\n\
         599\t162\t720460\t40\t10000\t1.0\t1\tWounded Soldier\n\
         599\t163\t720465\t40\t10000\t1.0\t1\tPanicked Soldier\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "header\n\
         5\t599\t161\t29603.0\t12948.0\t-1877.0\n\
         5\t599\t162\t29632.0\t12949.0\t-1878.0\n\
         5\t599\t163\t29698.0\t12994.0\t-1863.0\n",
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::select(address, "first", 1).await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let mut camp = std::collections::HashMap::new();
    while camp.len() < 3 {
        let npc = client.receive_next::<S_SPAWN_NPC>().await;
        camp.insert(npc.TemplateId, npc.GameId);
    }
    let bertell = camp[&161];
    client.send(C_NPC_CONTACT { GameId: bertell }).await;
    let mut left = Vec::new();
    // The menu, then the offer.
    for _ in 0..2 {
        let page = client.receive_next::<S_DIALOG>().await;
        client
            .send(C_DIALOG {
                Id: page.Id,
                Index: page.Buttons[0].Index,
                ..Default::default()
            })
            .await;
    }
    let journal = client.receive_next::<S_QUEST_INFO>().await;
    assert!(journal.Quests.iter().any(|q| q.Id == 59912 && q.Step == 1));
    // A step inside the camp has the server look again at who is there.
    for x in [29700.0, 30300.0] {
        client
            .send(C_PLAYER_LOCATION {
                X: x,
                Y: 12850.0,
                Z: -1891.0,
                DestX: x,
                DestY: 12850.0,
                DestZ: -1891.0,
                ..Default::default()
            })
            .await;
        if x < 30020.0 {
            for frame in client.frames_so_far().await {
                assert_ne!(field_u16(&frame, 2).unwrap(), opcode::S_DESPAWN_NPC);
            }
        }
    }
    while left.len() < 3 {
        left.push(client.receive_next::<S_DESPAWN_NPC>().await.GameId);
    }
    left.sort_unstable();
    let mut all: Vec<_> = camp.into_values().collect();
    all.sort_unstable();
    assert_eq!(left, all);
    drop(client);
    server.await.unwrap();
}
