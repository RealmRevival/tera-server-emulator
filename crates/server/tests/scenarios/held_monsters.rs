// SPDX-License-Identifier: AGPL-3.0-only
//! Monsters that are stunned, petrified or frightened while they attack.
use super::*;

const DEBUFF: u32 = 900;

/// A Warrior and a wolf 100 units away that bites 2,000 ms after it began. The Combo Attack puts a
/// debuff with `effect` and `value` on it for `lasts` ms.
async fn before_a_wolf(
    effect: u32,
    value: f32,
    lasts: u32,
) -> (kit::World, TestClient, S_SPAWN_NPC) {
    let world = kit::Setup::new()
        .file(
            "gameplay.json",
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":1,
                "MaxHp":100000000,"RunSpeed":150,
                "Behavior":{"Aggressive":true,"AggroRadius":2000.0,"AttackRange":250.0,
                    "LeashRange":5000.0,"AttackDamage":10,"AttackCooldownMs":100},
                "Spawns":[{"ZoneId":5,"X":16360.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
        )
        .file(
            "npc_skills.json",
            r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[{"SkillId":1106,"DurationMs":2500,
                "AttackRange":250.0,"Impacts":[{"DelayMs":2000,"Areas":[{"Radius":250.0}]}]}]}]"#,
        )
        .file(
            "abnormalities.json",
            format!(
                r#"[{{"Id":{DEBUFF},"DurationMs":{lasts},
                    "TooltipValues":[{{"EffectType":{effect},"Value":{value:?}}}]}}]"#
            ),
        )
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
                    "DamageMultiplier":1.0,"StageDurationsMs":[100],"CooldownMs":60000,
                    "TargetAbnormalities":[{{"DelayMs":0,"AbnormalityId":{DEBUFF},
                        "Landing":{{"Rate":1000.0}}}}]}}]"#
            ),
        )
        .host(1)
        .await;
    let mut alice = world.alice().await;
    let wolf = alice.receive_next::<S_SPAWN_NPC>().await;
    (world, alice, wolf)
}

/// Waits until the wolf attacks, strikes it in the middle, and returns all of the next `ms`.
async fn struck_while_it_attacks(
    alice: &mut TestClient,
    wolf: &S_SPAWN_NPC,
    ms: u64,
) -> Vec<Vec<u8>> {
    while alice.receive_next::<S_ACTION_STAGE>().await.GameId != wolf.GameId {}
    let strike = C_START_SKILL {
        SkillId: kit::action(10_100),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16360.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    alice.send(strike).await;
    let frames = kit::frames_within(alice, Duration::from_millis(ms)).await;
    let begun = kit::all::<S_ABNORMALITY_BEGIN>(&frames);
    assert!(
        begun
            .iter()
            .any(|it| (it.Target, it.Id) == (wolf.GameId, DEBUFF))
    );
    frames
}

fn bites(frames: &[Vec<u8>]) -> usize {
    let hits = kit::all::<S_EACH_SKILL_RESULT>(frames);
    let me = player_game_id(1);
    hits.iter().filter(|hit| hit.Target == me).count()
}

fn broken_off(frames: &[Vec<u8>], wolf: &S_SPAWN_NPC) -> bool {
    let ends = kit::all::<S_ACTION_END>(frames);
    ends.iter().any(|end| end.GameId == wolf.GameId)
}

#[tokio::test]
async fn whoever_loses_control_does_not_finish_the_bite() {
    // A stun, a petrification and a heavy stun.
    for effect in [211, 212, 340] {
        let (world, mut alice, wolf) = before_a_wolf(effect, 5.0, 4_000).await;
        let frames = struck_while_it_attacks(&mut alice, &wolf, 3_500).await;
        assert!(broken_off(&frames, &wolf), "effect {effect}");
        assert_eq!(bites(&frames), 0, "effect {effect}");
        // Afterwards it goes on.
        let later = kit::frames_within(&mut alice, Duration::from_secs(4)).await;
        assert!(bites(&later) > 0, "effect {effect}");
        drop(alice);
        world.end().await;
    }
}

#[tokio::test]
async fn other_debuffs_do_not_break_off_a_bite() {
    let (world, mut alice, wolf) = before_a_wolf(241, 0.0, 4_000).await;
    let frames = struck_while_it_attacks(&mut alice, &wolf, 2_400).await;
    assert_eq!(bites(&frames), 1);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_frightened_monster_runs_this_way_and_that_until_the_fear_is_over() {
    let (world, mut alice, wolf) = before_a_wolf(232, 150.0, 5_000).await;
    let frames = struck_while_it_attacks(&mut alice, &wolf, 5_600).await;
    assert!(broken_off(&frames, &wolf));
    let legs = kit::all::<S_FEARMOVE_STAGE>(&frames);
    assert!(legs.len() >= 3, "{} legs", legs.len());
    assert!(legs.iter().all(|leg| leg.GameId == wolf.GameId));
    // Away from the Warrior at first.
    let first = &legs[0];
    assert!((first.DestX - first.X - 150.0).abs() < 1.0, "{first:?}");
    assert!((first.DestY - first.Y).abs() < 1.0, "{first:?}");
    // Then each run begins where the last one ended, in the same flight.
    for pair in legs.windows(2) {
        assert_eq!(pair[0].MoveId, pair[1].MoveId);
        assert_eq!(
            (pair[0].DestX, pair[0].DestY),
            (pair[1].X, pair[1].Y),
            "{pair:?}"
        );
    }
    let ends = kit::all::<S_FEARMOVE_END>(&frames);
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].MoveId, first.MoveId);
    assert_eq!(bites(&frames), 0);
    let later = kit::frames_within(&mut alice, Duration::from_secs(20)).await;
    assert!(kit::all::<S_FEARMOVE_STAGE>(&later).is_empty());
    assert!(bites(&later) > 0);
    drop(alice);
    world.end().await;
}
