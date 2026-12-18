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
        r#"[{"Id":90300,"DurationMs":180000,"StatEffects":[{"Type":25,"Method":2,"Value":30}]}]"#,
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

    // Warrior RE follows combat/resources/stamina.tsv: 1,500 maximum, 10 % per one-second tick.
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
    // Like the historical server, the class speed passive is a peace bonus: combat drops it.
    assert_eq!(
        client.receive::<S_PLAYER_STAT_UPDATE>().await.RunSpeedBonus,
        0
    );
    client.expect(opcode::S_ACTION_STAGE).await;
    assert!(client.receive::<S_EACH_SKILL_RESULT>().await.Value >= 1235);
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
