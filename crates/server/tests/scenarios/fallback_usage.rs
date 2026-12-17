// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use serde_json::{Value, json};

/// The shutdown snapshot replaces any periodic report already written to the same file.
fn report(path: &Path) -> Vec<Value> {
    let report: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(report["format_version"], 1);
    assert_eq!(report["events_without_entry"], 0);
    report["entries"].as_array().unwrap().to_vec()
}

#[tokio::test]
async fn encrypted_actions_report_defaults_and_count_a_blocked_teleport_once_per_visit() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4002,
                step: 1,
                target_count: 0,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":4002,"IsMission":true,"Tasks":[{"Id":1,"Kind":10}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let path = temp.path().join("fallback_usage.json");
    let (address, server) =
        host_test_world_reporting(db, catalog, None, 1, Some(path.clone())).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(client.journal.Quests[0].Step, 1);
    let cast = C_START_SKILL {
        SkillId: (1 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    client.send(cast.clone()).await;
    client.expect(opcode::S_USER_STATUS).await;
    client.expect(opcode::S_ACTION_STAGE).await;
    client.send(cast).await;
    client.expect(opcode::S_ACTION_END).await;
    client.expect(opcode::S_ACTION_STAGE).await;
    for x in [16270.0, 16280.0] {
        client
            .send(C_PLAYER_LOCATION {
                X: x,
                Y: 1253.0,
                Z: -4410.0,
                DestX: x,
                DestY: 1253.0,
                DestZ: -4410.0,
                ..Default::default()
            })
            .await;
    }
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    drop(client);
    server.await.unwrap();

    assert_eq!(
        report(&path),
        [
            json!({"area":"player_skill","template_id":10101,"skill_id":10100,
                "reason":"missing_definition","uses":2}),
            json!({"area":"quest_teleport","quest_id":4002,"task_id":1,
                "reason":"missing_destination","uses":1}),
        ]
    );
}

#[tokio::test]
async fn encrypted_client_observes_catalogued_npc_timing_and_range_fallbacks() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let rules = temp.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"Npcs":[{
        "Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","MaxHp":5000,
        "Behavior":{"Aggressive":true,"AggroRadius":300,"AttackRange":250,"AttackDamage":10},
        "Spawns":[{"ZoneId":5,"X":16280,"Y":1253,"Z":-4410}]
    }]}"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("npc_skills.json"),
        r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[{"SkillId":1106,"DurationMs":1400,"HitDelayMs":770,"AttackRange":250,"Fallbacks":{"HitDelay":true,"Range":true}}]}]"#,
    ).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let path = temp.path().join("fallback_usage.json");
    let (address, server) =
        host_test_world_reporting(db, Arc::new(catalog), None, 1, Some(path.clone())).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.expect(opcode::S_SPAWN_NPC).await;
    client.expect(opcode::S_NPC_STATUS).await;
    client.expect(opcode::S_NPC_TARGET_USER).await;
    let attack = client.receive::<S_ACTION_STAGE>().await;
    assert_eq!(attack.SkillId & 0xFFFF, 1106);
    drop(client);
    server.await.unwrap();
    assert_eq!(
        report(&path),
        [
            json!({"area":"npc_attack","hunting_zone_id":9,"template_id":502,"skill_id":1106,
                "reason":"missing_hit_delay","uses":1}),
            json!({"area":"npc_attack","hunting_zone_id":9,"template_id":502,"skill_id":1106,
                "reason":"missing_attack_range","uses":1})
        ]
    );
}
