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
