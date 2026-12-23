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

#[tokio::test]
async fn a_shot_strikes_each_lock_once_and_no_more_than_its_area_allows() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16500.0\t1253.0\t-4410.0\n\
         5\t827\t5017\t16500.0\t1353.0\t-4410.0\n\
         5\t827\t5017\t16500.0\t1153.0\t-4410.0\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"SparesEnemies":true,"LocksOn":true,
             "NextSkillId":10110,"StageDurationsMs":[5000]},
            {"TemplateId":10101,"SkillId":10110,"AttackRange":575.0,"AttackAngle":0.0,
             "StageDurationsMs":[400],"TotalAtk":10.0,"Impacts":[{"DelayMs":100,"Power":10.0,
             "TargetingId":-1,"Areas":[{"Radius":575.0,"Angle":0.0,"MaxTargets":2,"Atk":1.0}]}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut mobs = Vec::new();
    for _ in 0..3 {
        mobs.push(client.receive::<S_SPAWN_NPC>().await.GameId);
    }
    client.send(lock_on_skill(10100)).await;
    for &mob in &mobs {
        client
            .send(C_CAN_LOCKON_TARGET {
                Target: mob,
                Unk: 0,
                SkillId: (1u64 << 28) | 10100,
            })
            .await;
        assert!(client.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    }
    let again_and_again = (0..20).flat_map(|_| mobs.clone());
    client
        .send(C_START_TARGETED_SKILL {
            Targets: again_and_again
                .map(|mob| TargetedSkillTarget {
                    GameId: mob,
                    HitCylinderId: 0,
                })
                .collect(),
            SkillId: (1u64 << 28) | 10110,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16500.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    let mut struck = Vec::new();
    loop {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_EACH_SKILL_RESULT::OPCODE => {
                struck.push(S_EACH_SKILL_RESULT::decode(&frame).unwrap().Target);
            }
            S_ACTION_END::OPCODE => {
                let end = S_ACTION_END::decode(&frame).unwrap();
                if end.SkillId & 0xFFF_FFFF == 10_110 {
                    break;
                }
            }
            _ => {}
        }
    }
    assert_eq!(struck, mobs[..2]);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_shot_at_locked_targets_does_not_start_without_a_lock() {
    // The shot that a lock-on skill leads to. The first has an area without an angle, the
    // second one all around; the third gives something to its caster as well.
    for (angle, more, starts) in [
        ("0.0", "", false),
        ("360.0", "", false),
        (
            "0.0",
            r#","SelfAbnormalities":[{"AbnormalityId":7,"DelayMs":0}]"#,
            true,
        ),
    ] {
        let skills = format!(
            r#"[{{"TemplateId":10106,"SkillId":350400,"SparesEnemies":true,"LocksOn":true,
                 "NextSkillId":350410,"StageDurationsMs":[5000]}},
                {{"TemplateId":10106,"SkillId":350410,"AttackRange":575.0,"AttackAngle":{angle},
                 "StageDurationsMs":[300],"TotalAtk":10.0{more},"Impacts":[{{"DelayMs":100,
                 "Power":10.0,"TargetingId":-1,"Areas":[{{"Radius":575.0,"Angle":{angle},
                 "MaxTargets":3,"Atk":1.0}}]}}]}}]"#
        );
        let abnormalities = r#"[{"Id":7,"DurationMs":60000,"IsBuff":true}]"#;
        for packet in 0..3 {
            super::placed::with_mob(
                5,
                150.0,
                (&skills, abnormalities),
                |mut client, mob| async move {
                    client.send(lock_on_skill(350_400)).await;
                    client.receive_next::<S_ACTION_STAGE>().await;
                    let start = C_START_SKILL {
                        Target: mob,
                        DestX: 16_410.0,
                        DestY: 1253.0,
                        DestZ: -4410.0,
                        ..lock_on_skill(350_410)
                    };
                    match packet {
                        0 => client.send(start).await,
                        1 => {
                            client
                                .send(C_START_INSTANCE_SKILL {
                                    SkillId: start.SkillId,
                                    X: start.X,
                                    Y: start.Y,
                                    Z: start.Z,
                                    Targets: vec![InstanceSkillTarget {
                                        ArrowId: 0,
                                        GameId: mob,
                                        HitCylinderId: 0,
                                    }],
                                    Endpoints: vec![SkillEndpoint {
                                        X: 16_410.0,
                                        Y: 1253.0,
                                        Z: -4380.0,
                                    }],
                                    ..Default::default()
                                })
                                .await;
                        }
                        // The right packet, but nobody has been locked.
                        _ => {
                            client
                                .send(C_START_TARGETED_SKILL {
                                    Targets: vec![TargetedSkillTarget {
                                        GameId: mob,
                                        HitCylinderId: 0,
                                    }],
                                    SkillId: start.SkillId,
                                    X: start.X,
                                    Y: start.Y,
                                    Z: start.Z,
                                    DestX: 16_410.0,
                                    DestY: 1253.0,
                                    DestZ: -4410.0,
                                    ..Default::default()
                                })
                                .await;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(600)).await;
                    client
                        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
                        .await;
                    let frames =
                        super::placed::until::<S_RESPONSE_GAMESTAT_PONG>(&mut client).await;
                    let refused = super::placed::decoded::<S_CANNOT_START_SKILL>(&frames);
                    assert_eq!(refused.len(), usize::from(!starts), "{angle} {packet}");
                    assert_eq!(super::placed::hits_on(mob, &frames), 0, "{angle} {packet}");
                },
            )
            .await;
        }
    }
}
