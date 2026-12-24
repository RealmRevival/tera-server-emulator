// SPDX-License-Identifier: AGPL-3.0-only
//! What the buffs of the tanks and of the great skills do.

use super::*;

const WARRIOR: i32 = 0;
/// A wolf of level 1 stands this far ahead.
const AHEAD: f32 = 150.0;
const BUFF: u32 = 10_100;
const JAB: u32 = 10_200;

fn start(skill: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: action(skill),
        X: 16_260.0,
        Y: 1_253.0,
        Z: -4_410.0,
        ..Default::default()
    }
}

/// Alice before a wolf that bites every other second for about `damage`. `BUFF` gives her
/// abnormality `buff`, and `JAB` strikes 200 units around her.
async fn before_a_wolf(sql: &str, damage: i32, buff: u32, abnormalities: &str) -> World {
    Setup::new()
        .sql(sql)
        .file(
            "gameplay.json",
            format!(
                r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":501}},"Name":"Wolf","Level":1,
                    "MaxHp":5000000,"Behavior":{{"Aggressive":true,"AggroRadius":300.0,
                    "AttackRange":250.0,"AttackDamage":{damage},"AttackCooldownMs":2000}},
                    "Spawns":[{{"ZoneId":5,"X":{},"Y":1253.0,"Z":-4410.0}}]}}]}}"#,
                16_260.0 + AHEAD
            ),
        )
        .file(
            "npc_skills.json",
            r#"[{"HuntingZoneId":9,"TemplateId":501,"Skills":[{"SkillId":1106,"DurationMs":800,
                 "AttackRange":250.0,"Impacts":[{"DelayMs":400,"Areas":[{"Radius":250.0}]}]}]}]"#,
        )
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10101,"SkillId":{BUFF},"StageDurationsMs":[100],
                     "IsNonDamaging":true,
                     "SelfAbnormalities":[{{"DelayMs":0,"AbnormalityId":{buff}}}]}},
                    {{"TemplateId":10101,"SkillId":{JAB},"StageDurationsMs":[100],"TotalAtk":1.0,
                     "Impacts":[{{"DelayMs":0,"Power":1.0,"TargetingId":-1,
                       "Areas":[{{"Radius":120.0,"Atk":1.0}}]}}]}}]"#
            ),
        )
        .file("abnormalities.json", abnormalities)
        .file(
            "class_skills.json",
            format!(
                r#"{{"{WARRIOR}":[{{"SkillId":1,"RequiredLevel":1,"Race":-1,"Gender":-1,
                     "IsActive":false,"AutoLearn":true}}]}}"#
            ),
        )
        .file(
            "passivities.json",
            r#"[{"Id":90001,"Type":242,"Method":0,"Value":10151090.0,"Condition":0,
                 "MobSize":"Monster"}]"#,
        )
        .host(1)
        .await
}

/// Her HP after each change.
fn hp(frames: &[Vec<u8>]) -> Vec<i64> {
    let changes = all::<S_CREATURE_CHANGE_HP>(frames).into_iter();
    let own = changes.filter(|change| change.Target == player_game_id(1));
    own.map(|change| change.CurHp).collect()
}

fn ended(frames: &[Vec<u8>], id: u32) -> bool {
    let ends = all::<S_ABNORMALITY_END>(frames);
    ends.iter()
        .any(|end| end.Target == player_game_id(1) && end.Id == id)
}

#[tokio::test]
async fn a_great_shield_takes_the_blow_that_breaks_it_as_a_whole() {
    let shield = r#"[{"Id":201807,"DurationMs":60000,"IsBuff":true,
        "TooltipValues":[{"EffectType":337,"Value":45.0}]}]"#;
    let world = before_a_wolf(
        "UPDATE characters SET hp=1000 WHERE id=1",
        30,
        201_807,
        shield,
    )
    .await;
    let mut alice = world.alice().await;
    alice.send(start(BUFF)).await;
    let mut seen = Vec::new();
    while !ended(&seen, 201_807) {
        seen.extend(frames_within(&mut alice, Duration::from_millis(500)).await);
    }
    // Two bites were needed, and neither has hurt her.
    let absorbed = all::<S_ABNORMALITY_DAMAGE_ABSORB>(&seen);
    assert!(absorbed.len() >= 2, "{absorbed:?}");
    assert!(
        hp(&seen).iter().all(|&left| left >= 1000),
        "{:?}",
        hp(&seen)
    );
    let after = frames_within(&mut alice, Duration::from_secs(5)).await;
    assert!(hp(&after).iter().any(|&left| left < 1000));
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_postponed_death_comes_when_the_buff_is_over() {
    let unleashed = r#"[{"Id":401705,"DurationMs":9000,"IsBuff":true,
        "TooltipValues":[{"EffectType":328,"Value":0.0}]}]"#;
    let world = before_a_wolf(
        "UPDATE characters SET hp=20 WHERE id=1",
        30,
        401_705,
        unleashed,
    )
    .await;
    let mut alice = world.alice().await;
    alice.send(start(BUFF)).await;
    let during = hp(&frames_within(&mut alice, Duration::from_millis(8_500)).await);
    assert!(during.contains(&1) && !during.contains(&0), "{during:?}");
    let after = hp(&frames_within(&mut alice, Duration::from_millis(1_000)).await);
    assert!(after.contains(&0), "{after:?}");
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_passivity_saves_from_one_fatal_bite_an_hour() {
    let veil = r#"[{"Id":10151090,"DurationMs":1000,"IsBuff":true},
        {"Id":7,"DurationMs":1000,"IsBuff":true}]"#;
    let world = before_a_wolf("UPDATE characters SET hp=20 WHERE id=1", 30, 7, veil).await;
    let mut alice = world.alice().await;
    console(&mut alice, "/@passive_on 90001").await;
    let mut seen = Vec::new();
    while !hp(&seen).contains(&0) {
        seen.extend(frames_within(&mut alice, Duration::from_millis(500)).await);
    }
    // The first bite leaves one HP and brings the veil; the next one kills.
    assert_eq!(hp(&seen).iter().filter(|&&left| left == 1).count(), 1);
    let begun = all::<S_ABNORMALITY_BEGIN>(&seen);
    assert_eq!(begun.iter().filter(|it| it.Id == 10_151_090).count(), 1);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn whoever_grows_reaches_farther() {
    // The wolf stands 150 units away, and 120 reach 180 with half as much again.
    let grown = r#"[{"Id":10155130,"DurationMs":3000,"IsBuff":true,
        "TooltipValues":[{"EffectType":259,"Value":0.5}]}]"#;
    let world = before_a_wolf(
        "UPDATE characters SET hp=100000 WHERE id=1",
        1,
        10_155_130,
        grown,
    )
    .await;
    let mut alice = world.alice().await;
    let hits = |frames: &[Vec<u8>]| {
        let hits = all::<S_EACH_SKILL_RESULT>(frames).into_iter();
        hits.filter(|hit| hit.Source == player_game_id(1)).count()
    };
    let jab = async |alice: &mut TestClient| {
        alice.send(start(JAB)).await;
        frames_within(alice, Duration::from_millis(400)).await
    };
    assert_eq!(hits(&jab(&mut alice).await), 0);
    alice.send(start(BUFF)).await;
    let grows = frames_within(&mut alice, Duration::from_millis(400)).await;
    assert_eq!(all::<S_ABNORMALITY_SCALE_UP>(&grows)[0].Scale, 1.5);
    assert_eq!(hits(&jab(&mut alice).await), 1);
    let shrinks = frames_within(&mut alice, Duration::from_secs(3)).await;
    assert_eq!(all::<S_ABNORMALITY_SCALE_UP>(&shrinks)[0].Scale, 1.0);
    assert_eq!(hits(&jab(&mut alice).await), 0);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn intimidation_trebles_the_hatred_of_a_strike() {
    const HATED: u32 = 401_422;
    let world = Setup::new()
        .level(60)
        .file(
            "gameplay.json",
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":501},"Name":"Wolf","Level":60,
                "MaxHp":5000000,"Behavior":{"Aggressive":false,"AttackRange":250.0,"AttackDamage":1,
                "AttackCooldownMs":60000},"Spawns":[{"ZoneId":5,"X":16340.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
        )
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10101,"SkillId":{BUFF},"StageDurationsMs":[100],
                     "IsNonDamaging":true,
                     "SelfAbnormalities":[{{"DelayMs":0,"AbnormalityId":{HATED}}}]}},
                    {{"TemplateId":10101,"SkillId":{JAB},"StageDurationsMs":[100],
                     "DamageMultiplier":100.0,"AttackRange":300.0,"AttackAngle":360.0}}]"#
            ),
        )
        .file(
            "abnormalities.json",
            format!(
                r#"[{{"Id":{HATED},"DurationMs":60000,"IsBuff":true,
                     "TooltipValues":[{{"EffectType":171,"Value":3.0}}]}}]"#
            ),
        )
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let hunted = |frames: &[Vec<u8>]| {
        let notices = all::<S_NPC_TARGET_USER>(frames);
        notices.iter().any(|notice| notice.Status == 1)
    };
    let mut strikes = Vec::new();
    for _ in 0..2 {
        boris.send(start(JAB)).await;
        strikes.extend(frames_within(&mut boris, Duration::from_millis(400)).await);
    }
    assert!(hunted(&strikes));
    // One strike against two is not enough by itself.
    alice.send(start(BUFF)).await;
    frames_within(&mut alice, Duration::from_millis(400)).await;
    alice.send(start(JAB)).await;
    assert!(hunted(
        &frames_within(&mut alice, Duration::from_secs(1)).await
    ));
    drop((alice, boris));
    world.end().await;
}
