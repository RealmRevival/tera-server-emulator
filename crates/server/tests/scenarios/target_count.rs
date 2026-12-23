// SPDX-License-Identifier: AGPL-3.0-only
//! What a strike loses when it takes several targets.

use super::class_mechanics::{action, blow, cast, learned, world_with_a_target};
use super::*;

const SLASH: u32 = 10_100;
const SHOT: u32 = 20_100;

/// The strikes on `monsters` in a row, by one class with `more` files.
async fn strikes(
    class: i32,
    skills: &str,
    monsters: usize,
    more: &[(&str, String)],
) -> (Vec<f64>, Vec<f64>) {
    let spawns: String = (0..monsters)
        .map(|at| format!("5\t9\t92\t{}\t1253\t-4410\n", 16_340 + 30 * at))
        .collect();
    let mut files = vec![
        ("player_skills.json", skills.to_owned()),
        learned(class, &[SLASH, SHOT]),
        ("spawns.tsv", format!("header\n{spawns}")),
    ];
    files.extend(more.iter().cloned());
    let (_temp, _, address, server) = world_with_a_target(class, &files, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut targets = Vec::new();
    for _ in 0..monsters {
        let npc = client.receive_next::<S_SPAWN_NPC>().await;
        targets.push((npc.X, npc.GameId));
    }
    targets.sort_by(|a, b| a.0.total_cmp(&b.0));
    let slash = cast(&mut client, SLASH, 0).await.hits;
    let mut shot = C_START_INSTANCE_SKILL {
        SkillId: action(SHOT),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    for &(_, target) in &targets {
        shot.Targets.push(InstanceSkillTarget {
            GameId: target,
            ..Default::default()
        });
    }
    client.send(shot).await;
    let mut shots = Vec::new();
    while shots.len() < monsters {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        assert_eq!(hit.Target, targets[shots.len()].1);
        shots.push(hit.Value as f64 / if hit.Crit { 2.0 } else { 1.0 });
    }
    drop(client);
    server.await.unwrap();
    (slash.into_iter().map(|(_, value)| value).collect(), shots)
}

fn near(found: &[f64], full: f64, shares: &[f64]) {
    assert_eq!(found.len(), shares.len(), "{found:?}");
    for (value, share) in found.iter().zip(shares) {
        assert!((value / full - share).abs() < 0.015, "{found:?} of {full}");
    }
}

#[tokio::test]
async fn a_slash_is_shared_and_a_shot_goes_through() {
    let slash = blow(10_106, SLASH).replacen('{', r#"{"Categories":[4010],"#, 1);
    // An arrow through up to five targets.
    let shot = blow(10_106, SHOT)
        .replacen('{', r#"{"Spread":"InOrder","ShotLeavesMs":0,"#, 1)
        .replace(r#""Angle":360.0"#, r#""Angle":0.0,"MaxTargets":5"#);
    let skills = format!("[{slash},{shot}]");
    let (alone, arrow) = strikes(5, &skills, 1, &[]).await;
    let (full, whole) = (alone[0], arrow[0]);
    let (three, arrows) = strikes(5, &skills, 3, &[]).await;
    near(&three, full, &[0.7; 3]);
    near(&arrows, whole, &[1.0, 0.98, 0.96]);

    // A passive skill that "increases damage to multiple targets" gives the loss back.
    let passive =
        r#"[{"Id":1,"Type":229,"Method":1,"Value":0.67,"Condition":0,"SkillCategory":4010}]"#;
    let (name, list) = learned(5, &[SLASH, SHOT]);
    let row = r#"[{"SkillId":1,"RequiredLevel":1,"IsActive":false,"Race":-1,"Gender":-1},"#;
    let more = [
        ("passivities.json", passive.to_owned()),
        (name, list.replacen('[', row, 1)),
    ];
    let (three, _) = strikes(5, &skills, 3, &more).await;
    near(&three, full, &[1.0; 3]);
}

#[tokio::test]
async fn a_monster_strikes_two_players_weaker_than_one() {
    let temp = tempfile::tempdir().unwrap();
    let db: Database = Arc::new(Mutex::new(
        Store::open(&temp.path().join("test.db")).unwrap(),
    ));
    for (account, name) in [("first", "Alice"), ("second", "Boris")] {
        let new = C_CREATE_USER {
            Name: name.into(),
            ..Default::default()
        };
        db.lock().create(account, &new).unwrap();
    }
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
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
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let hit = async |client: &mut TestClient, player: u64| loop {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Target == player && !hit.Crit {
            break hit.Value;
        }
    };
    let alone = hit(&mut alice, player_game_id(1)).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let shared = (alone as f64 * 0.8).round() as i64;
    // Hits from before Boris came may still be queued.
    for (client, player) in [(&mut boris, 2), (&mut alice, 1)] {
        let found = loop {
            let found = hit(client, player_game_id(player)).await;
            if found != alone {
                break found;
            }
        };
        assert!((found - shared).abs() <= 1, "{found} of {alone}");
    }
    drop((alice, boris));
    server.await.unwrap();
}
