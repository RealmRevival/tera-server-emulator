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
         "SelfAbnormalities":[{"AbnormalityId":101700,"DelayMs":0,"OnHit":true}]},
        {"TemplateId":10101,"SkillId":180100,"AttackRange":150,"AttackAngle":90,"HpCost":74}
    ]"#,
    )
    .unwrap();
    std::fs::write(temp.path().join("abnormalities.json"), r#"[
        {"Id":101700,"DurationMs":10000,"StackTriggers":[{"AbnormalityId":61001,"Threshold":14,"Method":1}]},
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

/// The stamina a Warrior should have.
struct Pool {
    left: i32,
    ticks: u32,
    /// Before the first roll was sent, with which the clock of the recovery starts.
    spent_at: tokio::time::Instant,
}

impl Pool {
    /// The next frame that is not a recovery. Each of those gives 150, and not before its
    /// second is over.
    async fn next(&mut self, client: &mut TestClient) -> Vec<u8> {
        loop {
            let packet = client.read().await;
            if field_u16(&packet, 2).unwrap() != opcode::S_PLAYER_CHANGE_STAMINA {
                return packet;
            }
            let update = S_PLAYER_CHANGE_STAMINA::decode(&packet).unwrap();
            if update.Current < self.left {
                return packet;
            }
            self.left = (self.left + 150).min(1500);
            self.ticks += 1;
            assert_eq!(update.Current, self.left);
            assert!(self.spent_at.elapsed() >= Duration::from_secs(self.ticks.into()));
        }
    }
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
            {"TemplateId":10701,"SkillId":20100,"StaminaCost":500,"IsNonDamaging":true,"StageDurationsMs":[20]},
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
    // The recovery runs on its own clock from the first roll on, not on that of a skill, so on a
    // slow machine it comes between the rolls.
    let mut pool = Pool {
        left: 1500,
        ticks: 0,
        spent_at: tokio::time::Instant::now(),
    };
    let mut rolls = 0;
    loop {
        client.send(cast(20_100)).await;
        let answer = pool.next(&mut client).await;
        if field_u16(&answer, 2).unwrap() == opcode::S_CANNOT_START_SKILL {
            let refused = S_CANNOT_START_SKILL::decode(&answer).unwrap();
            assert_eq!(refused.SkillId, (1u64 << 28) | 20_100);
            break;
        }
        let update = S_PLAYER_CHANGE_STAMINA::decode(&answer).unwrap();
        pool.left -= 500;
        assert!(pool.left >= 0, "a roll nobody could pay");
        assert_eq!(
            (update.Current, update.Max, update.MaxBonus),
            (pool.left, 1500, 0)
        );
        for expected in [opcode::S_ACTION_STAGE, opcode::S_ACTION_END] {
            let packet = pool.next(&mut client).await;
            assert_eq!(field_u16(&packet, 2).unwrap(), expected);
        }
        rolls += 1;
    }
    assert!(pool.left < 500 && rolls >= 3, "{rolls} rolls");
    client.send(cast(10_100)).await;
    let stance = pool.next(&mut client).await;
    assert_eq!(field_u16(&stance, 2).unwrap(), opcode::S_USER_STATUS);
    let stats = S_PLAYER_STAT_UPDATE::decode(&pool.next(&mut client).await).unwrap();
    assert_eq!((stats.RunSpeedBonus, stats.Stamina), (30, pool.left));
    let stage = pool.next(&mut client).await;
    assert_eq!(field_u16(&stage, 2).unwrap(), opcode::S_ACTION_STAGE);
    let recovery = client.receive_next::<S_PLAYER_CHANGE_STAMINA>().await;
    assert_eq!((recovery.Current, recovery.MaxBonus), (pool.left + 150, 0));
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
    db.lock().activate_crests(1, &[9002, 9003]).unwrap();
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
        // 1,001 x 3 x 1.58 and (161 + 1) x 1.3: gear starts at 1, and no level part is added.
        (4744, 210, 50)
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
    // The class speed passive is a peace bonus: combat drops it.
    assert_eq!(
        client.receive::<S_PLAYER_STAT_UPDATE>().await.RunSpeedBonus,
        0
    );
    client.expect(opcode::S_ACTION_STAGE).await;
    assert!(client.receive::<S_EACH_SKILL_RESULT>().await.Value >= 1235);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn glyphs_waive_costs_speed_up_a_skill_and_stretch_its_debuff() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "player_skills.json",
        r#"[
            {"TemplateId":10101,"SkillId":180100,"IsNonDamaging":true,"HpCost":500,"StageDurationsMs":[100]},
            {"TemplateId":10101,"SkillId":10100,"Categories":[1013],"MpCost":100,"StaminaCost":500,
             "CooldownMs":60000,"StageDurationsMs":[150],"AttackRange":150,"AttackAngle":90,
             "TargetAbnormalities":[{"AbnormalityId":900,"DelayMs":0}]}
        ]"#,
    );
    let grants: Vec<String> = (1..=6)
        .map(|id| {
            format!(
                r#"{{"SkillId":{id},"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true}}"#
            )
        })
        .collect();
    write(
        "class_skills.json",
        &format!(r#"{{"0":[{}]}}"#, grants.join(",")),
    );
    write(
        "passivities.json",
        r#"[
            {"Id":1,"Type":211,"Method":0,"Value":0.0,"Condition":0,"SkillCategory":1013},
            {"Id":2,"Type":212,"Method":0,"Value":0.0,"Condition":0,"SkillCategory":1013},
            {"Id":3,"Type":82,"Method":2,"Value":-100.0,"Condition":0,"SkillCategory":1013},
            {"Id":4,"Type":218,"Method":3,"Value":1.5,"Condition":0,"SkillCategory":1013},
            {"Id":5,"Type":158,"Method":2,"Value":40.0,"Condition":25,"SkillCategory":1013},
            {"Id":6,"Type":163,"Method":3,"Value":1.5,"Condition":25,"SkillCategory":1013,"AbnormalityKind":7}
        ]"#,
    );
    write(
        "abnormalities.json",
        r#"[{"Id":900,"DurationMs":10000,"Kind":7,"StatEffects":[]}]"#,
    );
    write(
        "npcs.tsv",
        concat!(
            "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
            "\n"
        ),
    );
    write("spawns.tsv", "header\n5\t9\t92\t16300\t1253\t-4410\n");
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let target = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(180100)).await;
    assert_eq!(
        client.receive_next::<S_CREATURE_CHANGE_HP>().await.Diff,
        -500
    );
    client.receive_next::<S_ACTION_END>().await;

    client.send(cast(10100)).await;
    // The banners for "no cooldown" and "no MP cost".
    for kind in [6, 7] {
        let banner = client.receive_next::<S_CREST_MESSAGE>().await;
        assert_eq!((banner.Type, banner.SkillId), (kind, 10100));
    }
    let stamina = client.receive_next::<S_PLAYER_CHANGE_STAMINA>().await;
    assert_eq!(stamina.Current, 1_100, "500 RE less 100");
    assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.5);
    let debuff = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((debuff.Target, debuff.Duration), (target, 15_000));
    let healed = loop {
        let hp = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
        if hp.Target == player_game_id(1) {
            break hp;
        }
    };
    assert_eq!(healed.Diff, 40);
    client.receive_next::<S_ACTION_END>().await;
    // Without its cooldown the skill is ready again.
    client.send(cast(10100)).await;
    assert_eq!(client.receive_next::<S_CREST_MESSAGE>().await.Type, 6);
    client.receive_next::<S_ACTION_STAGE>().await;
    drop(client);
    server.await.unwrap();
}

/// #26: hits of the Lancer's combo load an effect of its own, which speeds up the next Shield
/// Barrage (skill category 2018) alone and is used up by it.
#[tokio::test]
async fn combo_hits_speed_up_the_next_shield_barrage_only() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    for (name, text) in [
        (
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":150,"AttackAngle":90,"Categories":[1001],
                 "SelfAbnormalities":[{"AbnormalityId":201500,"DelayMs":0,"OnHit":true}]},
                {"TemplateId":10101,"SkillId":180100,"AttackRange":150,"AttackAngle":90,"Categories":[2018]}]"#,
        ),
        (
            "abnormalities.json",
            r#"[{"Id":201500,"DurationMs":10000,"IsBuff":true,"Kind":70,"Level":1,
                 "StackTriggers":[{"AbnormalityId":201550,"Threshold":8,"Method":1}]},
                {"Id":201550,"DurationMs":10000,"IsBuff":true,"Kind":70,"Level":2,
                 "AttackSpeedBonus":20,"BySkillCategory":[2018]}]"#,
        ),
        (
            "npcs.tsv",
            "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\n",
        ),
        ("spawns.tsv", "header\n5\t9\t92\t16340\t1253\t-4410\n"),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    // Eight stacks load it.
    for _ in 1..=8 {
        client.send(cast(10100)).await;
        assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.0);
        client.receive_next::<S_ACTION_END>().await;
    }
    // The combo itself stays as fast as it was.
    client.send(cast(10100)).await;
    assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.0);
    client.receive_next::<S_ACTION_END>().await;
    client.send(cast(180100)).await;
    assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.2);
    while client.receive_next::<S_ABNORMALITY_END>().await.Id != 201550 {}
    client.send(cast(180100)).await;
    assert_eq!(client.receive_next::<S_ACTION_STAGE>().await.Speed, 1.0);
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
