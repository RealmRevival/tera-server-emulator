// SPDX-License-Identifier: AGPL-3.0-only
//! Skills that save their caster, or bring its party.

use super::*;

const FOREVER: Duration = Duration::from_secs(20);

fn start(skill: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: action(skill),
        X: 16_260.0,
        Y: 1_253.0,
        Z: -4_410.0,
        ..Default::default()
    }
}

/// Aggressive wolves, each with its level and how far ahead of Alice it stands. They bite once
/// in a second for `damage`.
fn wolves(wolves: &[(i32, f32)], damage: i32) -> String {
    let wolf = |(id, (level, ahead)): (usize, &(i32, f32))| {
        format!(
            r#"{{"Npc":{{"HuntingZoneId":9,"TemplateId":{id}}},"Name":"Wolf","Level":{level},
                "MaxHp":5000,"Behavior":{{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
                "AttackDamage":{damage},"AttackCooldownMs":1000}},
                "Spawns":[{{"ZoneId":5,"X":{},"Y":1253.0,"Z":-4410.0}}]}}"#,
            16_260.0 + ahead
        )
    };
    let wolves: Vec<_> = (501..).zip(wolves).map(wolf).collect();
    format!(r#"{{"Npcs":[{}]}}"#, wolves.join(","))
}

/// The bite of both wolves.
const BITES: &str = r#"[
    {"HuntingZoneId":9,"TemplateId":501,"Skills":[{"SkillId":1106,"DurationMs":800,
     "AttackRange":250.0,"Impacts":[{"DelayMs":400,"Areas":[{"Radius":250.0}]}]}]},
    {"HuntingZoneId":9,"TemplateId":502,"Skills":[{"SkillId":1106,"DurationMs":800,
     "AttackRange":250.0,"Impacts":[{"DelayMs":400,"Areas":[{"Radius":250.0}]}]}]}]"#;

#[tokio::test]
async fn whoever_feigns_death_is_forgotten_and_not_noticed() {
    const FEIGN: u32 = 70_100;
    // Not the one of the skill, which the bites of the other wolf would end.
    const DEAD: u32 = 99;
    let world = Setup::new()
        .sql("UPDATE characters SET class=5, hp=100000 WHERE id=1")
        // The first rank works on monsters up to level 50.
        .file("gameplay.json", wolves(&[(1, 150.0), (60, -150.0)], 1))
        .file("npc_skills.json", BITES)
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10106,"SkillId":{FEIGN},"StageDurationsMs":[6000],
                     "IsNonDamaging":true,
                     "SelfAbnormalities":[{{"DelayMs":0,"AbnormalityId":{DEAD}}}]}}]"#
            ),
        )
        .file(
            "abnormalities.json",
            format!(
                r#"[{{"Id":{DEAD},"DurationMs":6000,"IsBuff":true,
                     "TooltipValues":[{{"EffectType":216,"Value":0.0}}]}}]"#
            ),
        )
        .host(1)
        .await;
    let mut alice = world.alice().await;
    let mut hunting = std::collections::HashSet::new();
    let mut weak = 0;
    while hunting.len() < 2 || weak == 0 {
        let frames = frames_within(&mut alice, Duration::from_millis(500)).await;
        for npc in all::<S_SPAWN_NPC>(&frames) {
            if npc.X > 16_260.0 {
                weak = npc.GameId;
            }
        }
        for notice in all::<S_NPC_TARGET_USER>(&frames) {
            hunting.extend((notice.Status == 1).then_some(notice.Target));
        }
        if weak == 0 && !hunting.is_empty() {
            // It was there before the world was entered.
            weak = *hunting.iter().min().unwrap();
        }
    }
    let of = |frames: &[Vec<u8>], status| -> Vec<u64> {
        let notices = all::<S_NPC_TARGET_USER>(frames).into_iter();
        let notices = notices.filter(|notice| notice.Status == status);
        notices.map(|notice| notice.Target).collect()
    };
    alice.send(start(FEIGN)).await;
    let feigned = frames_within(&mut alice, Duration::from_millis(5_500)).await;
    let let_go = of(&feigned, 0);
    assert_eq!(let_go.len(), 1, "{let_go:?}");
    assert_eq!(
        of(&feigned, 1),
        [0u64; 0],
        "of {let_go:?}, nobody notices the dead"
    );
    // Once it is over, the wolf sees its prey again.
    let after = frames_within(&mut alice, FOREVER).await;
    assert!(of(&after, 1).contains(&let_go[0]));
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn the_unbreakable_keeps_one_hp_until_it_is_over() {
    const UNBREAKABLE: u32 = 390_100;
    const STANDS: u32 = 401_300;
    let world = Setup::new()
        .sql("UPDATE characters SET class=3, hp=20 WHERE id=1")
        .file("gameplay.json", wolves(&[(1, 150.0)], 30))
        .file("npc_skills.json", BITES)
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10104,"SkillId":{UNBREAKABLE},"StageDurationsMs":[100],
                     "IsNonDamaging":true,
                     "SelfAbnormalities":[{{"DelayMs":0,"AbnormalityId":{STANDS}}}]}}]"#
            ),
        )
        .file(
            "abnormalities.json",
            format!(
                r#"[{{"Id":{STANDS},"DurationMs":12000,"IsBuff":true,
                     "TooltipValues":[{{"EffectType":275,"Value":0.0}}]}}]"#
            ),
        )
        .host(1)
        .await;
    let mut alice = world.alice().await;
    alice.send(start(UNBREAKABLE)).await;
    let hp = |frames: &[Vec<u8>]| -> Vec<i64> {
        let changes = all::<S_CREATURE_CHANGE_HP>(frames).into_iter();
        let own = changes.filter(|change| change.Target == player_game_id(1));
        own.map(|change| change.CurHp).collect()
    };
    let standing = hp(&frames_within(&mut alice, Duration::from_millis(11_000)).await);
    assert!(standing.contains(&1), "{standing:?}");
    assert!(!standing.contains(&0), "{standing:?}");
    let after = hp(&frames_within(&mut alice, FOREVER).await);
    assert!(after.contains(&0), "{after:?}");
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_mystic_calls_the_party_on_its_map() {
    const CALL: u32 = 110_100;
    let world = Setup::new()
        .sql("UPDATE characters SET class=7 WHERE id=1")
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10108,"SkillId":{CALL},"StageDurationsMs":[4545],
                     "IsNonDamaging":true}}]"#
            ),
        )
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(start(CALL)).await;
    let early = frames_within(&mut boris, Duration::from_millis(4_400)).await;
    assert!(all::<S_ASK_TELEPORT>(&early).is_empty());
    let question = boris.receive_next::<S_ASK_TELEPORT>().await;
    assert_eq!((question.Name.as_str(), question.Timeout), ("Alice", 10));
    // Nobody waits longer than the question.
    tokio::time::sleep(Duration::from_millis(10_500)).await;
    let late = ask(&mut boris, C_REPLY_TELEPORT { Accept: 1 }).await;
    assert!(all::<S_LOAD_TOPO>(&late).is_empty());
    alice.send(start(CALL)).await;
    boris.receive_next::<S_ASK_TELEPORT>().await;
    boris.send(C_REPLY_TELEPORT { Accept: 1 }).await;
    boris.receive_next::<S_LOAD_TOPO>().await;
    drop((alice, boris));
    world.end().await;
}
