// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn hp_cost_and_stacked_on_hit_effects_follow_the_catalog() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
        {"TemplateId":10101,"SkillId":10100,"AttackRange":150,"AttackAngle":90,
         "SelfAbnormalities":[{"AbnormalityId":61000,"DelayMs":0,"OnHit":true}]},
        {"TemplateId":10101,"SkillId":180100,"AttackRange":150,"AttackAngle":90,"HpCost":74}
    ]"#,
    )
    .unwrap();
    std::fs::write(temp.path().join("abnormalities.json"), r#"[
        {"Id":61000,"DurationMs":10000,"StackTrigger":{"AbnormalityId":61001,"Threshold":14,"NoRefresh":true}},
        {"Id":61001,"DurationMs":10000,"AttackSpeedBonus":20}
    ]"#).unwrap();
    std::fs::write(
        temp.path().join("npcs.tsv"),
        concat!(
            "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
            "\n"
        ),
    )
    .unwrap();
    // At 180 units the NPC's centre is out of the attack's 150-unit range.
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "header\n5\t9\t92\t16440\t1253\t-4410\n",
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let target = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    let cast = |id, heading| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        Heading: heading,
        ..Default::default()
    };

    client.send(cast(180100, i16::MIN)).await;
    let hp = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!(hp.Diff, -74, "a cast spends HP even if the attack misses");
    client.receive_next::<S_ACTION_STAGE>().await;
    client.send(cast(10100, i16::MIN)).await;
    assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.0);
    for _ in 1..=13 {
        client.send(cast(10100, 0)).await;
        assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.0);
        assert_eq!(
            client.receive_next::<S_EACH_SKILL_RESULT>().await.Target,
            target
        );
    }
    client.send(cast(10100, 0)).await;
    assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.0);
    assert_eq!(
        client.receive_next::<S_EACH_SKILL_RESULT>().await.Target,
        target
    );
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 61001);
    assert_eq!(
        client
            .receive_next::<S_PLAYER_STAT_UPDATE>()
            .await
            .AttackSpeedBonus,
        24,
        "20% of the warrior's base attack speed of 120"
    );
    client.send(cast(10100, 0)).await;
    assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.2);
    drop(client);
    server.await.unwrap();
}
use tera_database::QuestStart;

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
        r#"[{"Id":63000,"DurationMs":200,"ThenApply":[63001]},{"Id":63001,"DurationMs":5000}]"#,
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
        r#"[{"Id":62000,"DurationMs":10000,"StatEffects":[{"Type":104,"Method":3,"Value":1.5}]}]"#,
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
async fn castanic_running_buff_and_warrior_roll_use_separate_resources() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET race = 3 WHERE id = 1", [])
        .unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {"TemplateId":10701,"SkillId":9020100,"CooldownMs":1800000,"StageDurationsMs":[500],"IsNonDamaging":true,"SelfAbnormalities":[{"DelayMs":300,"AbnormalityId":90300}]},
            {"TemplateId":10701,"SkillId":20100,"StaminaCost":500,"IsNonDamaging":true,"StageDurationsMs":[150]},
            {"TemplateId":10701,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[150]}
        ]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":90300,"DurationMs":180000,"CombatSpeedBonus":30}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };

    client.send(cast(9_020_100)).await;
    let cd = client.receive::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(
        (cd.Milliseconds, cd.UsedStacks, cd.NextStackMilliseconds),
        (1_800_000, 0, 0)
    );
    client.expect(opcode::S_ACTION_STAGE).await;
    let buff = client.receive::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((buff.Id, buff.Duration), (90_300, 180_000));
    assert_eq!(
        client.receive::<S_PLAYER_STAT_UPDATE>().await.RunSpeedBonus,
        0
    );
    client.expect(opcode::S_ACTION_END).await;

    // Warrior RE follows combat/stamina.tsv: 1,500 maximum, 10 % per one-second tick.
    for remaining in [1000, 500, 0] {
        client.send(cast(20_100)).await;
        let update = client.receive::<S_PLAYER_CHANGE_STAMINA>().await;
        assert_eq!(
            (update.Current, update.Max, update.MaxBonus),
            (remaining, 1500, 0)
        );
        client.expect(opcode::S_ACTION_STAGE).await;
        client.expect(opcode::S_ACTION_END).await;
    }
    client.send(cast(20_100)).await;
    assert_eq!(
        client.receive::<S_CANNOT_START_SKILL>().await.SkillId,
        (1u64 << 28) | 20_100
    );
    client.send(cast(10_100)).await;
    client.expect(opcode::S_USER_STATUS).await;
    let stats = client.receive::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!((stats.RunSpeedBonus, stats.Stamina), (30, 0));
    client.expect(opcode::S_ACTION_STAGE).await;
    client.expect(opcode::S_ACTION_END).await;
    let recovery = client.receive::<S_PLAYER_CHANGE_STAMINA>().await;
    assert_eq!((recovery.Current, recovery.MaxBonus), (150, 0));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn equipped_stats_passive_and_eligible_glyphs_apply_to_combat() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
         VALUES (1,840001,14,1,1);",
        )
        .unwrap();
    for id in [9002, 9003, 9004] {
        db.lock().set_crest(1, id, true).unwrap();
    }
    for (name, data) in [
        (
            "equipment_stats.json",
            r#"[{"ItemId":840001,"MinAtk":900,"MaxAtk":1000,"Defense":160,"ItemLevel":15}]"#,
        ),
        (
            "class_skills.json",
            r#"{"0":[{"SkillId":10001,"IsActive":false,"RequiredLevel":1,"Race":-1,"Gender":-1}]}"#,
        ),
        (
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"Categories":[1013],"MpCost":50,"CooldownMs":1000,"AttackRange":300,"AttackAngle":360,"CriticalChanceBasisPoints":0}]"#,
        ),
        (
            "crests.json",
            r#"[
            {"Id":9002,"CharacterClass":0,"RequiredLevel":1,"CostPoints":2,"PassivityId":9002},
            {"Id":9003,"CharacterClass":0,"RequiredLevel":1,"CostPoints":2,"PassivityId":9003},
            {"Id":9004,"CharacterClass":1,"RequiredLevel":1,"CostPoints":2,"PassivityId":9004}]"#,
        ),
        ("crest_max_points.json", r#"{"1":4}"#),
        (
            "passivities.json",
            r#"[
            {"Id":10001,"Type":18,"Method":2,"Value":50,"Condition":0},
            {"Id":9002,"Type":71,"Method":3,"Value":0.5,"Condition":0,"SkillCategory":1013},
            {"Id":9003,"Type":72,"Method":2,"Value":-20,"Condition":0,"SkillCategory":1013},
            {"Id":9004,"Type":72,"Method":2,"Value":-50,"Condition":0,"SkillCategory":1013},
            {"Id":9100,"Type":3,"Method":2,"Value":20,"Condition":0}]"#,
        ),
        (
            "item_metadata.json",
            r#"{"equipment":{},"categories":{},"cooldowns":{},"passivities":{"840001":[9100]}}"#,
        ),
        (
            "npcs.tsv",
            "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n9\t501\t0\t1\t5000\t1\t0\tDummy\n",
        ),
        (
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n5\t9\t501\t16280\t1253\t-4410\n",
        ),
    ] {
        std::fs::write(temp.path().join(name), data).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(
        (
            client.stats.AttackMax,
            client.stats.Defense,
            client.stats.RunSpeedBonus
        ),
        (1155, 255, 50)
    );
    // The weapon's passivity adds 20 power on top of the warrior's 58.
    assert_eq!((client.stats.Power, client.stats.PowerBonus), (58, 20));
    let mob = client.receive::<S_SPAWN_NPC>().await;
    client
        .send(C_START_SKILL {
            SkillId: (1 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: mob.X,
            DestY: mob.Y,
            DestZ: mob.Z,
            Target: mob.GameId,
            ..Default::default()
        })
        .await;
    assert_eq!(
        client
            .receive::<S_START_COOLTIME_SKILL>()
            .await
            .Milliseconds,
        500
    );
    assert_eq!(client.receive::<S_PLAYER_CHANGE_MP>().await.Diff, -30);
    client.expect(opcode::S_USER_STATUS).await;
    client.expect(opcode::S_ACTION_STAGE).await;
    assert!(client.receive::<S_EACH_SKILL_RESULT>().await.Value >= 1235);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn skill_learning_mounts_and_timed_abnormalities_work_over_encrypted_transport() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    db.lock()
        .accept_quest(
            1,
            QuestStart {
                id: 4015,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":4015,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":15,"Objectives":[{"SkillId":220100,"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":98270001,"DurationMs":300,
             "TooltipValues":[{"EffectType":3,"Value":1.125},{"EffectType":4,"Value":25.0}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // A successful manual learn publishes the new rank, skills, bag and glyphs.
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 220100,
            Active: true,
            ..Default::default()
        })
        .await;
    let learned = client.receive::<S_SKILL_LEARN_RESULT>().await;
    assert!(learned.Success && learned.NewSkill == 220100);
    let skill_list = client.receive::<S_SKILL_LIST>().await;
    assert!(skill_list.Skills.iter().any(|s| s.Id == 220100));
    client.expect(opcode::S_INVEN_USERDATA).await;
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client.expect(opcode::S_CREST_INFO).await;
    // The learned skill finishes the condition task: only that quest is resent.
    let ready = client.receive::<S_QUEST_INFO>().await;
    assert_eq!((ready.Quests.len(), ready.Quests[0].Id), (1, 4015));

    // Mount via !mount, then verify auto-dismount on skill cast.
    client
        .send(C_CHAT {
            Message: "!mount 214".into(),
            Channel: 0,
        })
        .await;
    let mounted = client.receive::<S_MOUNT_VEHICLE>().await;
    assert_eq!((mounted.GameId, mounted.Id), (online::game_id(1), 214));
    client.expect(opcode::S_CHAT).await;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16260.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    assert_eq!(
        client.receive::<S_UNMOUNT_VEHICLE>().await.GameId,
        online::game_id(1)
    );
    client.expect(opcode::S_USER_STATUS).await;
    client.expect(opcode::S_ACTION_STAGE).await;
    client.expect(opcode::S_ACTION_END).await;

    // Apply abnormality, refresh it, then observe timed expiration.
    client
        .send(C_CHAT {
            Message: "!buff 98270001 300".into(),
            Channel: 0,
        })
        .await;
    let begin = client.receive::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((begin.Id, begin.Duration), (98270001, 300));
    client.expect(opcode::S_CHAT).await;
    let tooltip_request = C_REQUEST_ABNORMALITY_TOOLTIP_VALUE {
        Target: online::game_id(1),
        Id: begin.Id,
    };
    client.send(tooltip_request.clone()).await;
    let tooltip = client.receive::<S_ABNORMALITY_TOOLTIP_VALUE>().await;
    assert_eq!(
        (tooltip.Target, tooltip.Id),
        (tooltip_request.Target, begin.Id)
    );
    assert_eq!(
        tooltip
            .Values
            .iter()
            .map(|value| (value.Type, value.Value))
            .collect::<Vec<_>>(),
        [(3, 1.125), (4, 25.0)]
    );
    client
        .send(C_CHAT {
            Message: "!buff 98270001 300".into(),
            Channel: 0,
        })
        .await;
    let refresh = client.receive::<S_ABNORMALITY_REFRESH>().await;
    assert_eq!(refresh.Id, 98270001);
    client.expect(opcode::S_CHAT).await;
    let ended = client.receive::<S_ABNORMALITY_END>().await;
    assert_eq!((ended.Target, ended.Id), (online::game_id(1), 98270001));
    client.send(tooltip_request).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    assert!(store.learned_skills(1).unwrap().contains(&220100));
    assert_eq!(store.quest_journal(1).unwrap()[0].terminal_task, Some(1));
}

#[tokio::test]
async fn lock_on_accepts_visible_enemies_once_and_targeted_skills_hit_each_lock() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101, "SkillId": 10100, "AttackRange": 100.0, "AttackAngle": 360.0,
            "StageDurationsMs": [150]
        }]"#,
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
            SkillId: lock.SkillId,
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
async fn connected_skills_follow_category_and_abnormality_rules() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    // 11200 opens a category chain into 11230. 12100 shows its follow-up 12130 only while the
    // opener's on-shot abnormality 112 lasts, and 13100 is a change button that becomes 13110.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {"TemplateId":10101,"SkillId":11200,"IsNonDamaging":true,"StageDurationsMs":[1000],"Categories":[110],
             "ConnectionEffect":{"AbnormalityId":113,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":11100,"IsNonDamaging":true,"StageDurationsMs":[1000],"Categories":[999],
             "Connections":[{"SkillId":11230,"RequiredCategories":[110]}]},
            {"TemplateId":10101,"SkillId":11230,"IsNonDamaging":true,"StageDurationsMs":[150]},
            {"TemplateId":10101,"SkillId":12000,"IsNonDamaging":true,"StageDurationsMs":[150],
             "ConnectionEffect":{"AbnormalityId":112,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":12100,"IsNonDamaging":true,"StageDurationsMs":[150],
             "Connections":[{"SkillId":12130,"RequiredAbnormality":112}]},
            {"TemplateId":10101,"SkillId":12130,"IsNonDamaging":true,"StageDurationsMs":[150]},
            {"TemplateId":10101,"SkillId":13100,"RedirectSkillId":13110},
            {"TemplateId":10101,"SkillId":13110,"IsNonDamaging":true,"StageDurationsMs":[150]}
        ]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":112,"DurationMs":5000},{"Id":113,"DurationMs":5000}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    let stage = |id: u32| (1u64 << 28) | u64::from(id);

    // Without a previous category match the button plays itself.
    client.send(cast(11_100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_100)
    );
    client.send(cast(11_200)).await;
    assert_eq!(client.receive_next::<S_ACTION_END>().await.Type, 4);
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_200)
    );
    // During the category-110 opener the same button resolves to its connected skill.
    client.send(cast(11_100)).await;
    assert_eq!(client.receive_next::<S_ACTION_END>().await.Type, 4);
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_230)
    );
    assert_eq!(
        client.receive_next::<S_ACTION_END>().await.SkillId,
        stage(11_230)
    );

    // Once the opener's action has ended, the chain starts over even though the opener's
    // connection abnormality still lasts.
    client.send(cast(11_200)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_200)
    );
    assert_eq!(
        client.receive_next::<S_ACTION_END>().await.SkillId,
        stage(11_200)
    );
    client.send(cast(11_100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(11_100)
    );
    client.receive_next::<S_ACTION_END>().await;

    // The opener's on-shot abnormality enables the abnormality connection.
    client.send(cast(12_000)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 112);
    client.receive_next::<S_ACTION_END>().await;
    client.send(cast(12_100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(12_130)
    );
    client.receive_next::<S_ACTION_END>().await;

    // A change button with no action of its own plays its redirect.
    client.send(cast(13_100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        stage(13_110)
    );
    client.receive_next::<S_ACTION_END>().await;

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn redirect_button_advances_abnormality_combo_chain_and_wraps() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    // Models Valkyrie Slash: button 10199 redirects to 10100, which chains 10100 -> 10101 ->
    // 10102 -> 10103 via connection abnormalities 10155006..10155008, then restarts at 10100.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {"TemplateId":10101,"SkillId":10199,"RedirectSkillId":10100},
            {"TemplateId":10101,"SkillId":10100,"IsConnect":true,"IsNonDamaging":true,"StageDurationsMs":[1000],"RearCancelMs":30,"ConnectNextSkillId":10101,
             "Connections":[
                {"SkillId":10101,"RequiredAbnormality":10155006},
                {"SkillId":10102,"RequiredAbnormality":10155007},
                {"SkillId":10103,"RequiredAbnormality":10155008}
             ],
             "ConnectionEffect":{"AbnormalityId":10155006,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":10101,"IsNonDamaging":true,"StageDurationsMs":[1000],"RearCancelMs":30,"ConnectNextSkillId":10102,
             "ConnectionEffect":{"AbnormalityId":10155007,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":10102,"IsNonDamaging":true,"StageDurationsMs":[1000],"RearCancelMs":30,"ConnectNextSkillId":10103,
             "ConnectionEffect":{"AbnormalityId":10155008,"DelayMs":0}},
            {"TemplateId":10101,"SkillId":10103,"IsNonDamaging":true,"StageDurationsMs":[1000],"RearCancelMs":30}
        ]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[
            {"Id":10155006,"DurationMs":4000},
            {"Id":10155007,"DurationMs":4000},
            {"Id":10155008,"DurationMs":4000}
        ]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = || C_START_SKILL {
        SkillId: (1u64 << 28) | 10_199,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16260.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    let stage = |id: u32| (1u64 << 28) | u64::from(id);

    for expected in [10_100, 10_101, 10_102, 10_103, 10_100] {
        client.send(cast()).await;
        assert_eq!(
            client.receive_next::<S_ACTION_STAGE>().await.SkillId,
            stage(expected),
            "expected combo step {expected}"
        );
    }

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn skill_window_lists_are_answered_over_encrypted_transport() {
    let db = test_store(Path::new(":memory:"));
    let (address, server) = host_test_world(db, Arc::default(), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // The client asks for these lists at login and whenever the skill window opens.
    for request in [
        opcode::C_RQ_SKILL_POLISHING_LIST,
        opcode::C_RQ_SKILL_POLISHING_EXP_INFO,
        opcode::C_CLASS_ENHANCE_SKILL_LIST,
    ] {
        client.write(frame(request, &[]).unwrap()).await;
    }
    let polishing = client.receive::<S_RP_SKILL_POLISHING_LIST>().await;
    assert!(polishing.Options.is_empty() && polishing.Levels.is_empty());
    let exp = client.receive::<S_RP_SKILL_POLISHING_EXP_INFO>().await;
    assert_eq!((exp.Level, exp.Exp), (1, 0));
    let enhance = client.receive::<S_CLASS_ENHANCE_SKILL_LIST>().await;
    assert!(enhance.Skills.is_empty());
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn contact_area_at_cast_start_does_not_hit_a_target_in_skill_range() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    // The target stands 70 units ahead: inside the punch's 80-unit area, outside the
    // radius-1 contact area every Brawler punch opens with at t=0.
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16330.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101,
            "SkillId": 10100,
            "AttackRange": 80.0,
            "AttackAngle": 160.0,
            "StageDurationsMs": [600],
            "TotalAtk": 10.0,
            "Impacts": [
                {"DelayMs": 0, "Power": 4.0,
                 "Areas": [{"Radius": 1.0, "Angle": 360.0, "MaxTargets": 20, "Atk": 0.4}]},
                {"DelayMs": 250, "Power": 10.0,
                 "Areas": [{"Radius": 80.0, "Angle": 160.0, "MaxTargets": 10, "Atk": 1.0}]}
            ]
        }]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mob = client.receive::<S_SPAWN_NPC>().await;

    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16330.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            Target: mob.GameId,
            ..Default::default()
        })
        .await;
    client.receive_next::<S_ACTION_STAGE>().await;
    let started = std::time::Instant::now();
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, mob.GameId);
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "the first hit landed {:?} after the action started",
        started.elapsed()
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn projectile_hits_the_first_npc_on_its_path_when_it_arrives() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    // One mob 250 units to the side, closer than the one 300 units ahead on the aim line.
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16260.0\t1503.0\t-4410.0\n\
         5\t827\t5017\t16560.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    // A Fireball-like skill: its only area is the flight range around the caster.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101,
            "SkillId": 10100,
            "AttackRange": 465.0,
            "AttackAngle": 360.0,
            "StageDurationsMs": [939],
            "TotalAtk": 10.0,
            "Impacts": [{"DelayMs": 636, "Power": 10.0,
                "Areas": [{"Radius": 465.0, "Angle": 360.0, "MaxTargets": 1, "Atk": 1.0}]}],
            "Projectile": {"Speed": 930.0, "Range": 465.0, "Radius": 45.0, "LaunchDelayMs": 136}
        }]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut mobs = [
        client.receive::<S_SPAWN_NPC>().await,
        client.receive::<S_SPAWN_NPC>().await,
    ];
    mobs.sort_by(|a, b| a.X.total_cmp(&b.X));
    let [side, ahead] = mobs.map(|mob| mob.GameId);

    let fire = |x: f32, y: f32| C_START_INSTANCE_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        Endpoints: vec![SkillEndpoint {
            X: x,
            Y: y,
            Z: -4380.0,
        }],
        ..Default::default()
    };
    client.send(fire(16700.0, 1253.0)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    let started = std::time::Instant::now();
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, ahead);
    // Launch (136 ms) and 300 units at 930 units per second.
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "the projectile landed {:?} after the cast",
        started.elapsed()
    );

    client.send(fire(16260.0, 1700.0)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(
        client.receive_next::<S_EACH_SKILL_RESULT>().await.Target,
        side
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn skill_without_destination_starts_where_the_client_stands() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101,
            "SkillId": 70100,
            "IsNonDamaging": true,
            "MovesCaster": true,
            "RootMotionDistance": -200.0,
            "StageDurationsMs": [757],
            "StageAnimSeqs": [[{"DurationMs": 757, "XyRate": 2.0, "ZRate": 1.0, "Distance": -100.0}]]
        }]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // A Backstep arrives with a zero destination, a little ahead of the last reported position
    // and facing the other way.
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 70100,
            Heading: 32_480,
            X: 16_313.0,
            Y: 1_249.0,
            Z: -4_410.0,
            Moving: true,
            ..Default::default()
        })
        .await;
    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(
        (stage.X, stage.Y, stage.Heading),
        (16_313.0, 1_249.0, 32_480)
    );
    // The stage names where the Backstep ends and leaves the motion to the animation.
    assert!(stage.AnimSeq.is_empty());
    assert!(
        (stage.DestX - 16_513.0).abs() < 5.0,
        "the stage ends at {}",
        stage.DestX
    );
    let end = client.receive_next::<S_ACTION_END>().await;
    // 200 units backwards from a heading of about 178 degrees.
    assert!(
        (end.X - 16_513.0).abs() < 5.0,
        "the action ended at {}",
        end.X
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn manual_skills_require_learning_and_deduct_cost() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("class_skills.json"),
        r#"{
            "0": [
                {"RequiredLevel": 1, "SkillId": 10100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 0},
                {"RequiredLevel": 2, "SkillId": 20100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": false, "Cost": 35, "PrevSkillId": 0},
                {"RequiredLevel": 3, "SkillId": 20200, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": false, "Cost": 10, "PrevSkillId": 20100}
            ]
        }"#,
    )
    .unwrap();
    {
        let mut store = db.lock();
        let mut prog = store.progression(1).unwrap().unwrap();
        prog.level = 2;
        prog.money = 20;
        store.save_progression(1, prog).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Level 2 manual skill 20100 is not auto-granted on login, only starter skill 10100.
    client
        .write(frame(opcode::C_SKILL_LEARN_LIST, &[]).unwrap())
        .await;
    let list = client.receive::<S_SKILL_LEARN_LIST>().await;
    assert_eq!(list.Skills.len(), 2);
    assert!(
        list.Skills
            .iter()
            .any(|entry| entry.Id == 20200 && !entry.Available)
    );
    assert_eq!(
        (
            list.Skills[0].Id,
            list.Skills[0].Cost,
            list.Skills[0].Available
        ),
        (20100, 35, true)
    );

    // Unaffordable learn request is rejected and leaves balance and learned skills unchanged.
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 20100,
            Active: true,
            ..Default::default()
        })
        .await;
    assert!(!client.receive::<S_SKILL_LEARN_RESULT>().await.Success);
    assert_eq!(Store::open(&path).unwrap().money(1).unwrap(), 20);
    assert!(
        Store::open(&path)
            .unwrap()
            .learned_skills(1)
            .unwrap()
            .is_empty()
    );

    // Once affordable, learning succeeds and deducts the exact authored cost once.
    {
        let mut store = db.lock();
        let mut prog = store.progression(1).unwrap().unwrap();
        prog.money = 100;
        store.save_progression(1, prog).unwrap();
    }
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 20100,
            Active: true,
            ..Default::default()
        })
        .await;
    let result = client.receive::<S_SKILL_LEARN_RESULT>().await;
    assert!(result.Success && !result.Forced);
    assert_eq!((result.OldSkill, result.NewSkill), (0, 20100));
    let skill_list = client.receive::<S_SKILL_LIST>().await;
    assert!(skill_list.Skills.iter().any(|s| s.Id == 20100));
    client.expect(opcode::S_INVEN_USERDATA).await;
    assert_eq!(client.receive::<S_ITEMLIST>().await.Money, 65);
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client.expect(opcode::S_CREST_INFO).await;
    assert_eq!(Store::open(&path).unwrap().money(1).unwrap(), 65);

    // A replay must not insert a second shortcut or charge twice.
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 20100,
            Active: true,
            ..Default::default()
        })
        .await;
    assert!(!client.receive::<S_SKILL_LEARN_RESULT>().await.Success);
    assert_eq!(Store::open(&path).unwrap().money(1).unwrap(), 65);
    client
        .send(C_CHAT {
            Message: "!level 3".into(),
            Channel: 0,
        })
        .await;
    client.receive_next::<S_CHAT>().await;
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 20200,
            Active: true,
            ..Default::default()
        })
        .await;
    let upgraded = client.receive::<S_SKILL_LEARN_RESULT>().await;
    assert!(upgraded.Success && !upgraded.Forced);
    assert_eq!((upgraded.OldSkill, upgraded.NewSkill), (20100, 20200));
    let list = client.receive::<S_SKILL_LIST>().await;
    assert!(list.Skills.iter().any(|s| s.Id == 20200 && s.Active));
    assert!(!list.Skills.iter().any(|s| s.Id == 20100));
    client.expect(opcode::S_INVEN_USERDATA).await;
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client.expect(opcode::S_CREST_INFO).await;
    assert_eq!(Store::open(&path).unwrap().money(1).unwrap(), 55);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn passive_cooldown_resets_show_the_native_crest_banner() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    for (name, data) in [
        (
            "class_skills.json",
            r#"{"0":[{"SkillId":10002,"IsActive":false,"RequiredLevel":1,"Race":-1,"Gender":-1}]}"#,
        ),
        (
            "player_skills.json",
            r#"[
            {"TemplateId":10101,"SkillId":10100,"Categories":[1013],"CooldownMs":1000,"IsNonDamaging":true,"StageDurationsMs":[100]},
            {"TemplateId":10101,"SkillId":10200,"Categories":[2000],"CooldownMs":5000,"IsNonDamaging":true,"StageDurationsMs":[100]}]"#,
        ),
        // Casting a category 1013 skill resets the cooldown of category 2000 skills.
        (
            "passivities.json",
            r#"[{"Id":10002,"Type":76,"Method":2,"Value":2000,"Condition":0,"SkillCategory":1013}]"#,
        ),
    ] {
        std::fs::write(temp.path().join(name), data).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |skill: u64| C_START_SKILL {
        SkillId: (1 << 28) | skill,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(10200)).await;
    let started = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(started.Milliseconds, 5000);
    client.receive_next::<S_ACTION_END>().await;

    client.send(cast(10100)).await;
    assert_eq!(
        client
            .receive_next::<S_START_COOLTIME_SKILL>()
            .await
            .Milliseconds,
        1000
    );
    let reset = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!((reset.SkillId, reset.Milliseconds), (started.SkillId, 0));
    let banner = client.receive::<S_CREST_MESSAGE>().await;
    assert_eq!((banner.Type, banner.SkillId), (6, 10200));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn level_up_announces_granted_skills_so_the_client_fills_the_hotbar() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("class_skills.json"),
        r#"{
            "0": [
                {"RequiredLevel": 1, "SkillId": 10100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 0},
                {"RequiredLevel": 2, "SkillId": 10200, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 10100},
                {"RequiredLevel": 2, "SkillId": 30100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 0},
                {"RequiredLevel": 2, "SkillId": 40100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": false, "Cost": 35, "PrevSkillId": 0},
                {"RequiredLevel": 2, "SkillId": 150002, "IsActive": false, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 0}
            ]
        }"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    client
        .send(C_CHAT {
            Message: "!level 2".into(),
            Channel: 0,
        })
        .await;
    let mut learned = Vec::new();
    let mut listed = None;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_SKILL_LEARN_RESULT => {
                assert!(listed.is_none(), "learn results precede the skill list");
                let result = S_SKILL_LEARN_RESULT::decode(&packet).unwrap();
                assert!(result.Success && !result.Forced);
                learned.push((result.OldSkill, result.NewSkill));
            }
            opcode::S_SKILL_LIST => listed = Some(S_SKILL_LIST::decode(&packet).unwrap()),
            opcode::S_CHAT => break,
            _ => {}
        }
    }
    learned.sort_unstable();
    // The new rank replaces rank 1 on the hotbar; the new skill takes a free slot. Passive and
    // manually learned skills are not announced.
    assert_eq!(learned, [(0, 30100), (10100, 10200)]);
    let listed = listed.expect("the skill list follows the level-up");
    assert!(listed.Skills.iter().any(|skill| skill.Id == 10200));
    drop(client);
    server.await.unwrap();
}

#[test]
fn shield_barrage_speed_is_local_to_its_skill_category() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[
 {"Id":201550,"DurationMs":10000,"AttackSpeedBonus":20,"BySkillCategory":[2018]},
 {"Id":20,"AttackSpeedBonus":10,"BySkillCategory":[11,12]},
 {"Id":30,"AttackSpeedBonus":5}
 ]"#,
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    assert_eq!(catalog.attack_speed_for(201550, &[]), 0);
    assert_eq!(catalog.attack_speed_for(201550, &[2001, 11]), 0);
    assert_eq!(catalog.attack_speed_for(201550, &[11, 2018]), 20);
    assert_eq!(catalog.attack_speed_for(20, &[12]), 10);
    assert_eq!(catalog.attack_speed_for(30, &[]), 5);
}

#[tokio::test]
async fn locking_onto_a_player_tells_that_player() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.receive_next::<S_SPAWN_USER>().await;
    let skill = (1u64 << 28) | 10100;
    alice
        .send(C_CAN_LOCKON_TARGET {
            Target: online::game_id(2),
            Unk: 3,
            SkillId: skill,
        })
        .await;
    assert!(alice.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    let locked = boris.receive_next::<S_LOCKON_YOU>().await;
    assert_eq!((locked.Source, locked.SkillId), (online::game_id(1), skill));
    drop((alice, boris));
    server.await.unwrap();
}

/// Hits one mob with two slices of the same punch, whose `Targeting@id`s are `ids`, and
/// counts the hit results of the cast.
async fn punch_hits(ids: [i32; 2]) -> usize {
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
         5\t827\t5017\t16330.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    // Brawler punches author an on-hit effect, which used to switch the per-cast check off.
    std::fs::write(
        temp.path().join("player_skills.json"),
        format!(
            r#"[{{
            "TemplateId": 10101, "SkillId": 10100, "AttackRange": 80.0, "AttackAngle": 160.0,
            "StageDurationsMs": [500], "TotalAtk": 10.0,
            "SelfAbnormalities": [{{"DelayMs": 0, "AbnormalityId": 10153060, "OnHit": true}}],
            "Impacts": [
                {{"DelayMs": 0, "Power": 4.0, "SuperArmorReflect": true,
                  "Areas": [{{"Radius": 200.0, "Angle": 360.0, "MaxTargets": 20, "Atk": 0.4}}]}},
                {{"DelayMs": 150, "Power": 10.0, "TargetingId": {},
                  "Areas": [{{"Radius": 120.0, "Angle": 160.0, "MaxTargets": 10, "Atk": 1.0}}]}},
                {{"DelayMs": 200, "Power": 10.0, "TargetingId": {},
                  "Areas": [{{"Radius": 120.0, "Angle": 160.0, "MaxTargets": 10, "Atk": 1.0}}]}}
            ]
        }}]"#,
            ids[0], ids[1]
        ),
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mob = client.receive::<S_SPAWN_NPC>().await;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16330.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            Target: mob.GameId,
            ..Default::default()
        })
        .await;
    let mut hits = 0;
    loop {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_EACH_SKILL_RESULT::OPCODE => {
                let hit = S_EACH_SKILL_RESULT::decode(&frame).unwrap();
                assert!(hit.Value > 0, "the super-armor reflection struck as a hit");
                hits += 1;
            }
            S_ACTION_END::OPCODE => break,
            _ => {}
        }
    }
    drop(client);
    server.await.unwrap();
    hits
}

#[tokio::test]
async fn slices_sharing_a_targeting_id_strike_a_target_once() {
    assert_eq!(punch_hits([1, 1]).await, 1);
}

#[tokio::test]
async fn independent_targetings_each_strike() {
    assert_eq!(punch_hits([-1, -1]).await, 2);
    assert_eq!(punch_hits([1, 2]).await, 2);
}
