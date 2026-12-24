// SPDX-License-Identifier: AGPL-3.0-only
//! Chains of skills whose abnormalities open the next step and start the cooldown.

use super::class_mechanics::{action, before_a_target, blow, cast, learned, world_with_a_target};
use super::*;

/// Blade Waltz: the button, the skill it turns into, and the finisher of the chain.
const BUTTON: u32 = 400_100;
const WALTZ: u32 = 400_110;
const FINISHER: u32 = 400_112;
/// Marks the time in which the chain may go on; its end starts the cooldown of category 1040.
const READY: u32 = 104_100;
const OTHER: u32 = 10_100;
/// Resets the cooldown of category 7037 when it begins.
const PERSISTENCE: u32 = 28_133;

fn waltz() -> Vec<(&'static str, String)> {
    let with = |id: u32, more: &str| blow(10_101, id).replacen('{', &format!("{{{more},"), 1);
    let skills = [
        with(
            BUTTON,
            &format!(r#""Categories":[1040],"CooldownMs":3000,"RedirectSkillId":{WALTZ}"#),
        ),
        with(
            WALTZ,
            &format!(
                r#""Categories":[1040],"IsConnect":true,
                   "StartAbnormalities":[{{"AbnormalityId":{READY},"DelayMs":0}}],
                   "Connections":[{{"SkillId":{FINISHER},"RequiredAbnormality":{READY}}}]"#
            ),
        ),
        with(FINISHER, r#""Categories":[1040]"#),
        with(
            OTHER,
            r#""Categories":[7037],"CooldownMs":20000,
               "StartAbnormalities":[{"AbnormalityId":900001,"DelayMs":100}]"#,
        ),
    ];
    vec![
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(0, &[BUTTON, OTHER]),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{READY},"DurationMs":700,"IsBuff":true}},
                    {{"Id":{PERSISTENCE},"DurationMs":1000,"IsBuff":true}},
                    {{"Id":900001,"DurationMs":1000,"IsBuff":true}}]"#
            ),
        ),
    ]
}

fn press(skill: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: action(skill),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    }
}

/// What a press of the button does: the skill that plays, `None` when it is refused, and the
/// cooldowns that start until its end.
async fn chain(client: &mut TestClient) -> (Option<u32>, Vec<(u64, i32)>) {
    client.send(press(BUTTON)).await;
    let (mut played, mut cooldowns) = (None, Vec::new());
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_CANNOT_START_SKILL => return (None, cooldowns),
            opcode::S_ACTION_STAGE => {
                let stage = S_ACTION_STAGE::decode(&packet).unwrap();
                played = Some((stage.SkillId & 0xfff_ffff) as u32);
            }
            opcode::S_START_COOLTIME_SKILL => {
                let started = S_START_COOLTIME_SKILL::decode(&packet).unwrap();
                cooldowns.push((started.SkillId, started.Milliseconds));
            }
            opcode::S_ACTION_END => return (played, cooldowns),
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_chain_costs_its_cooldown_only_when_it_is_over() {
    let (_temp, mut client, _, server) = before_a_target(0, &waltz()).await;
    // The button turns into the first skill, which starts no cooldown yet.
    assert_eq!(chain(&mut client).await, (Some(WALTZ), Vec::new()));
    // The next press goes on with the chain and ends it.
    let (played, cooldowns) = chain(&mut client).await;
    assert_eq!(played, Some(FINISHER));
    assert!(cooldowns.contains(&(action(BUTTON), 3000)), "{cooldowns:?}");
    assert_eq!(chain(&mut client).await.0, None);
    tokio::time::sleep(Duration::from_millis(3100)).await;

    // A chain that is not continued cools down once its time is over, not from its first press.
    assert_eq!(chain(&mut client).await, (Some(WALTZ), Vec::new()));
    let started = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(
        (started.SkillId, started.Milliseconds),
        (action(BUTTON), 3000)
    );
    assert_eq!(chain(&mut client).await.0, None);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn an_abnormality_comes_after_its_delay_and_another_resets_a_cooldown() {
    let (_temp, mut client, _, server) = before_a_target(0, &waltz()).await;
    client.send(press(OTHER)).await;
    let started = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(started.Milliseconds, 20_000);
    client.receive_next::<S_ACTION_STAGE>().await;
    let begun = tokio::time::Instant::now();
    assert_eq!(
        client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id,
        900_001
    );
    assert!(begun.elapsed() > Duration::from_millis(50));
    client.receive_next::<S_ACTION_END>().await;
    client.send(press(OTHER)).await;
    client.receive_next::<S_CANNOT_START_SKILL>().await;
    client
        .send(C_CHAT {
            Channel: 0,
            Message: format!("/@abnormality {PERSISTENCE} 1000"),
        })
        .await;
    let reset = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!((reset.SkillId, reset.Milliseconds), (action(OTHER), 0));
    client.send(press(OTHER)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    drop(client);
    server.await.unwrap();
}

/// Cuts the running skill `skill`, as a client does.
async fn cut(client: &mut TestClient, skill: u32) {
    let cancel = C_CANCEL_SKILL {
        SkillId: action(skill),
        Type: 1,
    };
    client.send(cancel).await;
    client.receive_next::<S_ACTION_END>().await;
}

/// The skill that plays when the client asks for `skill`, `None` when it is refused.
async fn ask(client: &mut TestClient, skill: u32) -> Option<u32> {
    client.send(press(skill)).await;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_CANNOT_START_SKILL => return None,
            opcode::S_ACTION_STAGE => {
                let stage = S_ACTION_STAGE::decode(&packet).unwrap();
                return Some((stage.SkillId & 0xfff_ffff) as u32);
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_chain_that_is_cut_before_its_mark_costs_its_cooldown() {
    // Like Point Blank: the mark comes 100 ms after the start.
    let files: Vec<_> = waltz()
        .into_iter()
        .map(|(name, text)| {
            let early = format!(r#""AbnormalityId":{READY},"DelayMs":0"#);
            (name, text.replace(&early, &early.replace(":0", ":100")))
        })
        .collect();
    let (_temp, mut client, _, server) = before_a_target(0, &files).await;
    assert_eq!(ask(&mut client, BUTTON).await, Some(WALTZ));
    cut(&mut client, WALTZ).await;
    let started = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(
        (started.SkillId, started.Milliseconds),
        (action(BUTTON), 3000)
    );
    assert_eq!(ask(&mut client, BUTTON).await, None);
    tokio::time::sleep(Duration::from_millis(3100)).await;

    // Whole, it goes on as before.
    assert_eq!(chain(&mut client).await, (Some(WALTZ), Vec::new()));
    assert_eq!(chain(&mut client).await.0, Some(FINISHER));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_client_may_not_ask_for_a_step_without_its_chain() {
    const FIRST: u32 = 11_200;
    const SECOND: u32 = 11_201;
    let mut files = waltz();
    let combo = |id: u32, next: u32| {
        blow(10_101, id).replacen(
            '{',
            &format!(r#"{{"IsConnect":true,"ConnectNextSkillId":{next},"#),
            1,
        )
    };
    files[0].1 = files[0].1.replacen(
        '[',
        &format!("[{},{},", combo(FIRST, SECOND), combo(SECOND, 0)),
        1,
    );
    files[1] = learned(0, &[BUTTON, OTHER, FIRST]);
    let (_temp, mut client, _, server) = before_a_target(0, &files).await;
    for alone in [FINISHER, SECOND] {
        assert_eq!(ask(&mut client, alone).await, None, "{alone}");
    }
    // The first step costs what its button costs, also by its own name.
    assert_eq!(ask(&mut client, WALTZ).await, Some(WALTZ));
    client.receive_next::<S_ACTION_END>().await;
    assert_eq!(ask(&mut client, FINISHER).await, Some(FINISHER));
    client.receive_next::<S_ACTION_END>().await;
    for step in [WALTZ, FINISHER, BUTTON] {
        assert_eq!(ask(&mut client, step).await, None, "{step}");
    }
    // The GF client names the steps of basic attacks, and takes its time with it.
    assert_eq!(ask(&mut client, FIRST).await, Some(FIRST));
    client.receive_next::<S_ACTION_END>().await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(ask(&mut client, SECOND).await, Some(SECOND));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_step_that_shares_the_charges_of_its_button_spends_one() {
    // Savage Strike: two charges, whichever of the two skills plays.
    const STRIKE: u32 = 270_100;
    const AGAIN: u32 = 270_130;
    const MARK: u32 = 301_603;
    let with = |id: u32, more: &str| blow(10_103, id).replacen('{', &format!("{{{more},"), 1);
    let charged = r#""Categories":[3027],"CooldownMs":60000,"MaxStacks":2"#;
    let given = format!(r#""StartAbnormalities":[{{"AbnormalityId":{MARK},"DelayMs":0}}]"#);
    let skills = [
        with(
            STRIKE,
            &format!(
                r#"{charged},{given},"IsConnect":true,
                   "Connections":[{{"SkillId":{AGAIN},"RequiredAbnormality":{MARK}}}]"#
            ),
        ),
        with(AGAIN, &format!("{charged},{given}")),
    ];
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(2, &[STRIKE]),
        (
            "abnormalities.json",
            format!(r#"[{{"Id":{MARK},"DurationMs":60000,"IsBuff":true}}]"#),
        ),
    ];
    let (_temp, mut client, _, server) = before_a_target(2, &files).await;
    for played in [STRIKE, AGAIN] {
        assert_eq!(ask(&mut client, STRIKE).await, Some(played));
        client.receive_next::<S_ACTION_END>().await;
    }
    assert_eq!(ask(&mut client, STRIKE).await, None);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn overpower_ends_with_the_strike_it_strengthens() {
    const POWER: u32 = 300_301;
    let strong = blow(10_103, 10_100).replacen('{', r#"{"Categories":[555],"#, 1);
    let files = [
        (
            "player_skills.json",
            format!("[{strong},{}]", blow(10_103, 20_100)),
        ),
        learned(2, &[10_100, 20_100]),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{POWER},"DurationMs":60000,"IsBuff":true,"BySkillCategory":[555],
                     "SkillEffects":[{{"Type":162,"Method":3,"Value":2.0}}]}}]"#
            ),
        ),
    ];
    let (_temp, mut client, _, server) = before_a_target(2, &files).await;
    let plain = cast(&mut client, 10_100, 0).await.hits[0].1;
    client
        .send(C_CHAT {
            Channel: 0,
            Message: format!("/@abnormality {POWER} 60000"),
        })
        .await;
    // A skill of another category leaves it alone.
    assert!(cast(&mut client, 20_100, 0).await.ended.is_empty());
    let first = cast(&mut client, 10_100, 0).await;
    assert_eq!(first.ended, [POWER]);
    assert!((first.hits[0].1 / plain - 2.0).abs() < 0.05, "{first:?}");
    let second = cast(&mut client, 10_100, 0).await.hits[0].1;
    assert!((second / plain - 1.0).abs() < 0.05, "{second} {plain}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_new_login_clears_no_cooldown_and_ends_no_debt() {
    let (_temp, db, address, server) = world_with_a_target(0, &waltz(), 2).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    client.send(press(OTHER)).await;
    let started = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(started.Milliseconds, 20_000);
    client.receive_next::<S_ACTION_END>().await;
    // It leaves in the middle of a chain, which costs its cooldown.
    assert_eq!(ask(&mut client, BUTTON).await, Some(WALTZ));
    drop(client);

    let mut client = super::companions::relog(&db, address, "first", 1).await;
    let mut shown = std::collections::HashMap::new();
    while shown.len() < 2 {
        let running = client.receive_next::<S_START_COOLTIME_SKILL>().await;
        shown.insert(running.SkillId, running.Milliseconds);
    }
    assert!((1..=3_000).contains(&shown[&action(BUTTON)]), "{shown:?}");
    assert!(
        (10_000..20_000).contains(&shown[&action(OTHER)]),
        "{shown:?}"
    );
    assert_eq!(ask(&mut client, OTHER).await, None);
    tokio::time::sleep(Duration::from_millis(3_000)).await;
    assert_eq!(ask(&mut client, BUTTON).await, Some(WALTZ));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn no_step_follows_itself_but_automatic_fire() {
    // Rhythmic Blows and Burst Fire: the client data names both as their own next skill.
    const FIRST: u32 = 11_200;
    const AGAIN: u32 = 11_201;
    const FIRE: u32 = 50_100;
    const LOOP: u32 = 50_101;
    let follows = |id: u32, more: &str| blow(10_101, id).replacen('{', &format!("{{{more},"), 1);
    let skills = [
        follows(FIRST, &format!(r#""IsConnect":true,"NextSkillId":{AGAIN}"#)),
        follows(AGAIN, &format!(r#""NextSkillId":{AGAIN}"#)),
        follows(FIRE, &format!(r#""ShotLeavesMs":0,"NextSkillId":{LOOP}"#)),
        follows(LOOP, &format!(r#""ShotLeavesMs":0,"NextSkillId":{LOOP}"#)),
    ];
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(0, &[FIRST, FIRE]),
    ];
    let (_temp, mut client, _, server) = before_a_target(0, &files).await;
    for (skill, played) in [
        (FIRST, true),
        (AGAIN, true),
        (AGAIN, false),
        (FIRE, true),
        (LOOP, true),
        (LOOP, true),
    ] {
        assert_eq!(ask(&mut client, skill).await, played.then_some(skill));
        if played {
            client.receive_next::<S_ACTION_END>().await;
        }
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn the_client_hears_of_every_cooldown_that_starts() {
    let files: Vec<_> = waltz()
        .into_iter()
        .map(|(name, text)| {
            let early = format!(r#""AbnormalityId":{READY},"DelayMs":0"#);
            (name, text.replace(&early, &early.replace(":0", ":100")))
        })
        .collect();
    let (_temp, mut client, _, server) = before_a_target(0, &files).await;
    // The next press comes with the cut, before the server has looked at the chain.
    assert_eq!(ask(&mut client, BUTTON).await, Some(WALTZ));
    let cancel = C_CANCEL_SKILL {
        SkillId: action(WALTZ),
        Type: 1,
    };
    client.send(cancel).await;
    client.send(press(BUTTON)).await;
    let (mut told, mut refused) = (0, false);
    while !refused || told == 0 {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_START_COOLTIME_SKILL => told += 1,
            opcode::S_CANNOT_START_SKILL => refused = true,
            _ => {}
        }
    }
    tokio::time::sleep(Duration::from_millis(3100)).await;

    // A journey in the middle of a chain costs its cooldown as well.
    assert_eq!(ask(&mut client, BUTTON).await, Some(WALTZ));
    client
        .send(C_CHAT {
            Channel: 0,
            Message: "/@teleport 5 16260 1253 -4410".into(),
        })
        .await;
    let started = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(
        (started.SkillId, started.Milliseconds),
        (action(BUTTON), 3000)
    );
    drop(client);
    server.await.unwrap();
}
