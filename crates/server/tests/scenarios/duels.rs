// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const DUEL: i32 = 11;
pub(super) const JAB: u32 = 10100;
pub(super) const FINISHER: u32 = 10200;
const BLOCK: u32 = 20100;
const SHOVE: u32 = 170_100;
const THROW: u32 = 10300;
/// Carries its caster 200 units ahead within two seconds.
const LUNGE: u32 = 10400;
/// Gives four Edge.
const RAIN: u32 = 360_130;
const SCYTHE: u32 = 300_100;
/// Has no power, but leaves a debuff.
const SHOUT: u32 = 10600;
/// Sends out a blade that strikes everybody once, however often it looks.
const BLADE: u32 = 10500;

/// Two characters who stand together, with a weak and a deadly skill.
async fn duelists() -> (
    TestClient,
    TestClient,
    tokio::task::JoinHandle<()>,
    tempfile::TempDir,
) {
    duelists_in(tempfile::tempdir().unwrap()).await
}

/// The same with what the test has put into the catalog of `temp`.
async fn duelists_in(
    temp: tempfile::TempDir,
) -> (
    TestClient,
    TestClient,
    tokio::task::JoinHandle<()>,
    tempfile::TempDir,
) {
    duelists_after(temp, "").await
}

/// The same with a database that `sql` has changed before they log in.
pub(super) async fn duelists_after(
    temp: tempfile::TempDir,
    sql: &str,
) -> (
    TestClient,
    TestClient,
    tokio::task::JoinHandle<()>,
    tempfile::TempDir,
) {
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute_batch(sql).unwrap();
    drop(connection);
    let skill = |id: u32, multiplier: f32| {
        format!(
            r#"{{"TemplateId": 10101, "SkillId": {id}, "AttackRange": 300.0, "AttackAngle": 360.0,
                "DamageMultiplier": {multiplier:.1}, "StageDurationsMs": [100]}}"#
        )
    };
    put(
        &temp,
        "player_skills.json",
        format!(
            r#"[{}, {}, {{"TemplateId": 10101, "SkillId": {BLOCK}, "Defence": {{}}}},
                {{"TemplateId": 10101, "SkillId": {LUNGE}, "IsNonDamaging": true,
                  "RootMotionDistance": 200.0, "StageDurationsMs": [10000]}},
                {{"TemplateId": 10101, "SkillId": {RAIN}, "StageDurationsMs": [100],
                  "Impacts": [{{"DelayMs": 0, "Power": 1.0, "TargetingIndex": 12,
                    "Areas": [{{"Radius": 300.0, "Atk": 1.0}}]}}]}},
                {{"TemplateId": 10101, "SkillId": {SCYTHE}, "StageDurationsMs": [100], "TotalAtk": 10.0,
                  "Impacts": [{{"DelayMs": 0, "Power": 10.0, "Areas": [{{"Radius": 300.0, "Atk": 1.0}}]}}]}},
                {{"TemplateId": 10101, "SkillId": {BLADE}, "StageDurationsMs": [100],
                  "Launches": [{{"SkillId": 10520, "Speed": 100.0, "Range": 100.0, "Radius": 60.0}}]}},
                {{"TemplateId": 10101, "SkillId": 10520, "TotalAtk": 1.0, "LifeMs": 500,
                  "Impacts": [{{"DelayMs": 0, "IntervalMs": 100, "UntilMs": 400, "TargetingId": 1,
                    "Power": 1.0, "Areas": [{{"Radius": 300.0, "Atk": 1.0}}]}}]}},
                {{"TemplateId": 10101, "SkillId": {SHOUT}, "StageDurationsMs": [100],
                  "Impacts": [{{"DelayMs": 0, "Power": 0.0, "Areas": [{{"Radius": 300.0, "Atk": 0.0}}]}}],
                  "TargetAbnormalities": [{{"DelayMs": 0, "AbnormalityId": 18806}}]}},
                {{"TemplateId": 10101, "SkillId": {THROW}, "StageDurationsMs": [100], "TotalAtk": 1.0,
                  "Impacts": [{{"DelayMs": 0, "Power": 1.0, "TargetingId": -1, "Areas": [{{"Radius": 300.0,
                    "Atk": 1.0, "Reaction": {{"PvpBasicRate": 1000000.0, "BasicMotion": 2}}}}]}}]}},
                {{"TemplateId": 10101, "SkillId": {SHOVE}, "StageDurationsMs": [100], "TotalAtk": 1.0,
                  "Impacts": [{{"DelayMs": 0, "Power": 1.0, "TargetingId": -1, "Areas": [{{"Radius": 300.0,
                    "Atk": 1.0, "Reaction": {{"PvpBasicRate": 1000000.0, "BasicMotion": 1, "Push": {{
                      "Value": 120.0, "Speed": 500.0, "EndSpeed": 500.0}}}}}}]}}]}}]"#,
            skill(JAB, 0.1),
            skill(FINISHER, 1000.0)
        ),
    );
    put(
        &temp,
        "reactions.json",
        r#"[{"Body":10101,"Motion":2,"ReactionId":1010102,"DurationMs":5000,"FrontMs":200},{"Body":10101,"Motion":1,"ReactionId":1010101,"DurationMs":850}]"#,
    );
    blocks::grant_block_value(&temp, 1000);
    // Reflecting passivities a GM may put on.
    put(
        &temp,
        "passivities.json",
        r#"[{"Id":1,"Type":109,"Method":2,"Value":1000.0,"Condition":16},
            {"Id":2,"Type":203,"Method":3,"Value":0.5,"Condition":0,"MobSize":"Player"},
            {"Id":3,"Type":203,"Method":3,"Value":1000.0,"Condition":0},
            {"Id":4,"Type":156,"Method":4,"Value":18806,"Condition":25,"MobSize":"Player"},
            {"Id":5,"Type":156,"Method":4,"Value":18807,"Condition":25,"MobSize":"Monster"}]"#,
    );
    put(
        &temp,
        "abnormalities.json",
        r#"[{"Id":18806,"DurationMs":60000,"Kind":1},{"Id":18807,"DurationMs":60000,"Kind":2},
            {"Id":500800,"DurationMs":60000,"Kind":3},
            {"Id":98000097,"DurationMs":60000,"Kind":4,"IsBuff":true,"Immunity":1}]"#,
    );
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    (alice, boris, server, temp)
}

async fn ask(alice: &mut TestClient, boris: &mut TestClient) -> i32 {
    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: DUEL,
            ..Default::default()
        })
        .await;
    let shown = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    let request = boris.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(shown, request);
    assert_eq!((request.Type, request.Time), (DUEL, 30_000));
    request.Id
}

/// Agrees on a duel: its countdown runs.
pub(super) async fn agree(alice: &mut TestClient, boris: &mut TestClient) {
    let id = ask(alice, boris).await;
    boris.send(C_ACCEPT_CONTRACT { Type: DUEL, Id: id }).await;
    for client in [alice, boris] {
        let accepted = client.receive_next::<S_ACCEPT_CONTRACT>().await;
        assert_ne!(accepted.SenderId, accepted.RecipientId);
        assert_eq!(client.receive_next::<S_DUEL_START>().await.Countdown, 5000);
    }
}

pub(super) async fn begin(alice: &mut TestClient, boris: &mut TestClient) {
    agree(alice, boris).await;
    // The countdown outlasts the read deadline of the test client.
    // The countdown runs.
    for client in [alice, boris] {
        assert_eq!(client.receive_next::<S_CHANGE_RELATION>().await.Relation, 5);
        assert!(client.receive_next::<S_SHOW_HP>().await.Enemy);
    }
}

/// Gives the player a passivity of the catalog, as a GM may.
async fn put_on(client: &mut TestClient, passivity: u32) {
    client
        .send(C_CHAT {
            Channel: 0,
            Message: format!("/@passive_on {passivity}"),
        })
        .await;
    client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
}

pub(super) fn swing(skill: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | u64::from(skill),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_duel_lets_two_players_fight_until_one_is_beaten() {
    let (mut alice, mut boris, server, _temp) = duelists().await;

    // Outside a duel a swing does not hurt the player next to it.
    alice.send(swing(FINISHER)).await;
    let action = boris.receive_next::<S_ACTION_END>().await;
    begin(&mut alice, &mut boris).await;

    alice.send(swing(JAB)).await;
    let hit = boris.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Source, action.GameId);
    let hp = boris.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!(hp.Target, hit.Target);
    assert_eq!(hp.CurHp, hp.MaxHp - hit.Value, "the first swing did hurt");
    alice.receive_next::<S_ACTION_END>().await;

    // A deadly blow leaves the beaten player one HP and ends the duel.
    alice.send(swing(FINISHER)).await;
    boris.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(boris.receive_next::<S_CREATURE_CHANGE_HP>().await.CurHp, 1);
    let tag = alice.receive_next::<S_DUEL_TAG>().await;
    assert_eq!((tag.Winner, tag.Loser), (hit.Source, hit.Target));
    for (client, result) in [(&mut alice, 0), (&mut boris, 1)] {
        assert_eq!(client.receive_next::<S_CHANGE_RELATION>().await.Relation, 1);
        assert_eq!(client.receive_next::<S_DUEL_END>().await.Result, result);
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_struck_duelist_stays_in_the_fight_for_twenty_seconds() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    begin(&mut alice, &mut boris).await;
    alice.send(swing(JAB)).await;
    let hit = boris.receive_next::<S_EACH_SKILL_RESULT>().await;
    let struck = tokio::time::Instant::now();
    for fights in [1, 0] {
        loop {
            let status = boris.receive_next::<S_USER_STATUS>().await;
            if (status.GameId, status.Status) == (hit.Target, fights) {
                break;
            }
        }
    }
    let rest = struck.elapsed().as_secs_f32();
    assert!((19.0..25.0).contains(&rest), "{rest}");
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn edge_builds_on_a_duelist_and_explodes_once() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    begin(&mut alice, &mut boris).await;
    let mut edge = Vec::new();
    for _ in 0..3 {
        alice.send(swing(RAIN)).await;
        edge.push(alice.receive_next::<S_PLAYER_STAT_UPDATE>().await.Edge);
        alice.receive_next::<S_ACTION_END>().await;
    }
    assert_eq!(edge, [4, 8, 10]);
    // 1 x 3 x 1.58 x 10 / ((1 + 1) x 1.3 defence) = 18.2; critical hits on players have 1.4 times the power.
    for (explodes, power) in [(true, 13.5), (false, 1.0)] {
        alice.send(swing(SCYTHE)).await;
        let hit = alice.receive_next::<S_EACH_SKILL_RESULT>().await;
        let expected = 47.4 / 2.6 * power * if hit.Crit { 1.4 } else { 1.0 };
        assert_eq!(hit.StackExplode, explodes);
        assert!(
            (hit.Value as f64 - expected).abs() <= 1.0,
            "{} for {expected}",
            hit.Value
        );
        alice.receive_next::<S_ACTION_END>().await;
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_blade_that_keeps_striking_hurts_a_duelist_once() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    begin(&mut alice, &mut boris).await;
    alice.send(swing(BLADE)).await;
    let mut hits = 0;
    loop {
        let frame = alice.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_EACH_SKILL_RESULT::OPCODE => hits += 1,
            S_DESPAWN_PROJECTILE::OPCODE => break,
            _ => {}
        }
    }
    assert_eq!(hits, 1);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_duelist_is_thrown_down_and_cannot_strike_back_from_the_ground() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    begin(&mut alice, &mut boris).await;
    boris.send(swing(LUNGE)).await;
    boris.receive_next::<S_ACTION_STAGE>().await;
    // 20 units a second, for ten seconds: late as a slow machine may be, he is on his way.
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    alice.send(swing(THROW)).await;
    let hit = boris.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert!(hit.ReactionEnable);
    // The throw finds him on the way of his lunge.
    let covered = hit.ReactionX - 16260.0;
    assert!((20.0..195.0).contains(&covered), "covered {covered}");
    assert_eq!(hit.ReactionSkillId, (1 << 32) | (2 << 28) | 1_010_102);
    boris.send(swing(JAB)).await;
    boris.receive_next::<S_CANNOT_START_SKILL>().await;
    // Both see him get up again.
    for client in [&mut boris, &mut alice] {
        loop {
            let end = client.receive_next::<S_ACTION_END>().await;
            if end.GameId == hit.Target {
                assert_eq!(end.X, hit.ReactionX);
                // His own lunge ends first.
                if end.Type == 9 {
                    continue;
                }
                assert_eq!(
                    (end.SkillId, end.ActionId),
                    (hit.ReactionSkillId, hit.ReactionId)
                );
                break;
            }
        }
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_duelist_is_pushed_away() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    begin(&mut alice, &mut boris).await;
    alice.send(swing(SHOVE)).await;
    let hit = boris.receive_next::<S_EACH_SKILL_RESULT>().await;
    // Both stand on one spot: it goes where Alice faces.
    assert!(hit.ReactionPush);
    assert_eq!((hit.ReactionX, hit.ReactionY), (16_380.0, 1_253.0));
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_gate_stops_a_pushed_duelist() {
    let temp = tempfile::tempdir().unwrap();
    reactions::put_gate(&temp, 16_350.0);
    let (mut alice, mut boris, server, _temp) = duelists_in(temp).await;
    begin(&mut alice, &mut boris).await;
    alice.send(swing(SHOVE)).await;
    // The shove strikes the gate as well.
    let hit = loop {
        let hit = boris.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Target == player_game_id(2) {
            break hit;
        }
    };
    assert!(hit.ReactionPush);
    assert!((hit.ReactionX - 16_310.0).abs() < 1.0, "{}", hit.ReactionX);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_blow_wakes_a_sleeping_duelist_but_a_reflection_does_not() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    put_on(&mut boris, 2).await;
    begin(&mut alice, &mut boris).await;
    for client in [&mut boris, &mut alice] {
        client
            .send(C_CHAT {
                Channel: 0,
                Message: "/@abnormality 500800 60000".into(),
            })
            .await;
    }
    alice.send(swing(JAB)).await;
    let hit = alice.receive_next::<S_EACH_SKILL_RESULT>().await;
    // Alice loses HP as well, and sleeps on.
    let woken = alice.receive_next::<S_ABNORMALITY_END>().await;
    assert_eq!((woken.Target, woken.Id), (hit.Target, 500_800));
    alice.receive_next::<S_ACTION_END>().await;
    alice.send(swing(JAB)).await;
    loop {
        let packet = alice.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_END => panic!("the reflection woke her"),
            opcode::S_ACTION_END => break,
            _ => {}
        }
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_duelist_reflects_damage_which_can_decide_the_duel() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    // Both reflect, but a reflection is no hit that the other could throw back.
    put_on(&mut alice, 2).await;
    put_on(&mut boris, 2).await;
    begin(&mut alice, &mut boris).await;
    alice.send(swing(JAB)).await;
    let hit = alice.receive_next::<S_EACH_SKILL_RESULT>().await;
    let struck = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!((struck.Target, struck.Diff), (hit.Target, -hit.Value));
    let back = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!((back.Target, back.Source), (hit.Source, hit.Target));
    assert_eq!(back.Diff, -(hit.Value / 2));
    boris.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!(boris.receive_next::<S_CREATURE_CHANGE_HP>().await, back);

    // However large the share, no more comes back than Boris had left. The second time that is
    // more than Alice has: it beats her, with one HP.
    put_on(&mut boris, 3).await;
    let mut left = struck.CurHp;
    for beaten in [false, true] {
        alice.receive_next::<S_ACTION_END>().await;
        alice.send(swing(JAB)).await;
        let struck = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
        let back = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
        if beaten {
            assert_eq!(back.CurHp, 1);
        } else {
            assert_eq!(back.Diff, -left);
        }
        left = struck.CurHp;
    }
    let tag = boris.receive_next::<S_DUEL_TAG>().await;
    assert_eq!((tag.Winner, tag.Loser), (hit.Target, hit.Source));
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn debuffs_of_pvp_gear_come_with_the_hits_of_a_duelist() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    // Stagnant Tide, for players only, and one for monsters.
    put_on(&mut alice, 4).await;
    put_on(&mut alice, 5).await;
    begin(&mut alice, &mut boris).await;
    alice.send(swing(JAB)).await;
    let hit = boris.receive_next::<S_EACH_SKILL_RESULT>().await;
    let debuff = boris.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((debuff.Target, debuff.Id), (hit.Target, 18_806));
    alice.receive_next::<S_ACTION_END>().await;
    alice.send(swing(JAB)).await;
    boris.receive_next::<S_EACH_SKILL_RESULT>().await;
    // Again the one, and never the other.
    loop {
        let packet = boris.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_BEGIN => panic!("the debuff for monsters"),
            opcode::S_ABNORMALITY_REFRESH => break,
            _ => {}
        }
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn duels_can_be_refused_given_up_and_abandoned() {
    let (mut alice, mut boris, server, _temp) = duelists().await;

    let id = ask(&mut alice, &mut boris).await;
    alice.send(C_ACCEPT_CONTRACT { Type: DUEL, Id: id }).await; // Only the recipient may answer.
    boris.send(C_REJECT_CONTRACT { Type: DUEL, Id: id }).await;
    assert_eq!(alice.receive_next::<S_REJECT_CONTRACT>().await.Id, id);

    begin(&mut alice, &mut boris).await;
    boris.send(C_DUEL_CANCEL {}).await;
    assert_eq!(boris.receive_next::<S_DUEL_END>().await.Result, 2);
    assert_eq!(alice.receive_next::<S_DUEL_END>().await.Result, 0);

    begin(&mut alice, &mut boris).await;
    drop(boris);
    assert_eq!(alice.receive_next::<S_DUEL_END>().await.Result, 0);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_duelist_pays_for_a_block_with_stamina_until_it_cannot() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    begin(&mut alice, &mut boris).await;
    let block = (1u64 << 28) | u64::from(BLOCK);
    boris
        .send(C_PRESS_SKILL {
            SkillId: block,
            Press: true,
            X: 16270.0,
            Y: 1253.0,
            Z: -4410.0,
            // Toward Alice.
            Heading: i16::MIN,
        })
        .await;
    alice.receive_next::<S_ACTION_STAGE>().await;

    // The block holds: no damage, a Warrior pays 0.35 of the maximum per block value.
    alice.send(swing(JAB)).await;
    let defended = boris.receive_next::<S_DEFEND_SUCCESS>().await;
    assert_eq!(defended.SkillId & 0xffff_ffff, swing(JAB).SkillId);
    assert!((1..1500).contains(&defended.Stamina), "{defended:?}");
    let paid = boris.receive_next::<S_PLAYER_CHANGE_STAMINA>().await;
    assert_eq!(1500 - paid.Current, defended.Stamina as i32 + 1);
    alice.receive_next::<S_ACTION_END>().await;

    // A blow the stamina cannot pay for comes through, and still leaves one HP.
    alice.send(swing(FINISHER)).await;
    loop {
        let packet = boris.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_DEFEND_SUCCESS => panic!("a broken guard reported a success"),
            opcode::S_CREATURE_CHANGE_HP => {
                assert_eq!(S_CREATURE_CHANGE_HP::decode(&packet).unwrap().CurHp, 1);
                break;
            }
            _ => {}
        }
    }
    // The block goes on until it is let go.
    alice.receive_next::<S_ACTION_END>().await;
    let seen = boris.frames_so_far().await;
    let ended = |frame: &Vec<u8>| {
        field_u16(frame, 2).unwrap() == opcode::S_ACTION_END
            && S_ACTION_END::decode(frame).unwrap().SkillId == block
    };
    assert!(!seen.iter().any(ended));
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_duelists_linked_debuff_takes_a_share_of_the_attackers_resistance() {
    let temp = tempfile::tempdir().unwrap();
    let db = abnormality_stats::strong_gear(&temp, 1_500);
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    begin(&mut alice, &mut boris).await;
    alice.send(swing(10200)).await;
    let debuff = boris.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!(debuff.Id, 200_302);
    // Boris has no resistance of his own; the cut is a fifth of the 100,000 Alice has.
    let stats = boris.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(
        [stats.DefensePhysicalBonus, stats.DefenseMagicalBonus],
        [-20_000, -20_000]
    );
    boris.receive_next::<S_ABNORMALITY_END>().await;
    let stats = boris.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(
        [stats.DefensePhysicalBonus, stats.DefenseMagicalBonus],
        [0, 0]
    );
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_duelists_glyph_strengthens_the_value_of_a_linked_debuff_not_the_link() {
    let temp = tempfile::tempdir().unwrap();
    let db = abnormality_stats::strong_gear(&temp, 60_000);
    put(
        &temp,
        "abnormalities.json",
        r#"[{"Id":200302,"DurationMs":60000,"Kind":22409,"StatEffects":[
            {"Type":1003,"Method":2,"Value":-1000.0,"StatLink":{"SourceType":1003,"Ratio":-0.2}},
            {"Type":1004,"Method":2,"Value":-1000.0}]}]"#,
    );
    put(
        &temp,
        "passivities.json",
        r#"[{"Id":1,"Type":162,"Method":3,"Value":1.5,"Condition":25,"AbnormalityKind":22409}]"#,
    );
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    put_on(&mut alice, 1).await;
    begin(&mut alice, &mut boris).await;
    alice.send(swing(10200)).await;
    assert_eq!(
        boris.receive_next::<S_ABNORMALITY_BEGIN>().await.Id,
        200_302
    );
    // Half as much again of the 1,000, and a fifth of the 100,000 Alice has.
    let stats = boris.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(
        [stats.DefensePhysicalBonus, stats.DefenseMagicalBonus],
        [-21_500, -1_500]
    );
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_shout_misses_who_ignores_attacks() {
    let (mut alice, mut boris, server, _temp) = duelists().await;
    begin(&mut alice, &mut boris).await;
    let command = |text: &str| C_CHAT {
        Channel: 0,
        Message: text.into(),
    };
    boris.send(command("/@abnormality 98000097 60000")).await;
    assert_eq!(
        boris.receive_next::<S_ABNORMALITY_BEGIN>().await.Id,
        98_000_097
    );
    alice.send(swing(SHOUT)).await;
    alice.receive_next::<S_ACTION_END>().await;
    // The next thing that begins or ends for Boris is the end of the immunity.
    boris.send(command("/@abnormality_off 98000097")).await;
    loop {
        let packet = boris.read().await;
        let code = field_u16(&packet, 2).unwrap();
        assert_ne!(code, opcode::S_ABNORMALITY_BEGIN);
        if code == opcode::S_ABNORMALITY_END {
            break;
        }
    }
    alice.send(swing(SHOUT)).await;
    assert_eq!(boris.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 18_806);
    drop((alice, boris));
    server.await.unwrap();
}
