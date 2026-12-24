// SPDX-License-Identifier: AGPL-3.0-only
//! Passive skills that classes learn: what they draw on, answer and shorten.

use super::class_mechanics::{before_a_target, blow, cast, learned, world_with_a_target};
use super::*;

/// Passive skills of `class`, next to the `skills` it may start.
fn with_passives(class: i32, skills: &[u32], passives: &[u32]) -> (&'static str, String) {
    let (name, list) = learned(class, skills);
    let rows: String = passives
        .iter()
        .map(|id| {
            format!(
                r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":false,"Race":-1,"Gender":-1}},"#
            )
        })
        .collect();
    (name, list.replacen('[', &format!("[{rows}"), 1))
}

fn console(text: &str) -> C_CHAT {
    C_CHAT {
        Channel: 0,
        Message: format!("/@{text}"),
    }
}

#[tokio::test]
async fn a_passive_draws_its_strength_from_another_stat() {
    const PLAIN: u32 = 11_200;
    const ARIA: u32 = 180_600;
    // Spell Aria: 0.00004 of the maximum MP joins the damage of its skills.
    let aria = blow(10_105, ARIA).replacen('{', r#"{"Categories":[160],"#, 1);
    let files = [
        (
            "player_skills.json",
            format!("[{},{aria}]", blow(10_105, PLAIN)),
        ),
        with_passives(4, &[PLAIN, ARIA], &[15_110]),
        (
            "passivities.json",
            r#"[{"Id":15110,"Type":152,"Method":3,"Value":1.0,"Condition":25,"ConditionValue":3.0,
                 "SkillCategory":160}]"#
                .into(),
        ),
    ];
    let (_temp, mut client, _, server) = before_a_target(4, &files).await;
    let plain = cast(&mut client, PLAIN, 0).await.hits[0].1;
    let strong = cast(&mut client, ARIA, 0).await.hits[0].1 / plain;
    // A Sorcerer has 2,600 MP without gear.
    assert!((strong - 1.104).abs() < 0.02, "{strong}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_hit_shortens_another_cooldown_once_however_many_it_strikes() {
    const DRAW: u32 = 290_100;
    const SCYTHE: u32 = 300_100;
    // Ready Blades: half a second less for Scythe with each Blade Draw that hits.
    let draw = blow(10_101, DRAW).replacen('{', r#"{"Categories":[1029],"#, 1);
    let scythe =
        blow(10_101, SCYTHE).replacen('{', r#"{"Categories":[1030],"CooldownMs":20000,"#, 1);
    let files = [
        ("player_skills.json", format!("[{draw},{scythe}]")),
        with_passives(0, &[DRAW, SCYTHE], &[11_050]),
        (
            "passivities.json",
            r#"[{"Id":11050,"Type":192,"Method":2,"Value":500.0,"Condition":25,"ConditionValue":3.0,
                 "Once":true,"SkillCategory":1029}]"#
                .into(),
        ),
        (
            "spawns.tsv",
            "header\n5\t9\t92\t16340\t1253\t-4410\n5\t9\t92\t16340\t1303\t-4410\n".into(),
        ),
    ];
    let (_temp, mut client, _, server) = before_a_target(0, &files).await;
    assert_eq!(cast(&mut client, SCYTHE, 0).await.hits.len(), 2);
    let begun = tokio::time::Instant::now();
    client
        .send(C_START_SKILL {
            SkillId: action(DRAW),
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    let left = client.receive_next::<S_DECREASE_COOLTIME_SKILL>().await;
    assert_eq!(left.SkillId, action(SCYTHE));
    let expected = 19_500 - begun.elapsed().as_millis() as i64;
    assert!(
        (i64::from(left.Cooldown) - expected).abs() < 400,
        "{} {expected}",
        left.Cooldown
    );
    // Two monsters were struck, but there is no second cut.
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let code = field_u16(&client.read().await, 2).unwrap();
        assert_ne!(code, opcode::S_DECREASE_COOLTIME_SKILL);
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn own_hits_bring_what_a_passive_or_a_running_buff_asks_for() {
    const STRIKE: u32 = 60_100;
    const RUSH: u32 = 301_800;
    const COLD_BLOOD: u32 = 300_800;
    const STACK: u32 = 401_601;
    let abnormality = |id: u32, kind: i32| {
        format!(r#"{{"Id":{id},"DurationMs":20000,"IsBuff":true,"Kind":{kind}}}"#)
    };
    let abnormalities = [
        abnormality(RUSH, 1811),
        abnormality(COLD_BLOOD, 22),
        abnormality(STACK, 1490),
    ];
    let files = [
        ("player_skills.json", format!("[{}]", blow(10_104, STRIKE))),
        with_passives(3, &[STRIKE], &[13_070, 14_071]),
        (
            "passivities.json",
            // Energy Rush while an abnormality of kind 22 runs; stacks until a critical hit; and
            // two that a GM puts on: never and always critical.
            r#"[{"Id":13070,"Type":184,"Method":4,"Value":301800.0,"Condition":38,"ConditionValue":22.0},
                {"Id":14071,"Type":184,"Method":4,"Value":401601.0,"Condition":25,"MobSize":"Monster"},
                {"Id":1,"Type":155,"Method":3,"Value":0.0001,"Condition":25},
                {"Id":2,"Type":155,"Method":2,"Value":10.0,"Condition":25}]"#
                .into(),
        ),
        ("abnormalities.json", format!("[{}]", abnormalities.join(","))),
    ];
    let (_temp, mut client, _, server) = before_a_target(3, &files).await;
    client.send(console("passive_on 1")).await;
    let first = cast(&mut client, STRIKE, 0).await;
    assert_eq!(first.begun, [STACK]);
    // More stacks as long as no hit is critical.
    client
        .send(console(&format!("abnormality {COLD_BLOOD} 20000")))
        .await;
    let second = cast(&mut client, STRIKE, 0).await;
    assert!(second.renewed.contains(&STACK), "{:?}", second.renewed);
    assert!(second.begun.contains(&RUSH), "{:?}", second.begun);
    client.send(console("passive_off 1")).await;
    client.send(console("passive_on 2")).await;
    let critical = cast(&mut client, STRIKE, 0).await;
    assert_eq!(critical.ended, [STACK]);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_full_rage_and_a_held_skill_bring_their_passives() {
    const HOLD: u32 = 100_100;
    const CALM: u32 = 10_153_530;
    const RAGE: u32 = 401_703;
    let files = [
        (
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10111,"SkillId":{HOLD},"IsHeld":true,"IsNonDamaging":true,
                     "Categories":[13],"StageDurationsMs":[3000]}}]"#
            ),
        ),
        with_passives(10, &[HOLD], &[92_014, 14_090]),
        (
            "passivities.json",
            r#"[{"Id":92014,"Type":255,"Method":4,"Value":10153530.0,"Condition":102,
                 "ConditionValue":0.75},
                {"Id":14090,"Type":248,"Method":0,"Value":401703.0,"Condition":0,"SkillCategory":13}]"#
                .into(),
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{CALM},"DurationMs":2147483647,"IsBuff":true}},
                    {{"Id":{RAGE},"DurationMs":2147483647,"IsBuff":true}}]"#
            ),
        ),
    ];
    let (_temp, mut client, _, server) = before_a_target(10, &files).await;
    // 2,250 of 3,000 are three quarters.
    client.send(console("add_st 2200")).await;
    client.send(console("add_st 100")).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, CALM);
    client.send(console("add_st -1000")).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_END>().await.Id, CALM);
    let press = |press| C_PRESS_SKILL {
        SkillId: action(HOLD),
        Press: press,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(press(true)).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, RAGE);
    client.send(press(false)).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_END>().await.Id, RAGE);
    // It does not come along on a journey either.
    client.send(press(true)).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, RAGE);
    client.send(console("teleport 9017 0 0 0")).await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_END>().await.Id, RAGE);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_perfect_block_and_a_wound_are_answered() {
    // The Lancer's Thorn Shield (12026) and the Berserker's 14102 answer monsters only, so they
    // stay silent in this duel; see `blocks.rs` for a monster.
    const JAB: u32 = 10_100;
    const STAND_FAST: u32 = 20_200;
    const THORNS: u32 = 201_820;
    const WOUND: u32 = 401_704;
    let skills = [
        blow(10_102, JAB),
        format!(r#"{{"TemplateId":10102,"SkillId":{STAND_FAST},"Defence":{{}}}}"#),
    ];
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        with_passives(1, &[JAB, STAND_FAST], &[1, 2, 3, 12_026, 14_102]),
        (
            "passivities.json",
            r#"[{"Id":1,"Type":109,"Method":2,"Value":1000000.0,"Condition":16},
                {"Id":2,"Type":252,"Method":4,"Value":201820.0,"Condition":0},
                {"Id":3,"Type":106,"Method":4,"Value":401704.0,"Condition":15,"ConditionValue":3.0},
                {"Id":12026,"Type":252,"Method":4,"Value":900001.0,"Condition":0,"MobSize":"Monster"},
                {"Id":14102,"Type":106,"Method":4,"Value":900002.0,"Condition":15,
                 "ConditionValue":3.0,"MobSize":"Monster"}]"#
                .into(),
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{THORNS},"DurationMs":100,"IsBuff":true}},
                    {{"Id":{WOUND},"DurationMs":100,"IsBuff":true}},
                    {{"Id":900001,"DurationMs":100,"IsBuff":true}},
                    {{"Id":900002,"DurationMs":100,"IsBuff":true}}]"#
            ),
        ),
        ("spawns.tsv", "header\n".into()),
    ];
    let (temp, db, address, server) = world_with_a_target(1, &files, 2).await;
    let boris = C_CREATE_USER {
        Name: "Boris".into(),
        Class: 1,
        ..Default::default()
    };
    db.lock().create("second", &boris).unwrap();
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute_batch(
            "UPDATE characters SET zone_id=5,x=16320,y=1253,z=-4410,heading=0,level=65,
             hp=1000000,mp=100000 WHERE id=2",
        )
        .unwrap();
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    super::duels::begin(&mut alice, &mut boris).await;

    cast(&mut alice, JAB, 0).await;
    assert_eq!(boris.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, WOUND);
    let block = C_PRESS_SKILL {
        SkillId: action(STAND_FAST),
        Press: true,
        X: 16320.0,
        Y: 1253.0,
        Z: -4410.0,
        // Toward Alice.
        Heading: i16::MIN,
    };
    boris.send(block).await;
    boris.receive_next::<S_ACTION_STAGE>().await;
    cast(&mut alice, JAB, 0).await;
    assert!(boris.receive_next::<S_DEFEND_SUCCESS>().await.Perfect);
    assert_eq!(boris.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, THORNS);
    // Half a second after its start the block is an ordinary one.
    tokio::time::sleep(Duration::from_millis(600)).await;
    cast(&mut alice, JAB, 200).await;
    assert!(!boris.receive_next::<S_DEFEND_SUCCESS>().await.Perfect);
    boris
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let code = field_u16(&boris.read().await, 2).unwrap();
        assert_ne!(code, opcode::S_ABNORMALITY_BEGIN);
        if code == opcode::S_RESPONSE_GAMESTAT_PONG {
            break;
        }
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_passivity_halves_the_damage_of_a_fall() {
    let world = Setup::new()
        .sql("UPDATE characters SET hp=1000000")
        .file(
            "passivities.json",
            r#"[{"Id":19302,"Type":223,"Method":3,"Value":0.5,"Condition":0}]"#,
        )
        .host(1)
        .await;
    let mut alice = world.alice().await;
    let report = |z: f32, kind: i32| C_PLAYER_LOCATION {
        X: 16_260.0,
        Y: 1_253.0,
        Z: z,
        DestX: 16_260.0,
        DestY: 1_253.0,
        DestZ: z,
        MoveType: kind,
        ..Default::default()
    };
    let mut lost = Vec::new();
    for step in ["/@passive_off 19302", "/@passive_on 19302"] {
        alice.send(console(step)).await;
        alice.send(report(-3_800.0, 2)).await;
        alice.send(report(-4_400.0, 7)).await;
        let fall = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
        lost.push(-fall.Diff);
    }
    assert!(
        lost[1] > 0 && (lost[0] - 2 * lost[1]).abs() <= 1,
        "{lost:?}"
    );
    drop(alice);
    world.end().await;
}
