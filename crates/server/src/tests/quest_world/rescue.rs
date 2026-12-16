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
        OwnerId: online::game_id(1),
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
