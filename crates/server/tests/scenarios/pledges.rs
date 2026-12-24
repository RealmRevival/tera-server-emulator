// SPDX-License-Identifier: AGPL-3.0-only
//! Pledge of Protection of the Lancer: it takes a part of the damage of the party around it.
use super::*;
use kit::{all, console, frames_within};

const PLEDGE: u32 = 200_900;
const PROTECTED: u32 = 200_930;

/// Alice protects Boris, who stands `apart` units away beside a wolf that bites every second. The
/// aura reaches 750 units, the protection 500.
async fn protected(apart: f32) -> (kit::World, TestClient, TestClient) {
    let x = 16_260.0 + apart;
    let world = kit::Setup::new()
        .file(
            "gameplay.json",
            format!(
                r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":502}},"Name":"Wolf","Level":1,
                "MaxHp":5000,"Behavior":{{"Aggressive":true,"AggroRadius":90.0,"AttackRange":150.0,
                "AttackDamage":20,"AttackCooldownMs":1000}},
                "Spawns":[{{"ZoneId":5,"X":{},"Y":1253.0,"Z":-4410.0}}]}}]}}"#,
                x + 60.0
            ),
        )
        .file(
            "npc_skills.json",
            r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[{"SkillId":1106,"DurationMs":600,
                "AttackRange":150.0,"Impacts":[{"DelayMs":300,"Areas":[{"Radius":150.0}]}]}]}]"#,
        )
        .file(
            "abnormalities.json",
            r#"[{"Id":200900,"Kind":1,"DurationMs":3600000,"IsBuff":true,
                    "Auras":[{"AbnormalityId":200930,"Radius":750.0,"Interval":1,"Own":false}]},
                {"Id":200930,"Kind":2,"DurationMs":3600000,"IsBuff":true,
                    "TooltipValues":[{"EffectType":233,"Value":0.2}]}]"#,
        )
        .sql(&format!(
            "UPDATE characters SET zone_id=5,x=16260,y=1253,z=-4410 WHERE id=1;
             UPDATE characters SET zone_id=5,x={x},y=1253,z=-4410 WHERE id=2;"
        ))
        .host(2)
        .await;
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    console(&mut alice, &format!("/@abnormality {PLEDGE} 3600000")).await;
    while boris.receive_next::<S_ABNORMALITY_BEGIN>().await.Id != PROTECTED {}
    // What was bitten before does not count.
    boris.frames_so_far().await;
    alice.frames_so_far().await;
    (world, alice, boris)
}

/// HP that the player `id` lost, one entry for each loss it was told of.
fn losses(frames: &[Vec<u8>], id: i32) -> Vec<i64> {
    let changes = all::<S_CREATURE_CHANGE_HP>(frames);
    let own = changes
        .iter()
        .filter(|it| it.Target == player_game_id(id) && it.Diff < 0);
    own.map(|it| -it.Diff).collect()
}

/// The losses of Alice and Boris in the next seconds.
async fn bites(alice: &mut TestClient, boris: &mut TestClient) -> (Vec<i64>, Vec<i64>) {
    let of_boris = losses(&frames_within(boris, Duration::from_millis(3_500)).await, 2);
    let of_alice = losses(&alice.frames_so_far().await, 1);
    (of_alice, of_boris)
}

#[tokio::test]
async fn a_lancer_takes_a_fifth_of_the_damage_of_whom_it_protects() {
    let (world, mut alice, mut boris) = protected(300.0).await;
    let (of_alice, of_boris) = bites(&mut alice, &mut boris).await;
    assert!(!of_boris.is_empty(), "no bite, Alice lost {of_alice:?}");
    assert_eq!(of_alice.len(), of_boris.len(), "{of_alice:?} {of_boris:?}");
    for (own, others) in of_alice.iter().zip(&of_boris) {
        let whole = own + others;
        assert_eq!(*own, whole / 5, "of {whole}");
        assert!(*own > 0);
    }
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn nobody_takes_damage_for_somebody_too_far_away() {
    let (world, mut alice, mut boris) = protected(600.0).await;
    let (of_alice, of_boris) = bites(&mut alice, &mut boris).await;
    assert!(!of_boris.is_empty(), "no bite, Alice lost {of_alice:?}");
    assert!(of_alice.is_empty(), "{of_alice:?}");
    drop((alice, boris));
    world.end().await;
}
