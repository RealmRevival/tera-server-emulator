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
/// A party heal that costs 30 MP when it works.
const COSTLY: u32 = 30_100;
/// Buffs of the caster itself for 60 MP, at once and after 80 ms.
const DEAR: u32 = 110_100;
const DEAR_LATER: u32 = 130_100;
/// Another lock-on, whose targets cost 40 MP.
const DEAR_LOCK: u32 = 90_100;
const DEAR_SHOT: u32 = 90_110;
/// The bolt of a Boomerang Pulse that leaps from ally to ally.
const BOLT: u32 = 423_120;
/// Energy Stars without its lock-on: a buff for the party.
const STARS: u32 = 350_110;
const STARS_BUFF: u32 = 801_500;
/// Healing Immersion II: heals around the ally it locks on.
const IMMERSION_LOCK: u32 = 370_200;
const IMMERSION: u32 = 370_210;
/// Restorative Burst: lies on the ground and heals over time.
const BURST: u32 = 340_100;
const BURST_BUFF: u32 = 801_400;
/// Holy Burst of the Priest; the Mystic's Boomerang Pulse has the same number.
const HOLY_BURST: u32 = 420_100;
const BOOMERANG: u32 = 420_100;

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
    let projectile = |id: u32, life: u32, rest: &str| {
        format!(
            r#"{{"TemplateId":{template},"SkillId":{id},"SparesEnemies":true,"LifeMs":{life},{rest}}}"#
        )
    };
    let flying = if class == PRIEST {
        [
            format!(
                r#"{{"TemplateId":{template},"SkillId":{HOLY_BURST},"RedirectSkillId":420120}}"#
            ),
            format!(
                r#"{{"TemplateId":{template},"SkillId":420120,"StageDurationsMs":[966],
                    "Launches":[{{"SkillId":420121,"DelayMs":330,"Speed":800.0,"Range":350.0,
                    "Radius":60.0,"Height":35.0,"Forward":true}}]}}"#
            ),
            projectile(
                420_121,
                1_000,
                r#""Placements":[{"SkillId":420122,"Distance":0.0,"AtEnd":true}],
                    "Friendly":[{"TargetingId":1,"IntervalMs":182,"UntilMs":909,"Side":"Allies",
                    "Area":{"Radius":25.0,"MaxTargets":5,"HpChange":{"Points":800.0}}}]"#,
            ),
            projectile(
                420_122,
                200,
                r#""Friendly":[{"TargetingId":1,"Side":"Allies","Area":{"Radius":250.0,"MaxTargets":5,
                    "HpChange":{"Points":1200.0}}}]"#,
            ),
        ]
        .join(",")
    } else {
        let pulse = |delay: u32| {
            format!(
                r#"{{"TargetingId":{},"DelayMs":{delay},"IntervalMs":45,"Side":"Party","OthersOnly":true,
                    "Area":{{"Radius":12.0,"MaxTargets":30,"HpChange":{{"Points":582.0}}}}}}"#,
                1 + delay / 682
            )
        };
        let strikes = r#"{"DelayMs":0,"Power":50.0,"TargetingId":1},{"DelayMs":682,"Power":50.0,"TargetingId":2}"#;
        [
            format!(
                r#"{{"TemplateId":{template},"SkillId":{BOOMERANG},"StageDurationsMs":[1394],
                    "Launches":[{{"SkillId":420120,"DelayMs":545,"Speed":600.0,"Range":900.0,
                    "Radius":100.0,"Distance":5.0,"Height":25.0,"Forward":true}}]}}"#
            ),
            format!(
                r#"{{"TemplateId":{template},"SkillId":420120,"LifeMs":5000,"Impacts":[{strikes}],
                    "Friendly":[{},{}]}}"#,
                pulse(0),
                pulse(682)
            ),
        ]
        .join(",")
    };
    let burst = format!(
        r#"{{"TemplateId":{template},"SkillId":{BURST},"SparesEnemies":true,"StageDurationsMs":[300],
            "Placements":[{{"SkillId":340120,"DelayMs":50,"Distance":100.0}}]}}"#
    );
    let party =
        r#"{"DelayMs":100,"Side":"Party","Area":{"Radius":175.0,"HpChange":{"Points":100.0}}}"#;
    let odd = |id: u32, what: &str| {
        format!(
            r#"{{"TemplateId":{template},"SkillId":{id},"SparesEnemies":true,"StageDurationsMs":[300],
                {what},"Friendly":[{party}]}}"#
        )
    };
    let of_stage = |stage: i64| {
        format!(
            r#"{{"TargetingId":{stage},"Side":"Party","OthersOnly":true,
                "Area":{{"Radius":200.0,"MaxTargets":5,"HpChange":{{"Points":{}.0}}}}}}"#,
            100 * stage
        )
    };
    // The caster cannot pay the third stage.
    let charge = format!(
        r#"{{"TemplateId":{template},"SkillId":{CHARGE},"SparesEnemies":true,"IsHeld":true,
            "HitOnRelease":true,"MaxChargeMs":9000,"Friendly":[{},{},{},{}],
            "ChargeStages":[{{"DurationMs":200,"Mp":10}},{{"DurationMs":200,"Mp":15}},
                            {{"DurationMs":200,"Mp":45}},{{"DurationMs":200}}]}},
            {{"TemplateId":{template},"SkillId":280210,"StageDurationsMs":[300]}},
            {{"TemplateId":{template},"SkillId":280211,"StageDurationsMs":[300]}},
            {{"TemplateId":{template},"SkillId":280212,"StageDurationsMs":[300]}}"#,
        of_stage(1),
        of_stage(2),
        of_stage(3),
        of_stage(4)
    );
    let locks_on = |id: u32, shot: u32| {
        odd(id, &format!(r#""LocksOn":true,"NextSkillId":{shot}"#)).replace(party, "")
    };
    let buff = |id: u32, delay: u32| {
        format!(
            r#"{{"TemplateId":{template},"SkillId":{id},"SparesEnemies":true,"StageDurationsMs":[300],
                "TargetingCosts":[{{"Mp":60,"DelayMs":{delay}}}],
                "SelfAbnormalities":[{{"DelayMs":{delay},"AbnormalityId":{STARS_BUFF}}}]}}"#
        )
    };
    let dear = [
        buff(DEAR, 0),
        buff(DEAR_LATER, 80),
        odd(
            DEAR_LOCK,
            &format!(r#""LocksOn":true,"LockMp":40,"NextSkillId":{DEAR_SHOT}"#),
        )
        .replace(party, ""),
        skill(
            DEAR_SHOT,
            r#"{"DelayMs":100,"Side":"Allies","OthersOnly":true,"Locked":true,"Area":{"Radius":650.0,
                "MaxTargets":2,"HpChange":{"Points":210.0}}}"#,
        ),
    ]
    .join(",");
    format!(
        "[{dear},{},{},{},{},{},{},{},{},{},{},{},{},{burst},{},{flying}]",
        odd(COSTLY, r#""TargetingCosts":[{"Mp":30,"DelayMs":80}]"#),
        locks_on(LOCK, FOCUS),
        locks_on(IMMERSION_LOCK, IMMERSION),
        odd(UNLEARNED, r#""MpCost":0"#),
        charge,
        odd(BOLT, r#""LifeMs":0"#),
        skill(
            STARS,
            &format!(
                r#"{{"DelayMs":100,"Side":"Party","Area":{{"Radius":875.0,"MaxTargets":30}},
                    "Abnormalities":[{STARS_BUFF}]}}"#
            )
        ),
        skill(
            IMMERSION,
            r#"{"TargetingId":-1,"DelayMs":50,"Side":"Party","Locked":true,
                "Area":{"Radius":650.0,"MaxTargets":1},"Abnormalities":[801650]},
               {"TargetingId":-1,"AfterHit":-1,"DelayMs":50,"Side":"Party",
                "Area":{"Radius":175.0,"MaxTargets":5,"HpChange":{"Points":3149.0}}}"#
        ),
        projectile(
            340_120,
            1_500,
            &format!(
                r#""Friendly":[{{"TargetingId":1,"IntervalMs":350,"UntilMs":6000,"Side":"Party",
                    "Area":{{"Radius":100.0,"MaxTargets":20}},"Abnormalities":[{BURST_BUFF}]}}]"#
            )
        ),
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
    let learned = [
        CIRCLE,
        PARTY,
        LOCK,
        POTION,
        CHARGE,
        STARS,
        IMMERSION_LOCK,
        BURST,
        HOLY_BURST,
        COSTLY,
        DEAR,
        DEAR_LATER,
        DEAR_LOCK,
    ]
    .map(|id| {
        format!(r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1}}"#)
    });
    std::fs::write(
        temp.path().join("class_skills.json"),
        format!(r#"{{"{class}":[{}]}}"#, learned.join(",")),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":801500,"DurationMs":20000,"IsBuff":true},{"Id":801650,"DurationMs":3000,"IsBuff":true},
            {"Id":801400,"DurationMs":5000,"IsBuff":true,
             "Ticks":[{"Resource":"Hp","IntervalMs":1000,"Value":575.0,"Percent":false}]}]"#,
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

/// What the skills `client` has cast so far did: results and changes of HP.
async fn seen(client: &mut TestClient) -> (Vec<S_EACH_SKILL_RESULT>, Vec<S_CREATURE_CHANGE_HP>) {
    let seen = watch(client, 450).await;
    (seen.results, seen.changes)
}

#[derive(Default)]
struct Seen {
    results: Vec<S_EACH_SKILL_RESULT>,
    changes: Vec<S_CREATURE_CHANGE_HP>,
    /// Who got which abnormality, and how often one was refreshed.
    begun: Vec<(u64, u32)>,
    refreshed: usize,
}

impl Seen {
    /// Who was healed by how much, a critical heal counted as an ordinary one.
    fn heals(&self) -> Vec<(u64, i64)> {
        let plain = |heal: &S_EACH_SKILL_RESULT| {
            if heal.Crit {
                heal.Value * 2 / 3
            } else {
                heal.Value
            }
        };
        let mut heals: Vec<_> = self
            .results
            .iter()
            .map(|heal| (heal.Target, plain(heal)))
            .collect();
        heals.sort_unstable();
        heals
    }

    /// Takes in one frame; `running` holds the actions under way.
    fn note(&mut self, packet: &[u8], running: &mut std::collections::HashSet<u32>) {
        match field_u16(packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => {
                self.results
                    .push(S_EACH_SKILL_RESULT::decode(packet).unwrap());
            }
            opcode::S_CREATURE_CHANGE_HP => {
                let change = S_CREATURE_CHANGE_HP::decode(packet).unwrap();
                // Recovery over time is not a heal.
                if change.Type == 8 {
                    self.changes.push(change);
                }
            }
            opcode::S_ABNORMALITY_BEGIN => {
                let begun = S_ABNORMALITY_BEGIN::decode(packet).unwrap();
                self.begun.push((begun.Target, begun.Id));
            }
            opcode::S_ABNORMALITY_REFRESH => self.refreshed += 1,
            opcode::S_ACTION_STAGE => {
                // A charge lasts until its key is released.
                let stage = S_ACTION_STAGE::decode(packet).unwrap();
                if stage.SkillId != action(CHARGE) {
                    running.insert(stage.ActionId);
                }
            }
            opcode::S_ACTION_END => {
                running.remove(&S_ACTION_END::decode(packet).unwrap().ActionId);
            }
            _ => {}
        }
    }
}

/// [`seen`] for skills that take `wait_ms`. A busy machine may need longer: an action that has
/// begun is watched to its end.
async fn watch(client: &mut TestClient, wait_ms: u64) -> Seen {
    tokio::time::sleep(Duration::from_millis(wait_ms)).await;
    let frames = client.frames_so_far().await;
    watch_to_the_end(client, frames).await
}

/// [`watch`] for what `healer` has cast, as `client` sees it.
async fn watch_other(client: &mut TestClient, healer: &mut TestClient, wait_ms: u64) -> Seen {
    tokio::time::sleep(Duration::from_millis(wait_ms)).await;
    let frames = client.frames_after(healer).await;
    watch_to_the_end(client, frames).await
}

/// What `frames` show, and those that follow until every action they begin has ended.
async fn watch_to_the_end(client: &mut TestClient, mut frames: Vec<Vec<u8>>) -> Seen {
    let mut seen = Seen::default();
    let mut running = std::collections::HashSet::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        for packet in &frames {
            seen.note(packet, &mut running);
        }
        if running.is_empty() || tokio::time::Instant::now() > deadline {
            return seen;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        frames = client.frames_so_far().await;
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
    let own = watch(&mut alice, 450).await;
    for seen in [own, watch_other(&mut boris, &mut alice, 0).await] {
        let (results, changes) = (seen.results, seen.changes);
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
    // Neither the client's word nor a lock without the lock-on skill heals anybody.
    alice
        .send(C_CAN_LOCKON_TARGET {
            Target: warrior,
            SkillId: action(LOCK),
            ..Default::default()
        })
        .await;
    assert!(!alice.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    alice.send(fire(&[warrior])).await;
    alice.receive_next::<S_CANNOT_START_SKILL>().await;
    lock_on(&mut alice, LOCK, warrior).await;
    alice.send(fire(&[warrior])).await;
    let Seen {
        results, changes, ..
    } = watch_other(&mut boris, &mut alice, 450).await;
    assert_eq!(results.len(), 1);
    let heal = &results[0];
    assert_eq!((heal.Target, heal.Type), (warrior, 2));
    assert_eq!(heal.Value, worth(210, heal.Crit));
    assert_eq!(changes[0].Diff, heal.Value);
    // The shot alone does not heal the same target again.
    alice.send(cast(FOCUS)).await;
    alice.receive_next::<S_CANNOT_START_SKILL>().await;
    let results = watch_other(&mut boris, &mut alice, 450).await.results;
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
async fn a_held_charge_heals_with_each_stage_until_one_is_not_paid() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(PRIEST, 100.0, [200, 100]).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    let key = |down: bool| C_PRESS_SKILL {
        SkillId: action(CHARGE),
        Press: down,
        X: AT[0],
        Y: AT[1],
        Z: AT[2],
        Heading: 0,
    };
    alice.send(key(true)).await;
    let seen = watch(&mut alice, 1_000).await;
    let healed = player_game_id(2);
    assert_eq!(seen.heals(), [(healed, 100), (healed, 200), (healed, 300)]);
    // It stopped in its second stage, and fires the shot of that one.
    alice.send(key(false)).await;
    let shot = loop {
        let stage = alice.receive_next::<S_ACTION_STAGE>().await;
        if stage.SkillId != action(CHARGE) {
            break stage.SkillId;
        }
    };
    assert_eq!(shot, action(280_211));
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

/// Starts `lock` and locks it on `target`, which the server must allow.
async fn lock_on(client: &mut TestClient, lock: u32, target: u64) {
    client.send(cast(lock)).await;
    client
        .send(C_CAN_LOCKON_TARGET {
            Target: target,
            SkillId: action(lock),
            ..Default::default()
        })
        .await;
    assert!(client.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
}

#[tokio::test]
async fn whoever_cannot_pay_a_targeting_gets_no_buff_from_it() {
    let (_temp, mut alice, boris, server) = healer_and_warrior(PRIEST, 400.0, [200, 100]).await;
    for skill in [DEAR, DEAR_LATER] {
        alice.send(cast(skill)).await;
        let end = loop {
            let packet = alice.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_ACTION_END => break S_ACTION_END::decode(&packet).unwrap(),
                opcode::S_ABNORMALITY_BEGIN => panic!("{skill} gave its buff"),
                _ => {}
            }
        };
        assert_eq!((end.SkillId, end.Type), (action(skill), 13));
        assert!(watch(&mut alice, 200).await.begun.is_empty(), "{skill}");
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_lock_on_pays_for_its_targets_when_it_fires() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(MYSTIC, 400.0, [200, 100]).await;
    let warrior = player_game_id(2);
    let fire = || C_START_TARGETED_SKILL {
        SkillId: action(DEAR_SHOT),
        X: AT[0],
        Y: AT[1],
        Z: AT[2],
        Targets: vec![TargetedSkillTarget {
            GameId: warrior,
            ..Default::default()
        }],
        ..Default::default()
    };
    lock_on(&mut alice, DEAR_LOCK, warrior).await;
    alice.send(fire()).await;
    let paid = alice.receive_next::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!(paid.Diff, -40);
    assert_eq!(
        watch_other(&mut boris, &mut alice, 450).await.heals(),
        [(warrior, 210)]
    );
    // The rest does not do for a second one.
    lock_on(&mut alice, DEAR_LOCK, warrior).await;
    alice.send(fire()).await;
    let end = loop {
        let end = alice.receive_next::<S_ACTION_END>().await;
        if end.SkillId == action(DEAR_LOCK) {
            break end;
        }
    };
    assert_eq!(end.Type, 13);
    let refused = alice.receive_next::<S_CANNOT_START_SKILL>().await;
    assert_eq!(refused.SkillId, action(DEAR_SHOT));
    assert!(
        watch_other(&mut boris, &mut alice, 450)
            .await
            .heals()
            .is_empty()
    );
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_buff_reaches_the_party_and_no_stranger() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(PRIEST, 400.0, [200, 100]).await;
    let (healer, warrior) = (player_game_id(1), player_game_id(2));
    alice.send(cast(STARS)).await;
    alice.receive_next::<S_ACTION_END>().await;
    assert_eq!(
        watch_other(&mut boris, &mut alice, 100).await.begun,
        [(healer, STARS_BUFF)]
    );
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(cast(STARS)).await;
    alice.receive_next::<S_ACTION_END>().await;
    let seen = watch_other(&mut boris, &mut alice, 100).await;
    // The healer has it already.
    assert_eq!(
        (&seen.begun[..], seen.refreshed),
        (&[(warrior, STARS_BUFF)][..], 1)
    );
    assert!(seen.results.is_empty());
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn healing_immersion_heals_around_the_locked_ally() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(PRIEST, 400.0, [200, 100]).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    let warrior = player_game_id(2);
    lock_on(&mut alice, IMMERSION_LOCK, warrior).await;
    alice
        .send(C_START_TARGETED_SKILL {
            SkillId: action(IMMERSION),
            X: AT[0],
            Y: AT[1],
            Z: AT[2],
            Targets: vec![TargetedSkillTarget {
                GameId: warrior,
                ..Default::default()
            }],
            ..Default::default()
        })
        .await;
    let seen = watch_other(&mut boris, &mut alice, 450).await;
    assert_eq!(seen.begun, [(warrior, 801_650)]);
    // The healer stands 400 units away from him.
    assert_eq!(seen.heals(), [(warrior, 3_149)]);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn restorative_burst_gives_everybody_standing_in_it_its_healing_once() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(PRIEST, 150.0, [200, 100]).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(cast(BURST)).await;
    tokio::time::sleep(Duration::from_millis(1_300)).await;
    // His own session gives the Warrior his buff.
    boris.frames_so_far().await;
    let seen = watch(&mut alice, 0).await;
    let mut begun = seen.begun.clone();
    begun.sort_unstable();
    // It lies 100 units ahead of the healer and reaches both.
    let (healer, warrior) = (player_game_id(1), player_game_id(2));
    assert_eq!(begun, [(healer, BURST_BUFF), (warrior, BURST_BUFF)]);
    assert_eq!(seen.refreshed, 0);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn holy_burst_heals_strangers_on_its_way_and_around_its_end() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(PRIEST, 220.0, [200, 100]).await;
    alice.send(cast(HOLY_BURST)).await;
    let seen = watch_other(&mut boris, &mut alice, 1_200).await;
    let (healer, warrior) = (player_game_id(1), player_game_id(2));
    // The healer stands where it starts, but too far from where it bursts.
    assert_eq!(
        seen.heals(),
        [(healer, 800), (warrior, 800), (warrior, 1_200)]
    );
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn boomerang_pulse_heals_the_party_out_and_back() {
    let (_temp, mut alice, mut boris, server) = healer_and_warrior(MYSTIC, 200.0, [200, 100]).await;
    let warrior = player_game_id(2);
    alice.send(cast(BOOMERANG)).await;
    assert_eq!(watch_other(&mut boris, &mut alice, 2_200).await.heals(), []);
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(cast(BOOMERANG)).await;
    // The way back takes longer on a slow machine.
    assert_eq!(
        watch_other(&mut boris, &mut alice, 4_000).await.heals(),
        [(warrior, 582), (warrior, 582)]
    );
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_heal_is_paid_when_it_works_and_ends_unpaid() {
    let (_temp, mut alice, boris, server) = healer_and_warrior(PRIEST, 100.0, [200, 100]).await;
    alice.send(cast(COSTLY)).await;
    let paid = loop {
        let change = alice.receive_next::<S_PLAYER_CHANGE_MP>().await;
        if change.Diff < 0 {
            break change;
        }
    };
    // Not when the skill begins.
    assert_eq!(paid.Diff, -30);
    assert_eq!(watch(&mut alice, 450).await.results.len(), 1);
    // She began with 50 MP. Whatever she regains is less than the 10 she lacks.
    alice.send(cast(COSTLY)).await;
    let end = alice.receive_next::<S_ACTION_END>().await;
    assert_eq!(end.Type, 13);
    assert!(watch(&mut alice, 450).await.results.is_empty());
    drop((alice, boris));
    server.await.unwrap();
}
