// SPDX-License-Identifier: AGPL-3.0-only
//! Damage between monsters and players: resistances, levels and class ratios.

use super::*;

/// The next hit on `player`, without the critical share of its power.
async fn plain_hit(client: &mut TestClient, player: u64) -> i64 {
    loop {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Target == player && !hit.Crit {
            return hit.Value;
        }
    }
}

#[tokio::test]
async fn magical_defence_softens_the_magical_attack_of_a_monster() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (101,1,299002,0,0,1);",
        )
        .unwrap();
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "equipment_stats.json",
        r#"[{"ItemId":299002,"PhysicalDefence":900000,"MagicalDefence":300000,"ItemLevel":1}]"#,
    );
    write(
        "item_metadata.json",
        r#"{"equipment":{"299002":1},"cooldowns":{},"categories":{"299002":"bodyLeather"}}"#,
    );
    // This template has 900,000 magical attack and no physical attack.
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":2054,"TemplateId":1001},"Name":"Caster","Level":1,
             "MaxHp":5000,"Behavior":{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
             "AttackCooldownMs":500},
             "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":2054,"TemplateId":1001,"Skills":[{"SkillId":1101,"DurationMs":700,
             "AttackRange":250.0,"TypeFactors":{"Physical":5.0,"Magical":2.0,"DamageType":"Magical"},
             "Impacts":[{"DelayMs":0,"Power":26.0,"Areas":[{"Radius":250.0}]}]}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let player = player_game_id(1);
    // 26 / ((1 + 1) x 1.3 defence) = 10, times 1 + 2 x 900,000 / 100,000, times 1.22 for a
    // Warrior.
    assert_eq!(plain_hit(&mut client, player).await, 231);
    client
        .send(C_USE_ITEM {
            ItemId: 299002,
            DbId: 101,
            ..Default::default()
        })
        .await;
    let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(stats.DefenseMagical, 300_000);
    // 300,000 magical defence leaves a quarter of the 18; physical defence is no help. Hits from
    // before may still be queued.
    let softened = loop {
        let hit = plain_hit(&mut client, player).await;
        if hit != 231 {
            break hit;
        }
    };
    assert_eq!(softened, 67);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn levels_and_class_ratios_count_against_a_boss_in_both_directions() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    // An elite monster with 100 defence.
    write(
        "npcs.tsv",
        "header\n9\t92\t31\t4\t100000000\t1\t0\tBoss\t0\t0\t0\t0\t0\t0\t0\t100\t0\t0\t0\t0\t\t0\t0\t0\t0\t0\t1\n",
    );
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":92},"Name":"Boss","Level":4,
             "MaxHp":100000000,"Behavior":{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
             "AttackCooldownMs":500},
             "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":9,"TemplateId":92,"Skills":[{"SkillId":1101,"DurationMs":700,
             "AttackRange":250.0,"Impacts":[{"DelayMs":0,"Power":260.0,"Areas":[{"Radius":250.0}]}]}]}]"#,
    );
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
             "StageDurationsMs":[100],
             "Impacts":[{"DelayMs":0,"Power":1000.0,"Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let player = player_game_id(1);
    // 260 / 2.6 = 100, 9% more from three levels above, times 1.34 for a Warrior.
    assert_eq!(plain_hit(&mut client, player).await, 146);
    client
        .send(C_START_SKILL {
            SkillId: (1 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16280.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    let hit = loop {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Target != player {
            break hit;
        }
    };
    // 3 x 1.58 x 1,000 / 100 = 47.4, 9% less, times 1.44 at level 1.
    assert_eq!(hit.Value, if hit.Crit { 124 } else { 62 });
    drop(client);
    server.await.unwrap();
}
