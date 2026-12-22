// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn lock_on_skill(id: u64) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    }
}

#[tokio::test]
async fn lock_on_accepts_visible_enemies_once_and_targeted_skills_hit_each_lock() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId": 10101, "SkillId": 10100, "SparesEnemies": true, "LocksOn": true,
             "NextSkillId": 10110, "StageDurationsMs": [5000]},
            {"TemplateId": 10101, "SkillId": 10110, "AttackRange": 100.0, "AttackAngle": 360.0,
             "StageDurationsMs": [150]}]"#,
    )
    .unwrap();
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 501},
            "Name": "Distant Slime", "Level": 2, "MaxHp": 100000,
            "Spawns": [{"ZoneId": 5, "X": 17160.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mob = client.receive::<S_SPAWN_NPC>().await;

    let lock = C_CAN_LOCKON_TARGET {
        Target: mob.GameId,
        Unk: 3,
        SkillId: (1u64 << 28) | 10100,
    };
    client.send(lock.clone()).await;
    assert!(!client.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    client.send(lock_on_skill(10100)).await;
    client.send(lock.clone()).await;
    let accepted = client.receive_next::<S_CAN_LOCKON_TARGET>().await;
    assert_eq!(
        (
            accepted.Target,
            accepted.Unk,
            accepted.SkillId,
            accepted.Success
        ),
        (mob.GameId, 3, lock.SkillId, true)
    );
    client.send(lock.clone()).await;
    assert!(!client.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    client
        .send(C_CAN_LOCKON_TARGET {
            Target: 0xDEAD,
            ..lock.clone()
        })
        .await;
    assert!(!client.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);

    // The mob stands 900 units away, far outside the 100-unit area, yet the locked target is hit.
    client
        .send(C_START_TARGETED_SKILL {
            Targets: vec![TargetedSkillTarget {
                GameId: mob.GameId,
                HitCylinderId: 0,
            }],
            SkillId: (1u64 << 28) | 10110,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16260.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, mob.GameId);
    assert!(hit.Value > 0);

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn locking_onto_a_player_tells_that_player() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId": 10101, "SkillId": 10100, "SparesEnemies": true, "LocksOn": true,
             "NextSkillId": 10110, "StageDurationsMs": [5000]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.receive_next::<S_SPAWN_USER>().await;
    let skill = (1u64 << 28) | 10100;
    alice.send(lock_on_skill(10100)).await;
    alice
        .send(C_CAN_LOCKON_TARGET {
            Target: player_game_id(2),
            Unk: 3,
            SkillId: skill,
        })
        .await;
    assert!(alice.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    let locked = boris.receive_next::<S_LOCKON_YOU>().await;
    assert_eq!((locked.Source, locked.SkillId), (player_game_id(1), skill));
    drop((alice, boris));
    server.await.unwrap();
}
