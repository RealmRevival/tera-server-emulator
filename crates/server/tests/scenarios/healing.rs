// SPDX-License-Identifier: AGPL-3.0-only
//! What healers do for others and for themselves.

use super::*;

const PRIEST: i32 = 6;
const MYSTIC: i32 = 7;
const AT: [f32; 3] = [16260.0, 1253.0, -4410.0];
/// Healing Circle VII: allies in a circle ahead of the Priest.
const CIRCLE: u32 = 30_730;
/// A heal for the party alone.
const PARTY: u32 = 370_110;
/// Focus Heal: locks on, then heals the locked allies.
const LOCK: u32 = 50_900;
const FOCUS: u32 = 50_910;
const POTION: u32 = 190_100;
/// Heals like the party heal, but nobody learned it.
const UNLEARNED: u32 = 240_200;
/// Divine Charge: a charge whose areas belong to its stages.
const CHARGE: u32 = 280_200;
/// The bolt of a Boomerang Pulse that leaps from ally to ally.
const BOLT: u32 = 423_120;

fn action(id: u32) -> u64 {
    (1u64 << 28) | u64::from(id)
}

/// The areas of the skills above, as the client has them.
fn skills(class: i32) -> String {
    let template = 10_101 + class;
    let skill = |id: u32, friendly: &str| {
        format!(
            r#"{{"TemplateId":{template},"SkillId":{id},"SparesEnemies":true,"StageDurationsMs":[300],
                "AttackRange":650.0,"Friendly":[{friendly}]}}"#
        )
    };
    let party =
        r#"{"DelayMs":100,"Side":"Party","Area":{"Radius":175.0,"HpChange":{"Points":100.0}}}"#;
    let odd = |id: u32, what: &str| {
        format!(
            r#"{{"TemplateId":{template},"SkillId":{id},"SparesEnemies":true,"StageDurationsMs":[300],
                {what},"Friendly":[{party}]}}"#
        )
    };
    format!(
        "[{},{},{},{},{},{},{},{}]",
        odd(LOCK, &format!(r#""LocksOn":true,"NextSkillId":{FOCUS}"#)).replace(party, ""),
        odd(UNLEARNED, r#""MpCost":0"#),
        odd(CHARGE, r#""IsHeld":true,"HitOnRelease":true"#),
        odd(BOLT, r#""LifeMs":0"#),
        skill(
            CIRCLE,
            r#"{"DelayMs":100,"Side":"Allies","OthersOnly":true,"Area":{"Radius":125.0,"Offset":135.0,
                "MaxTargets":5,"HpChange":{"Points":478.625}}}"#
        ),
        skill(
            PARTY,
            r#"{"DelayMs":100,"Side":"Party","Area":{"Radius":175.0,"MaxTargets":5,
                "HpChange":{"Points":100.0}}}"#
        ),
        skill(
            FOCUS,
            r#"{"DelayMs":100,"Side":"Allies","OthersOnly":true,"Locked":true,"Area":{"Radius":650.0,
                "MaxTargets":2,"HpChange":{"Points":210.0}}}"#
        ),
        skill(
            POTION,
            r#"{"Side":"Caster","Area":{"Radius":50.0},"Mp":25}"#
        )
    )
}

/// A healer of `class` (character 1) and a Warrior (character 2) `ahead` of it, who start with
/// this many HP.
async fn healer_and_warrior(
    class: i32,
    ahead: f32,
    hp: [i64; 2],
) -> (
    tempfile::TempDir,
    TestClient,
    TestClient,
    tokio::task::JoinHandle<()>,
) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db: Database = Arc::new(Mutex::new(Store::open(&path).unwrap()));
    for (account, name, class) in [("first", "Alice", class), ("second", "Boris", 0)] {
        db.lock()
            .create(
                account,
                &C_CREATE_USER {
                    Name: name.into(),
                    Class: class,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let [x, y, z] = AT;
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "UPDATE characters SET zone_id=5,x={x},y={y},z={z},heading=0;
             UPDATE characters SET x={},hp={} WHERE id=2;
             UPDATE characters SET hp={},mp=50 WHERE id=1;",
            x + ahead,
            hp[1],
            hp[0]
        ))
        .unwrap();
    std::fs::write(temp.path().join("player_skills.json"), skills(class)).unwrap();
    // The bolt follows a learned skill, but it is a projectile.
    let learned = [CIRCLE, PARTY, LOCK, POTION, CHARGE].map(|id| {
        format!(r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1}}"#)
    });
    std::fs::write(
        temp.path().join("class_skills.json"),
        format!(r#"{{"{class}":[{}]}}"#, learned.join(",")),
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    (temp, alice, boris, server)
}

fn cast(id: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: action(id),
        X: AT[0],
        Y: AT[1],
        Z: AT[2],
        ..Default::default()
    }
}

/// What the skills cast so far did, seen by `client`: results and changes of HP, until the
/// server answers a ping sent after them.
async fn seen(client: &mut TestClient) -> (Vec<S_EACH_SKILL_RESULT>, Vec<S_CREATURE_CHANGE_HP>) {
    tokio::time::sleep(Duration::from_millis(450)).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let (mut results, mut changes) = (Vec::new(), Vec::new());
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => {
                results.push(S_EACH_SKILL_RESULT::decode(&packet).unwrap());
            }
            opcode::S_CREATURE_CHANGE_HP => {
                let change = S_CREATURE_CHANGE_HP::decode(&packet).unwrap();
                // Recovery over time is not a heal.
                if change.Type == 8 {
                    changes.push(change);
                }
            }
            opcode::S_RESPONSE_GAMESTAT_PONG => return (results, changes),
            _ => {}
        }
    }
}

/// The heal of `points` for somebody without heal power, which may be critical.
fn worth(points: i64, critical: bool) -> i64 {
    if critical { points * 3 / 2 } else { points }
}

#[tokio::test]
async fn a_priest_heals_strangers_in_the_circle_ahead_but_not_itself() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(PRIEST, 100.0, [200, 100]).await;
    alice.send(cast(CIRCLE)).await;
    let healed = player_game_id(2);
    for client in [&mut alice, &mut boris] {
        let (results, changes) = seen(client).await;
        let [heal] = &results[..] else {
            panic!("{results:?}")
        };
        assert_eq!(
            (heal.Source, heal.Target, heal.Type),
            (player_game_id(1), healed, 2)
        );
        assert_eq!(heal.Value, worth(478, heal.Crit));
        let [change] = &changes[..] else {
            panic!("{changes:?}")
        };
        assert_eq!((change.Target, change.Diff), (healed, heal.Value));
        assert!(change.CurHp >= 100 + heal.Value);
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn nobody_out_of_the_circle_or_with_full_hp_gains_any() {
    // 300 units ahead the circle ends before him.
    let (_temp, mut alice, boris, server) = healer_and_warrior(PRIEST, 300.0, [200, 100]).await;
    alice.send(cast(CIRCLE)).await;
    let (results, changes) = seen(&mut alice).await;
    assert!(results.is_empty() && changes.is_empty(), "{results:?}");
    drop((alice, boris));
    server.await.unwrap();

    let (_temp, mut alice, boris, server) =
        healer_and_warrior(PRIEST, 100.0, [200, 1_000_000]).await;
    alice.send(cast(CIRCLE)).await;
    let (results, changes) = seen(&mut alice).await;
    // The number still shows.
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].Value, worth(478, results[0].Crit));
    assert!(changes.is_empty(), "{changes:?}");
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_party_heal_reaches_the_healer_and_its_party_only() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(PRIEST, 100.0, [200, 100]).await;
    alice.send(cast(PARTY)).await;
    let (results, _) = seen(&mut alice).await;
    let targets: Vec<_> = results.iter().map(|heal| heal.Target).collect();
    assert_eq!(targets, [player_game_id(1)]);
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(cast(PARTY)).await;
    let (results, _) = seen(&mut alice).await;
    let mut targets: Vec<_> = results.iter().map(|heal| heal.Target).collect();
    targets.sort_unstable();
    assert_eq!(targets, [player_game_id(1), player_game_id(2)]);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_mystic_heals_only_whom_the_server_let_it_lock_on() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(MYSTIC, 400.0, [200, 100]).await;
    let fire = |targets: &[u64]| C_START_TARGETED_SKILL {
        SkillId: action(FOCUS),
        X: AT[0],
        Y: AT[1],
        Z: AT[2],
        Targets: targets
            .iter()
            .map(|&id| TargetedSkillTarget {
                GameId: id,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let warrior = player_game_id(2);
    let lock = C_CAN_LOCKON_TARGET {
        Target: warrior,
        SkillId: action(LOCK),
        ..Default::default()
    };
    // Neither the client's word nor a lock without the lock-on skill heals anybody.
    alice.send(lock.clone()).await;
    assert!(!alice.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    alice.send(fire(&[warrior])).await;
    alice.receive_next::<S_CANNOT_START_SKILL>().await;
    alice.send(cast(LOCK)).await;
    alice.send(lock.clone()).await;
    assert!(alice.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    alice.send(fire(&[warrior])).await;
    let (results, changes) = seen(&mut boris).await;
    assert_eq!(results.len(), 1);
    let heal = &results[0];
    assert_eq!((heal.Target, heal.Type), (warrior, 2));
    assert_eq!(heal.Value, worth(210, heal.Crit));
    assert_eq!(changes[0].Diff, heal.Value);
    // The shot alone does not heal the same target again.
    alice.send(cast(FOCUS)).await;
    alice.receive_next::<S_CANNOT_START_SKILL>().await;
    let (results, _) = seen(&mut boris).await;
    assert!(results.is_empty(), "{results:?}");
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn nobody_heals_with_a_skill_it_did_not_learn_or_a_charge_it_did_not_hold() {
    let (_temp, mut alice, boris, server) = healer_and_warrior(PRIEST, 100.0, [200, 100]).await;
    for skill in [UNLEARNED, BOLT] {
        alice.send(cast(skill)).await;
        let refused = alice.receive_next::<S_CANNOT_START_SKILL>().await;
        assert_eq!(refused.SkillId, action(skill));
        // Neither does another way to ask for it.
        alice
            .send(C_START_TARGETED_SKILL {
                SkillId: action(skill),
                X: AT[0],
                Y: AT[1],
                Z: AT[2],
                ..Default::default()
            })
            .await;
        alice.receive_next::<S_CANNOT_START_SKILL>().await;
    }
    alice.send(cast(CHARGE)).await;
    let (results, _) = seen(&mut alice).await;
    assert!(results.is_empty(), "{results:?}");
    alice.send(cast(PARTY)).await;
    assert_eq!(seen(&mut alice).await.0.len(), 1);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_potion_skill_gives_its_caster_mp() {
    let (_temp, mut alice, boris, server) = healer_and_warrior(PRIEST, 100.0, [200, 100]).await;
    alice.send(cast(POTION)).await;
    let gained = loop {
        let change = alice.receive_next::<S_PLAYER_CHANGE_MP>().await;
        if change.Type == 0 {
            break change;
        }
    };
    assert_eq!((gained.Target, gained.Diff), (player_game_id(1), 25));
    drop((alice, boris));
    server.await.unwrap();
}
