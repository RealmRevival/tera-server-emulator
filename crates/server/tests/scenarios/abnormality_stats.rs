// SPDX-License-Identifier: AGPL-3.0-only
//! What running abnormalities do to stats, skill costs, locked skills and incoming attacks.

use super::*;

fn cast(id: u64) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    }
}

/// Puts abnormality `id` on the player for `ms` milliseconds.
async fn afflict(client: &mut TestClient, id: u32, ms: u32) {
    client
        .send(C_CHAT {
            Channel: 0,
            Message: format!("/@abnormality {id} {ms}"),
        })
        .await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, id);
}

/// A world without monsters whose catalog holds `files`.
async fn world(
    temp: &tempfile::TempDir,
    files: &[(&str, &str)],
) -> (TestClient, tokio::task::JoinHandle<()>) {
    let db = test_store(&temp.path().join("test.db"));
    for (name, text) in files {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    (TestClient::connect(address, "first", 1).await, server)
}

#[tokio::test]
async fn a_percent_buff_takes_its_share_of_the_own_stat_without_passivities() {
    let temp = tempfile::tempdir().unwrap();
    let (mut client, server) = world(
        &temp,
        &[
            (
                "class_skills.json",
                r#"{"0":[{"SkillId":1,"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true}]}"#,
            ),
            (
                "passivities.json",
                r#"[{"Id":1,"Type":3,"Method":2,"Value":120.0,"Condition":0}]"#,
            ),
            (
                "abnormalities.json",
                r#"[{"Id":700,"DurationMs":60000,"IsBuff":true,"StatEffects":[
                    {"Type":3,"Method":2,"Value":5.0},
                    {"Type":3,"Method":3,"Value":1.5},
                    {"Type":14,"Method":3,"Value":2.0}]}]"#,
            ),
        ],
    )
    .await;
    // A Warrior's own power is 58, the passivity adds 120.
    assert_eq!((client.stats.Power, client.stats.PowerBonus), (58, 120));
    assert_eq!(client.stats.ResistWeakening, 41.0);
    afflict(&mut client, 700, 60_000).await;
    let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    // 120 + 5 + 50% of 58, not of 183.
    assert_eq!((stats.Power, stats.PowerBonus), (58, 154));
    assert!((stats.ResistWeakeningBonus - 41.0).abs() < 0.01);
    assert_eq!(stats.ResistStunBonus, 0.0);
    drop(client);
    server.await.unwrap();
}

/// #47: what a buff adds is a bonus on top, what armour adds belongs to the maximum.
#[tokio::test]
async fn armour_raises_the_mp_maximum_and_only_a_buff_shows_as_a_bonus() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,299002,14,3,1);",
        )
        .unwrap();
    for (name, text) in [
        (
            "item_metadata.json",
            r#"{"equipment":{"299002":50},"cooldowns":{},"categories":{"299002":"bodyMail"},
                "passivities":{"299002":[1]}}"#,
        ),
        (
            "passivities.json",
            r#"[{"Id":1,"Type":2,"Method":2,"Value":55.0,"Condition":0}]"#,
        ),
        (
            "abnormalities.json",
            r#"[{"Id":700,"DurationMs":60000,"IsBuff":true,"StatEffects":[
                {"Type":2,"Method":2,"Value":200.0}]}]"#,
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!((client.stats.MaxMp, client.stats.MpBonus), (1_355, 0));
    afflict(&mut client, 700, 60_000).await;
    let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!((stats.MaxMp, stats.MpBonus), (1_555, 200));
    drop(client);
    server.await.unwrap();
}

/// The client takes the player's state from every stat update, as from `S_USER_STATUS`.
#[tokio::test]
async fn every_stat_update_says_whether_the_player_fights() {
    let temp = tempfile::tempdir().unwrap();
    let (mut client, server) = world(
        &temp,
        &[
            (
                "abnormalities.json",
                r#"[{"Id":700,"DurationMs":60000,"IsBuff":true,"StatEffects":[
                        {"Type":3,"Method":2,"Value":5.0}]},
                    {"Id":701,"DurationMs":60000,"IsBuff":true,"StatEffects":[
                        {"Type":4,"Method":2,"Value":5.0}]}]"#,
            ),
            (
                "player_skills.json",
                r#"[{"TemplateId":10101,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[100]}]"#,
            ),
        ],
    )
    .await;
    assert_eq!(client.stats.Status, 0);
    afflict(&mut client, 700, 60_000).await;
    let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!((stats.PowerBonus, stats.Status), (5, 0));

    client.attack(cast(10100)).await;
    assert_eq!(client.receive_next::<S_USER_STATUS>().await.Status, 1);
    afflict(&mut client, 701, 60_000).await;
    let stats = loop {
        let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
        assert_eq!(stats.Status, 1);
        if stats.EnduranceBonus == 5 {
            break stats;
        }
    };
    assert_eq!(stats.PowerBonus, 5);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn only_the_newest_mp_cost_abnormality_counts_and_only_for_its_skills() {
    let temp = tempfile::tempdir().unwrap();
    let (mut client, server) = world(
        &temp,
        &[
            (
                "player_skills.json",
                r#"[{"TemplateId":10101,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[50],
                     "Categories":[1004,9999],"MpCost":100},
                    {"TemplateId":10101,"SkillId":10200,"IsNonDamaging":true,"StageDurationsMs":[50],
                     "Categories":[1005,9999],"MpCost":100}]"#,
            ),
            (
                "abnormalities.json",
                r#"[{"Id":801,"DurationMs":60000,"IsBuff":true,"BySkillCategory":[1004],
                     "SkillEffects":[{"Type":230,"Method":2,"Value":-60.0}],
                     "TooltipValues":[{"EffectType":230,"Value":-60.0}]},
                    {"Id":802,"DurationMs":60000,"IsBuff":true,"BySkillCategory":[1004],
                     "SkillEffects":[{"Type":230,"Method":3,"Value":0.5}],
                     "TooltipValues":[{"EffectType":230,"Value":0.5}]}]"#,
            ),
        ],
    )
    .await;
    async fn cost(client: &mut TestClient, skill: u64) -> i32 {
        tokio::time::sleep(Duration::from_millis(150)).await;
        client.send(cast(skill)).await;
        loop {
            let change = client.receive_next::<S_PLAYER_CHANGE_MP>().await;
            // Recovery ticks come in between.
            if change.Diff < 0 {
                return -change.Diff;
            }
        }
    }
    assert_eq!(cost(&mut client, 10100).await, 100);
    afflict(&mut client, 801, 60_000).await;
    assert_eq!(cost(&mut client, 10100).await, 40);
    assert_eq!(cost(&mut client, 10200).await, 100);
    afflict(&mut client, 802, 60_000).await;
    assert_eq!(cost(&mut client, 10100).await, 50);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_locked_skill_works_only_while_an_abnormality_unlocks_its_category() {
    // Master's Leash (category 2023).
    const LOCKED: u32 = 2023;
    let temp = tempfile::tempdir().unwrap();
    let (mut client, server) = world(
        &temp,
        &[
            (
                "player_skills.json",
                r#"[{"TemplateId":10101,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[50],
                     "Categories":[2023,9999]}]"#,
            ),
            (
                "abnormalities.json",
                r#"[{"Id":201000,"DurationMs":60000,"IsBuff":true,"BySkillCategory":[2023],
                     "TooltipValues":[{"EffectType":209,"Value":0.0}]}]"#,
            ),
        ],
    )
    .await;
    assert!(client.locked.contains(&LOCKED));
    client.send(cast(10100)).await;
    assert_eq!(
        client.receive_next::<S_CANNOT_START_SKILL>().await.SkillId,
        (1u64 << 28) | 10100
    );

    // The skill it unlocks ends it.
    afflict(&mut client, 201_000, 60_000).await;
    let notice = client.receive_next::<S_SKILL_CATEGORY>().await;
    assert_eq!((notice.Category, notice.Enabled), (LOCKED, true));
    client.send(cast(10100)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        (1u64 << 28) | 10100
    );

    assert_eq!(client.receive_next::<S_ABNORMALITY_END>().await.Id, 201_000);
    let notice = client.receive_next::<S_SKILL_CATEGORY>().await;
    assert_eq!((notice.Category, notice.Enabled), (LOCKED, false));
    client.send(cast(10100)).await;
    client.receive_next::<S_CANNOT_START_SKILL>().await;
    drop(client);
    server.await.unwrap();
}

const STUN: u32 = 900;
const SLOW: u32 = 901;
const WARD: u32 = 500;

/// What three bites of a wolf did to a player with an immunity.
#[derive(Debug, Default)]
struct Bitten {
    attacks: usize,
    /// HP change of every bite that landed.
    changes: Vec<i64>,
    begun: std::collections::BTreeSet<u32>,
}

/// Lets an aggressive wolf, whose bite stuns and slows, bite a player who carries an immunity
/// with the bit mask `mask`. The wolf waits out of reach until the immunity has begun.
async fn bitten(mask: u32) -> Bitten {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "gameplay.json",
        r#"{"Npcs":[{
            "Npc": {"HuntingZoneId": 9, "TemplateId": 502},
            "Name": "Fierce Wolf", "Level": 5, "MaxHp": 5000,
            "Behavior": {"Aggressive": true, "AggroRadius": 300.0, "AttackRange": 250.0,
                "AttackDamage": 60, "AttackCooldownMs": 200},
            "Spawns": [{"ZoneId": 5, "X": 17260.0, "Y": 1253.0, "Z": -4410.0}]
        }]}"#,
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId": 9, "TemplateId": 502, "Skills": [{"SkillId": 1106,
             "DurationMs": 700, "AttackRange": 250.0, "TargetAbnormalities": [
             {"DelayMs": 0, "AbnormalityId": 900, "Landing": {"Rate": 10.0}},
             {"DelayMs": 0, "AbnormalityId": 901, "Landing": {"Rate": 10.0}}]}]}]"#,
    );
    write(
        "abnormalities.json",
        &format!(
            r#"[{{"Id":{WARD},"DurationMs":60000,"IsBuff":true,"Immunity":{mask}}},
                {{"Id":{STUN},"DurationMs":500,"TooltipValues":[{{"EffectType":211,"Value":0.0}}]}},
                {{"Id":{SLOW},"DurationMs":500,"StatEffects":[{{"Type":5,"Method":3,"Value":0.5}}]}}]"#
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let player = player_game_id(1);
    afflict(&mut client, WARD, 60_000).await;
    move_to(&mut client, 17_240.0).await;
    let mut seen = Bitten::default();
    // The fourth attack begins when the third is over.
    while seen.attacks < 4 {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ACTION_STAGE => seen.attacks += 1,
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                assert_eq!(hit.Target, player);
                seen.changes.push(hit.Value);
            }
            opcode::S_ABNORMALITY_BEGIN => {
                let begin = S_ABNORMALITY_BEGIN::decode(&packet).unwrap();
                seen.begun.insert(begin.Id);
            }
            opcode::S_ABNORMALITY_END => {
                assert_ne!(S_ABNORMALITY_END::decode(&packet).unwrap().Id, WARD);
            }
            _ => {}
        }
    }
    drop(client);
    server.await.unwrap();
    seen
}

#[tokio::test]
async fn immunity_to_control_still_takes_damage_and_other_debuffs() {
    // Retaliate: "Immune to knockdown, stagger, and stuns."
    let seen = bitten(16).await;
    assert!(seen.changes.iter().any(|&damage| damage > 0), "{seen:?}");
    assert!(seen.begun.contains(&SLOW) && !seen.begun.contains(&STUN));
}

#[tokio::test]
async fn immunity_to_damage_takes_the_hit_and_its_debuffs_but_no_harm() {
    let seen = bitten(2).await;
    assert!(!seen.changes.is_empty());
    assert!(seen.changes.iter().all(|&damage| damage == 0), "{seen:?}");
    assert!(seen.begun.contains(&SLOW) && seen.begun.contains(&STUN));
}

#[tokio::test]
async fn immunity_to_attacks_lets_them_pass() {
    // Stone Skin: attacks (1) and debuffs (8).
    let seen = bitten(9).await;
    assert!(seen.changes.is_empty(), "{seen:?}");
    assert!(seen.begun.is_empty(), "{seen:?}");
}

/// For the first character: a strong hit (10100) and a weak one (10200) that put Debilitate on
/// their target for certain, a weapon with 100,000 physical attack and armour with 100,000 physical
/// resistance. The debuff lasts `duration_ms`.
pub fn strong_gear(temp: &tempfile::TempDir, duration_ms: u32) -> tera_server::Database {
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,299001,14,1,1),(101,1,299002,14,3,1);",
        )
        .unwrap();
    for (name, text) in [
        (
            "equipment_stats.json",
            r#"[{"ItemId":299001,"MinAtk":999,"MaxAtk":999,"PhysicalAttack":100000,"ItemLevel":50},
                {"ItemId":299002,"PhysicalDefence":100000,"ItemLevel":50}]"#,
        ),
        (
            "item_metadata.json",
            r#"{"equipment":{"299001":50,"299002":50},"cooldowns":{},
                "categories":{"299001":"dual","299002":"bodyLeather"}}"#,
        ),
        // Debilitate: both resistances fall by a fifth of the caster's physical one. At rate 1
        // one in twenty would be resisted.
        (
            "abnormalities.json",
            r#"[{"Id":200302,"DurationMs":DEBUFF_MS,"StatEffects":[
                {"Type":1003,"Method":2,"Value":0.0,"StatLink":{"SourceType":1003,"Ratio":-0.2}},
                {"Type":1004,"Method":2,"Value":0.0,"StatLink":{"SourceType":1003,"Ratio":-0.2}}]}]"#,
        ),
        (
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
                 "PhysicalFactor":1.0,"MagicalFactor":1.0,"DamageType":"Physical","StageDurationsMs":[100],
                 "TargetAbnormalities":[{"AbnormalityId":200302,"DelayMs":0,"Landing":{"Rate":10.0}}],
                 "Impacts":[{"DelayMs":0,"Power":10.0,"Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]},
                {"TemplateId":10101,"SkillId":10200,"AttackRange":300.0,"AttackAngle":360.0,"StageDurationsMs":[100],
                 "TargetAbnormalities":[{"AbnormalityId":200302,"DelayMs":0,"Landing":{"Rate":10.0}}],
                 "Impacts":[{"DelayMs":0,"Power":0.001,"Areas":[{"Radius":300.0,"Angle":360.0,"Atk":1.0}]}]}]"#,
        ),
    ] {
        let text = text.replace("DEBUFF_MS", &duration_ms.to_string());
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    db
}

#[tokio::test]
async fn a_linked_debuff_lowers_a_monsters_resistance_by_a_share_of_the_casters() {
    let temp = tempfile::tempdir().unwrap();
    let db = strong_gear(&temp, 60_000);
    for (name, text) in [
        (
            "npcs.tsv",
            "header\n3203\t1000\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t100\t1\n",
        ),
        ("spawns.tsv", "header\n5\t3203\t1000\t16300\t1253\t-4410\n"),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    // 1,000 x 3 x 1.58 x 10 / 100 defence, times 1.2 for the class and 1.44 for its level.
    // 100,000 physical attack add as much again, less what the 90,000 resistance of this
    // template stops, then what 70,000 do.
    for (resistance, debuff) in [
        (90_000.0, opcode::S_ABNORMALITY_BEGIN),
        (70_000.0, opcode::S_ABNORMALITY_REFRESH),
    ] {
        let share = 1.0 - resistance / (resistance + 100_000.0);
        client.send(cast(10100)).await;
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        let expected = 474.0 * 1.2 * 1.44 * (if hit.Crit { 2.0 } else { 1.0 } + share);
        assert!(
            (hit.Value as f64 - expected).abs() <= 1.0,
            "{} for {expected}",
            hit.Value
        );
        // The next hit comes after this one put its debuff on, or renewed it.
        let mut waiting = [opcode::S_ACTION_END, debuff];
        while waiting != [0, 0] {
            let packet = client.read().await;
            let came = field_u16(&packet, 2).unwrap();
            let own = came != opcode::S_ACTION_END
                || S_ACTION_END::decode(&packet).unwrap().GameId == player_game_id(1);
            for wanted in &mut waiting {
                if own && *wanted == came {
                    *wanted = 0;
                }
            }
        }
    }
    drop(client);
    server.await.unwrap();
}

/// The next hit of `source`.
async fn hit_by(client: &mut TestClient, source: u64) -> S_EACH_SKILL_RESULT {
    loop {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Source == source {
            return hit;
        }
    }
}

/// A player's debuffs on a monster it fights: the monster runs and strikes slower, and takes
/// more damage.
#[tokio::test]
async fn debuffs_slow_a_monster_and_its_attacks_and_open_its_defence() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "npcs.tsv",
        "header\n9\t92\t31\t1\t100000000\t1\t0\tHunter\t0\t0\t0\t0\t0\t0\t0\t1000\t0\n",
    );
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":92},"Name":"Hunter","Level":1,
             "MaxHp":100000000,"Behavior":{"Aggressive":true,"AggroRadius":900.0,"LeashRange":3000.0,
             "AttackRange":100.0,"AttackCooldownMs":300},
             "Spawns":[{"ZoneId":5,"X":16900.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":9,"TemplateId":92,"Skills":[{"SkillId":1101,"DurationMs":600,
             "AttackRange":100.0,"Impacts":[{"DelayMs":200,"Power":10.0,"Areas":[{"Radius":150.0}]}]}]}]"#,
    );
    write(
        "abnormalities.json",
        r#"[{"Id":900,"DurationMs":60000,"StatEffects":[{"Type":4,"Method":3,"Value":0.8},
              {"Type":5,"Method":4,"Value":0.5},{"Type":24,"Method":3,"Value":0.5}]}]"#,
    );
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":900.0,"AttackAngle":360.0,
             "StageDurationsMs":[100],"TargetAbnormalities":[{"AbnormalityId":900,"DelayMs":0}],
             "Impacts":[{"DelayMs":0,"Power":100000.0,"Areas":[{"Radius":900.0,"Angle":360.0,"Atk":1.0}]}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let hunter = client.receive_next::<S_SPAWN_NPC>().await;
    let speed = hunter.RunSpeed;
    let chase = client.receive_next::<S_NPC_LOCATION>().await;
    assert_eq!((chase.GameId, chase.Speed), (hunter.GameId, speed));

    client.send(cast(10100)).await;
    let plain = hit_by(&mut client, player_game_id(1)).await;
    assert_eq!(
        client.receive_next::<S_ABNORMALITY_BEGIN>().await.Target,
        hunter.GameId
    );
    // The next steps are at half the speed.
    loop {
        let step = client.receive_next::<S_NPC_LOCATION>().await;
        if step.MoveType == 0 && step.Speed != speed {
            assert_eq!(step.Speed, speed / 2);
            break;
        }
    }
    client.send(cast(10100)).await;
    let opened = hit_by(&mut client, player_game_id(1)).await;
    // 1,000 defence, then 800; a critical hit counts twice.
    let worth = |hit: &S_EACH_SKILL_RESULT| hit.Value as f64 / if hit.Crit { 2.0 } else { 1.0 };
    let gain = worth(&opened) / worth(&plain);
    assert!((gain - 1.25).abs() < 0.01, "{gain}");

    // Its attack takes 1,200 ms instead of 600 and strikes after 400 instead of 200.
    // A slow machine may see its start late, and then one of the next attacks tells.
    let mut seen = Vec::new();
    loop {
        let stage = loop {
            let stage = client.receive_next::<S_ACTION_STAGE>().await;
            if stage.GameId == hunter.GameId {
                break stage;
            }
        };
        let started = tokio::time::Instant::now();
        assert_eq!(stage.Speed, 0.5);
        hit_by(&mut client, hunter.GameId).await;
        let struck = started.elapsed();
        while client.receive_next::<S_ACTION_END>().await.GameId != hunter.GameId {}
        let ended = started.elapsed();
        if struck >= Duration::from_millis(300) && ended >= Duration::from_millis(1_000) {
            break;
        }
        seen.push((struck, ended));
        assert!(seen.len() < 5, "{seen:?}");
    }
    drop(client);
    server.await.unwrap();
}

/// Passivities of glyphs land like any debuff: a boss immune to them stays free.
#[tokio::test]
async fn glyph_debuffs_reach_ordinary_monsters_but_no_immune_boss() {
    const GLYPHS: [u32; 3] = [22100, 22030, 21100];
    for (npc, lands) in [("9\t92", true), ("444\t7000", false)] {
        let temp = tempfile::tempdir().unwrap();
        let db = empty_inventory_fixture(&temp.path().join("test.db"));
        let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
        let grants: Vec<_> = (1..=4)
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
        // Numbing, Slowing and Binding, and Stagnant Tide, which is for players only.
        write(
            "passivities.json",
            r#"[
                {"Id":1,"Type":156,"Method":4,"Value":22100.0,"Condition":25,"SkillCategory":1013},
                {"Id":2,"Type":156,"Method":4,"Value":22030.0,"Condition":25,"SkillCategory":1013},
                {"Id":3,"Type":156,"Method":4,"Value":21100.0,"Condition":25,"SkillCategory":1013},
                {"Id":4,"Type":156,"Method":4,"Value":18806.0,"Condition":25,"MobSize":"Player"}]"#,
        );
        write(
            "abnormalities.json",
            r#"[
                {"Id":22100,"DurationMs":60000,"Kind":41601,"Property":1,"StatEffects":[{"Type":24,"Method":3,"Value":0.6}]},
                {"Id":22030,"DurationMs":60000,"Kind":41604,"Property":1,"StatEffects":[{"Type":5,"Method":4,"Value":0.5}]},
                {"Id":21100,"DurationMs":60000,"Kind":41602,"Property":1,"StatEffects":[{"Type":5,"Method":4,"Value":0.0}]},
                {"Id":18806,"DurationMs":60000,"Kind":13006,"Property":1,"StatEffects":[{"Type":5,"Method":4,"Value":0.5}]}]"#,
        );
        write(
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"Categories":[1013],"AttackRange":300.0,"AttackAngle":360.0,
                 "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
        );
        write(
            "npcs.tsv",
            &format!("header\n{npc}\t31\t1\t100000000\t1\t0\tTarget\n"),
        );
        write(
            "spawns.tsv",
            &format!("header\n5\t{npc}\t16300\t1253\t-4410\n"),
        );
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
        let mut client = TestClient::connect(address, "first", 1).await;
        client.receive_next::<S_SPAWN_NPC>().await;
        client.send(cast(10100)).await;
        let (mut begun, mut refused) = (Vec::new(), Vec::new());
        loop {
            let frame = client.read().await;
            match field_u16(&frame, 2).unwrap() {
                opcode::S_ABNORMALITY_BEGIN => {
                    begun.push(S_ABNORMALITY_BEGIN::decode(&frame).unwrap().Id as u32);
                }
                opcode::S_ABNORMALITY_FAIL => {
                    refused.push(S_ABNORMALITY_FAIL::decode(&frame).unwrap().Id);
                }
                opcode::S_ACTION_END => break,
                _ => {}
            }
        }
        let all = GLYPHS.to_vec();
        let expected = if lands {
            (all, Vec::new())
        } else {
            (Vec::new(), all)
        };
        assert_eq!((begun, refused), expected);
        drop(client);
        server.await.unwrap();
    }
}
