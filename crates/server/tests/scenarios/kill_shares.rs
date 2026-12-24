// SPDX-License-Identifier: AGPL-3.0-only
//! What the kill of a monster gives, by the levels and places of those who share it.
use super::*;

/// A monster of level 20 with 1,000 experience, which any blow kills.
fn hunt() -> Setup {
    Setup::new()
        .file(
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
                 "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
        )
        .file(
            "gameplay.json",
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Prey","Level":20,
                "MaxHp":1,"Exp":1000,
                "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
        )
}

/// Kills the monster and returns all that came of it.
async fn kill(client: &mut TestClient) -> Vec<Vec<u8>> {
    let mut frames = client.frames_so_far().await;
    let blow = C_START_SKILL {
        SkillId: action(10100),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    client.send(blow).await;
    while !all::<S_DESPAWN_NPC>(&frames)
        .iter()
        .any(|gone| gone.Type == 5)
    {
        frames.push(client.read().await);
    }
    frames.extend(client.frames_so_far().await);
    frames
}

/// The experience in `frames`, if any came.
fn gained(frames: &[Vec<u8>]) -> Option<i64> {
    let news: Vec<S_PLAYER_CHANGE_EXP> = all(frames);
    news.last().map(|news| news.GainedTotalExp)
}

#[tokio::test]
async fn monsters_far_below_give_no_experience() {
    for (level, wanted) in [
        (19, Some(1000)),
        (23, Some(1000)),
        (24, Some(900)),
        (26, Some(700)),
        (27, None),
        (70, None),
    ] {
        let world = hunt().level(level).host(1).await;
        let mut alice = world.alice().await;
        assert_eq!(gained(&kill(&mut alice).await), wanted, "level {level}");
        drop(alice);
        world.end().await;
    }
}

/// Alice kills the monster beside Boris, both at the given level and Boris so far away. Returns
/// what each of them gains.
async fn together(alice: i32, boris: i32, away: f32) -> [Option<i64>; 2] {
    let place = format!(
        "UPDATE characters SET level={alice} WHERE id=1;
         UPDATE characters SET level={boris}, x=x+{away} WHERE id=2;"
    );
    let world = hunt().sql(&place).host(2).await;
    let (mut first, mut second) = (world.alice().await, world.boris().await);
    form_party(&mut first, &mut second, "Boris").await;
    let own = gained(&kill(&mut first).await);
    let other = gained(&second.frames_so_far().await);
    drop((first, second));
    world.end().await;
    [own, other]
}

#[tokio::test]
async fn a_party_shares_by_level_and_place() {
    // Half of it each and a fifth on top.
    assert_eq!(together(20, 20, 0.0).await, [Some(600), Some(600)]);
    // Eight levels below the highest keep two fifths of their part. The highest is two above the
    // monster, which costs nobody anything.
    assert_eq!(together(22, 14, 0.0).await, [Some(600), Some(240)]);
    // The highest level decides for all, whoever strikes.
    assert_eq!(together(20, 60, 0.0).await, [None, None]);
    // Who is too far away has no part in it and spoils nothing.
    assert_eq!(together(20, 60, 3_100.0).await, [Some(1000), None]);
}
