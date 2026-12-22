// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormality effects on players and the NPCs they strike: debuffs, chains, cooldowns and
//! restraints.

use super::*;

#[tokio::test]
async fn restraint_abnormalities_forbid_the_skills_they_name() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[100],
             "SelfAbnormalities":[{"DelayMs":0,"AbnormalityId":65000}]},
            {"TemplateId":10101,"SkillId":10200,"IsNonDamaging":true,"StageDurationsMs":[100],
             "Categories":[1013]},
            {"TemplateId":10101,"SkillId":10300,"IsNonDamaging":true,"StageDurationsMs":[100],
             "Categories":[2001]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":65000,"DurationMs":60000,"BySkillCategory":[1013],"BlocksSkills":true}]"#,
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(10100)).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 65000);
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    client.send(cast(10200)).await;
    assert_eq!(
        client.receive_next::<S_CANNOT_START_SKILL>().await.SkillId,
        (1u64 << 28) | 10200
    );
    client.send(cast(10300)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        (1u64 << 28) | 10300
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn cooldown_abnormalities_scale_the_skills_they_cover() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[100],
             "SelfAbnormalities":[{"DelayMs":0,"AbnormalityId":64000}]},
            {"TemplateId":10101,"SkillId":10200,"IsNonDamaging":true,"StageDurationsMs":[100],
             "Categories":[1013],"CooldownMs":1000},
            {"TemplateId":10101,"SkillId":10300,"IsNonDamaging":true,"StageDurationsMs":[100],
             "Categories":[2001],"CooldownMs":1000}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":64000,"DurationMs":60000,"BySkillCategory":[1013],"CooldownScale":0.5}]"#,
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(10100)).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 64000);
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    client.send(cast(10200)).await;
    assert_eq!(
        client
            .receive_next::<S_START_COOLTIME_SKILL>()
            .await
            .Milliseconds,
        500
    );
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    client.send(cast(10300)).await;
    assert_eq!(
        client
            .receive_next::<S_START_COOLTIME_SKILL>()
            .await
            .Milliseconds,
        1000
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn an_expired_buff_applies_its_follow_up() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[150],
             "SelfAbnormalities":[{"DelayMs":0,"AbnormalityId":63000}]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":63000,"DurationMs":200,"FollowUps":[{"AbnormalityId":63001}]},{"Id":63001,"DurationMs":5000}]"#,
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 63000);
    assert_eq!(client.receive_next::<S_ABNORMALITY_END>().await.Id, 63000);
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 63001);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn skill_debuffs_land_on_the_enemies_they_strike() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":150,"AttackAngle":90,
             "TargetAbnormalities":[{"DelayMs":0,"AbnormalityId":62000}]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":62000,"DurationMs":10000,"SkillEffects":[{"Type":104,"Method":3,"Value":1.5}]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("npcs.tsv"),
        concat!(
            "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
            "\n"
        ),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "header\n5\t9\t92\t16300\t1253\t-4410\n",
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let target = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    let cast = C_START_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };

    client.send(cast.clone()).await;
    assert_eq!(
        client.receive_next::<S_EACH_SKILL_RESULT>().await.Target,
        target
    );
    let begin = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((begin.Target, begin.Id), (target, 62000));
    client.send(cast).await;
    client.receive_next::<S_EACH_SKILL_RESULT>().await;
    let refresh = client.receive_next::<S_ABNORMALITY_REFRESH>().await;
    assert_eq!((refresh.Target, refresh.Id), (target, 62000));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn periodic_stamina_tick_and_player_hp_on_end_kill_work() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":100,"AttackAngle":90,
             "SelfAbnormalities":[{"DelayMs":0,"AbnormalityId":64000},{"DelayMs":0,"AbnormalityId":64001}]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[
            {"Id":64000,"DurationMs":1500,"Ticks":[{"Resource":"Stamina","IntervalMs":0,"Value":-200,"Percent":false}]},
            {"Id":64001,"DurationMs":1200,"HpOnEnd":{"Method":2,"Value":-100000000}}
        ]"#,
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    let stamina = client.receive_next::<S_PLAYER_CHANGE_STAMINA>().await;
    assert!(stamina.Current < stamina.Max);
    let life = client.receive_next::<S_CREATURE_LIFE>().await;
    assert!(!life.Alive);
    client.expect(opcode::S_SHOW_DEAD_UI).await;
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn weak_point_stacks_accumulate_and_detonate_on_npc() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {"TemplateId":10101,"SkillId":10100,"Categories":[761],"AttackRange":150,"AttackAngle":90},
            {"TemplateId":10101,"SkillId":10200,"Categories":[13008],"AttackRange":150,"AttackAngle":90}
        ]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("class_skills.json"),
        r#"{"0":[{"SkillId":94006,"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true}]}"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("passivities.json"),
        r#"[{"Id":94006,"Type":193,"Method":1,"Value":1.0,"Condition":33,"SkillCategory":761}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("npcs.tsv"),
        concat!(
            "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
            "\n"
        ),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "header\n5\t9\t92\t16300\t1253\t-4410\n",
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let target = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    let stacked = client.receive_next::<S_WEAK_POINT>().await;
    assert_eq!(
        (
            stacked.Target,
            stacked.RunemarksRemoved,
            stacked.RunemarksAdded,
            stacked.Type
        ),
        (target, 0, 1, 0)
    );
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10200,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    let detonated = client.receive_next::<S_WEAK_POINT>().await;
    assert_eq!(
        (
            detonated.Target,
            detonated.RunemarksRemoved,
            detonated.RunemarksAdded,
            detonated.Type
        ),
        (target, 1, 0, 1)
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn passivities_heed_their_target_kind_and_the_stance_they_need() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "player_skills.json",
        r#"[
            {"TemplateId":10101,"SkillId":10100,"Categories":[761],"AttackRange":150,"AttackAngle":90},
            {"TemplateId":10101,"SkillId":10200,"Categories":[1002],"AttackRange":150,"AttackAngle":90}
        ]"#,
    );
    let grant = |id: u32| {
        format!(
            r#"{{"SkillId":{id},"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true}}"#
        )
    };
    write(
        "class_skills.json",
        &format!(r#"{{"0":[{}]}}"#, [1, 2, 3, 4].map(grant).join(",")),
    );
    // The packet carries the runemarks before and after the hit.
    // One runemark against any monster, four against players, two more in stance 500, which the
    // second skill grants.
    write(
        "passivities.json",
        r#"[
            {"Id":1,"Type":193,"Method":1,"Value":1.0,"Condition":33,"SkillCategory":761,"MobSize":"Monster"},
            {"Id":2,"Type":193,"Method":1,"Value":4.0,"Condition":33,"SkillCategory":761,"MobSize":"Player"},
            {"Id":3,"Type":193,"Method":1,"Value":2.0,"Condition":33,"SkillCategory":761,"NeededAbnormality":500},
            {"Id":4,"Type":209,"Method":4,"Value":500.0,"Condition":0,"SkillCategory":1002}
        ]"#,
    );
    write(
        "abnormalities.json",
        r#"[{"Id":500,"DurationMs":60000,"StatEffects":[]}]"#,
    );
    // A large monster: "any monster" used to mean medium ones only.
    write(
        "npcs.tsv",
        concat!(
            "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t2\t0\t0\t0\t",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
            "\n"
        ),
    );
    write("spawns.tsv", "header\n5\t9\t92\t16300\t1253\t-4410\n");
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    let cast = |skill: u64| C_START_SKILL {
        SkillId: (1u64 << 28) | skill,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(10100)).await;
    let marks = client.receive_next::<S_WEAK_POINT>().await;
    assert_eq!((marks.RunemarksRemoved, marks.RunemarksAdded), (0, 1));
    client.send(cast(10200)).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 500);
    client.send(cast(10100)).await;
    let marks = client.receive_next::<S_WEAK_POINT>().await;
    assert_eq!((marks.RunemarksRemoved, marks.RunemarksAdded), (1, 4));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn npc_enrages_when_its_anger_gauge_fills_and_linked_passivity_debuffs_target() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"Categories":[1001],"AttackRange":150,"AttackAngle":90}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("class_skills.json"),
        r#"{"0":[{"SkillId":21039,"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true}]}"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("passivities.json"),
        r#"[{"Id":21039,"Type":156,"Method":4,"Value":21120.0,"Condition":25,"SkillCategory":1001}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":21120,"DurationMs":5000,"SkillEffects":[{"Type":104,"Method":3,"Value":1.2}]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("npcs.tsv"),
        concat!(
            "header\n9\t92\t31\t1\t500\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
            // `Anger@gaugeSize`: the first hit fills it.
            "\t1\n"
        ),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "header\n5\t9\t92\t16300\t1253\t-4410\n",
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let target = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    let status = client.receive_next::<S_NPC_STATUS>().await;
    assert_eq!(status.GameId, target);
    assert!(status.Enraged, "an authored anger gauge fills from damage");
    assert!(status.RemainingEnrageTime > 0);
    let debuff = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((debuff.Target, debuff.Id), (target, 21120));
    drop(client);
    server.await.unwrap();
}
