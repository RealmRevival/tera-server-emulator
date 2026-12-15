// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn flare_uses_the_embedded_rescue_stage_once_and_stays_until_turn_in() {
    rescue_flare(true).await;
}

#[tokio::test]
async fn flare_is_refused_outside_the_shrine_section() {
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
    // Deplen's rescue spot lies in the World Tree Shrine; the village road does not.
    let (x, y, z) = if in_shrine {
        (33376, 11047, -1882)
    } else {
        (18308, 3043, -4387)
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
    client.send(request.clone()).await;
    if in_shrine {
        let stage = client.receive_next::<S_ACTION_STAGE>().await;
        assert_eq!(stage.SkillId, (1u64 << 28) | 60_401_100);
        let journal = client.receive_next::<S_QUEST_INFO>().await;
        assert!(journal.Quests.iter().any(|q| q.Id == 59912 && q.Step == 11));
        // A second use no longer matches the replaced task.
        client.send(request).await;
    } else {
        client.receive_next::<S_SYSTEM_MESSAGE>().await;
    }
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
    assert_eq!(step, if in_shrine { 11 } else { 10 });
    assert_eq!(
        db.lock().items(1, Container::Inventory).unwrap()[0].template,
        81258
    );
    drop(client);
    server.await.unwrap();
}
