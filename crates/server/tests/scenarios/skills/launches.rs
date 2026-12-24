// SPDX-License-Identifier: AGPL-3.0-only
//! Projectiles a skill sends out, and skills that strike the target they name.

use super::placed::{cast, decoded, hits_on, until, with_mob};
use super::*;

/// The hits on a mob `distance` units ahead of a level 1 Archer who casts `skill` and stands
/// still until everything has landed.
async fn hits_of(skills: &str, skill: u64, distance: f32, aimed: bool) -> usize {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    with_mob(5, distance, (skills, "[]"), |mut client, mob| async move {
        let target = if aimed { mob } else { 0 };
        client
            .send(C_START_SKILL {
                Target: target,
                ..cast(skill)
            })
            .await;
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        client
            .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
            .await;
        let frames = until::<S_RESPONSE_GAMESTAT_PONG>(&mut client).await;
        sender.send(hits_on(mob, &frames)).unwrap();
    })
    .await;
    receiver.await.unwrap()
}

/// A volley of three: one from each side of the archer, which meet at the crosshair, and one
/// that flies off at a right angle. `share` is the strike of one that meets somebody.
fn volley(share: f32, burst: &str) -> String {
    let launch = |distance: f32, angle: f32, turn: f32| {
        format!(
            r#"{{"SkillId":31140,"DelayMs":100,"Speed":1300.0,"Range":380.0,"Radius":10.0,
                "Distance":{distance},"Angle":{angle},"Height":30.0,"Turn":{turn}}}"#
        )
    };
    format!(
        r#"[{{"TemplateId":10106,"SkillId":31130,"StageDurationsMs":[300],"AttackRange":10.0,
              "Launches":[{},{},{}]}},
            {{"TemplateId":10106,"SkillId":31140,"TotalAtk":10.0,"LifeMs":2000,"Collides":true,
              "Impacts":[{{"DelayMs":0,"TargetingId":-1,"Power":{},
                "Areas":[{{"Radius":0.0,"Angle":0.0,"MaxTargets":1,"Atk":{share}}}]}}{burst}]}}]"#,
        launch(65.0, 110.0, 0.0),
        launch(65.0, -110.0, 0.0),
        launch(0.0, 0.0, 90.0),
        10.0 * share
    )
}

#[tokio::test]
async fn a_skill_sends_out_all_its_projectiles() {
    assert_eq!(hits_of(&volley(1.0, ""), 31_130, 70.0, false).await, 2);
    // Also when it gives its caster a buff and has no power of its own (Remote Trigger).
    let buffs = volley(1.0, "").replacen(
        r#""AttackRange":10.0,"#,
        r#""AttackRange":10.0,"SelfAbnormalities":[{"DelayMs":0,"AbnormalityId":10152331}],"#,
        1,
    );
    assert_eq!(hits_of(&buffs, 31_130, 70.0, false).await, 2);
}

#[tokio::test]
async fn a_shell_bursts_around_whom_it_meets() {
    // The shell itself has no power; its burst has.
    let burst = r#",{"DelayMs":0,"TargetingId":-1,"TargetingIndex":1,"SecondHit":true,"Power":5.0,
        "Areas":[{"Radius":100.0,"MaxTargets":20,"Atk":0.5}]}"#;
    assert_eq!(hits_of(&volley(0.0, burst), 31_130, 70.0, false).await, 2);
    assert_eq!(hits_of(&volley(0.0, ""), 31_130, 70.0, false).await, 0);
}

#[tokio::test]
async fn a_shell_high_above_leaves_its_blast_at_whom_it_meets() {
    // The blast reaches 70 units down, the monster is not that tall.
    let shell = r#"[
        {"TemplateId":10106,"SkillId":31130,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":31140,"DelayMs":0,"Speed":600.0,"Range":300.0,"Radius":60.0,
                      "Height":197.0,"Forward":true}]},
        {"TemplateId":10106,"SkillId":31140,"LifeMs":2000,"Collides":true,
         "Placements":[{"SkillId":31170,"AtEnd":true}],
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":0.0,
                     "Areas":[{"Radius":0.0,"Angle":0.0,"MaxTargets":1}]}]},
        {"TemplateId":10106,"SkillId":31170,"TotalAtk":10.0,"LifeMs":500,
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":10.0,
                     "Areas":[{"Radius":125.0,"MaxTargets":20,"Atk":1.0,"Height":[-70.0,100.0]}]}]}]"#;
    assert_eq!(hits_of(shell, 31_130, 150.0, false).await, 1);
}

#[tokio::test]
async fn a_bomb_that_could_bounce_on_explodes_once() {
    let bomb = r#"[
        {"TemplateId":10106,"SkillId":31130,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":31140,"DelayMs":0,"Speed":700.0,"Range":350.0,"Radius":60.0,
                      "Forward":true}]},
        {"TemplateId":10106,"SkillId":31140,"LifeMs":300,"Collides":true,
         "Placements":[{"SkillId":31150,"AtEnd":true},{"SkillId":31170,"AtEnd":true}],
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":0.0,
                     "Areas":[{"Radius":0.0,"Angle":0.0,"MaxTargets":1}]}]},
        {"TemplateId":10106,"SkillId":31150,"LifeMs":300,"Collides":true,
         "Placements":[{"SkillId":31170,"AtEnd":true}],
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":0.0,
                     "Areas":[{"Radius":0.0,"Angle":0.0,"MaxTargets":1}]}]},
        {"TemplateId":10106,"SkillId":31170,"TotalAtk":10.0,"LifeMs":100,
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":10.0,
                     "Areas":[{"Radius":60.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    assert_eq!(hits_of(bomb, 31_130, 150.0, false).await, 1);
}

#[tokio::test]
async fn a_whirling_blade_strikes_at_its_own_times_on_its_way() {
    // It passes over the monster 300 units ahead from 400 to 800 ms on. The first targeting ends
    // before, the second strikes it once although it repeats, the third comes too late.
    let blade = r#"[
        {"TemplateId":10106,"SkillId":210100,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":210120,"DelayMs":0,"Speed":500.0,"Range":600.0,"Radius":100.0,
         "Height":30.0,"Forward":true}]},
        {"TemplateId":10106,"SkillId":210120,"TotalAtk":10.0,"LifeMs":1300,"Impacts":[
            {"DelayMs":0,"TargetingId":1,"Power":1.0,
             "Areas":[{"Radius":40.0,"MaxTargets":20,"Atk":0.1}]},
            {"DelayMs":100,"IntervalMs":100,"UntilMs":1000,"TargetingId":2,"TargetingIndex":1,
             "Power":1.0,"Areas":[{"Radius":40.0,"MaxTargets":20,"Atk":0.1}]},
            {"DelayMs":1200,"TargetingId":3,"TargetingIndex":2,"Power":1.0,
             "Areas":[{"Radius":40.0,"MaxTargets":20,"Atk":0.1}]}]}]"#;
    assert_eq!(hits_of(blade, 210_100, 300.0, false).await, 1);
    with_mob(5, 300.0, (blade, "[]"), |mut client, _| async move {
        client.send(cast(210_100)).await;
        let frames = until::<S_DESPAWN_PROJECTILE>(&mut client).await;
        let [spawned] = &decoded::<S_SPAWN_PROJECTILE>(&frames)[..] else {
            panic!("one blade flies");
        };
        assert!(spawned.Moving);
        assert_eq!((spawned.Speed, spawned.FlyingDistance), (500.0, 600.0));
        assert!((spawned.DestX - spawned.X - 600.0).abs() < 1.0);
    })
    .await;
}

#[tokio::test]
async fn a_blade_hands_over_to_one_that_flies_on() {
    let blades = r#"[
        {"TemplateId":10106,"SkillId":210112,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":210122,"Speed":1000.0,"Range":100.0,"Radius":100.0,"Forward":true}]},
        {"TemplateId":10106,"SkillId":210122,"LifeMs":200,
         "Launches":[{"SkillId":210132,"Speed":500.0,"Range":2000.0,"Radius":175.0,"AtEnd":true}]},
        {"TemplateId":10106,"SkillId":210132,"TotalAtk":10.0,"LifeMs":600,"Impacts":[
            {"DelayMs":400,"TargetingId":-1,"Power":10.0,
             "Areas":[{"Radius":30.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    // 100 units with the first, 200 with the second.
    assert_eq!(hits_of(blades, 210_112, 300.0, false).await, 1);
}

#[tokio::test]
async fn a_held_guard_strikes_while_it_is_held() {
    let guard = r#"[{"TemplateId":10106,"SkillId":20110,"StageDurationsMs":[300,1000],"IsHeld":true,
        "AttackRange":90.0,"TotalAtk":10.0,"Impacts":[{"DelayMs":100,"TargetingId":-1,"Power":10.0,
        "Areas":[{"Radius":90.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    with_mob(5, 70.0, (guard, "[]"), |mut client, mob| async move {
        client
            .send(C_PRESS_SKILL {
                SkillId: (1 << 28) | 20_110,
                Press: true,
                X: 16_260.0,
                Y: 1_253.0,
                Z: -4_410.0,
                ..Default::default()
            })
            .await;
        let frames = until::<S_EACH_SKILL_RESULT>(&mut client).await;
        assert_eq!(hits_on(mob, &frames), 1);
        assert!(decoded::<S_ACTION_END>(&frames).is_empty());
    })
    .await;
}

#[tokio::test]
async fn a_charge_held_to_its_end_goes_off_by_itself() {
    let charge = r#"[
        {"TemplateId":10106,"SkillId":90100,"StageDurationsMs":[300],"IsHeld":true,
         "HitOnRelease":true,"MaxChargeMs":700},
        {"TemplateId":10106,"SkillId":90110,"StageDurationsMs":[300],"TotalAtk":10.0,
         "AttackRange":90.0,"Impacts":[{"DelayMs":100,"TargetingId":-1,"Power":10.0,
         "Areas":[{"Radius":90.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    with_mob(5, 70.0, (charge, "[]"), |mut client, mob| async move {
        let started = tokio::time::Instant::now();
        client
            .send(C_PRESS_SKILL {
                SkillId: (1 << 28) | 90_100,
                Press: true,
                X: 16_260.0,
                Y: 1_253.0,
                Z: -4_410.0,
                ..Default::default()
            })
            .await;
        let frames = until::<S_EACH_SKILL_RESULT>(&mut client).await;
        assert_eq!(hits_on(mob, &frames), 1);
        assert!(started.elapsed() >= Duration::from_millis(700));
    })
    .await;
}

#[tokio::test]
async fn only_a_delayed_shot_leaves_after_its_action() {
    let late = |more: &str| {
        format!(
            r#"[{{"TemplateId":10106,"SkillId":31130,"StageDurationsMs":[300],"AttackRange":10.0,
                  "Launches":[{{"SkillId":31140,"DelayMs":600,"Speed":1300.0,"Range":380.0,
                    "Radius":10.0{more}}}]}},
                {{"TemplateId":10106,"SkillId":31140,"TotalAtk":10.0,"LifeMs":2000,"Collides":true,
                  "Impacts":[{{"DelayMs":0,"TargetingId":-1,"Power":10.0,
                    "Areas":[{{"Radius":0.0,"Angle":0.0,"MaxTargets":1,"Atk":1.0}}]}}]}}]"#
        )
    };
    assert_eq!(
        hits_of(&late(r#","OnItsOwn":true"#), 31_130, 70.0, false).await,
        1
    );
    assert_eq!(hits_of(&late(""), 31_130, 70.0, false).await, 0);
}

#[tokio::test]
async fn a_changed_stab_strikes_the_target_it_names() {
    // The button turns into the stab although it has stages, and the stab's area has no angle.
    let stab = r#"[
        {"TemplateId":10106,"SkillId":220100,"RedirectSkillId":220101,"StageDurationsMs":[400]},
        {"TemplateId":10106,"SkillId":220101,"StageDurationsMs":[400],"AttackRange":250.0,
         "CatchBack":true,"TotalAtk":10.0,"Impacts":[{"DelayMs":200,"TargetingId":-1,
         "Power":10.0,"Areas":[{"Radius":250.0,"Angle":0.0,"MaxTargets":1,"Atk":1.0}]}]}]"#;
    assert_eq!(hits_of(stab, 220_100, 150.0, true).await, 1);
    with_mob(5, 150.0, (stab, "[]"), |mut client, mob| async move {
        client
            .send(C_START_SKILL {
                Target: mob,
                ..cast(220_100)
            })
            .await;
        client.expect(opcode::S_INSTANT_MOVE).await;
        let frames = until::<S_ACTION_STAGE>(&mut client).await;
        let stage = &decoded::<S_ACTION_STAGE>(&frames)[0];
        assert_eq!(stage.SkillId & 0x0FFF_FFFF, 220_101);
    })
    .await;
}

fn press(press: bool) -> C_PRESS_SKILL {
    C_PRESS_SKILL {
        SkillId: (1 << 28) | 20_110,
        Press: press,
        X: 16_260.0,
        Y: 1_253.0,
        Z: -4_410.0,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_guard_that_strikes_at_once_does_not_repeat_it_with_every_press() {
    // Another skill could follow after 1.5 seconds.
    let guard = r#"[{"TemplateId":10106,"SkillId":20110,"StageDurationsMs":[300,9000],"IsHeld":true,
        "RearCancelMs":1500,"AttackRange":90.0,"TotalAtk":10.0,"Impacts":[{"DelayMs":0,
        "TargetingId":-1,"Power":10.0,"Areas":[{"Radius":90.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    with_mob(5, 70.0, (guard, "[]"), |mut client, mob| async move {
        // Held, and let go in between.
        for down in [true, true, false, true, false, true, true, false] {
            client.send(press(down)).await;
        }
        let ping = || frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap();
        client.write(ping()).await;
        let frames = until::<S_RESPONSE_GAMESTAT_PONG>(&mut client).await;
        assert_eq!(hits_on(mob, &frames), 1);
        assert_eq!(decoded::<S_CANNOT_START_SKILL>(&frames).len(), 4);
        tokio::time::sleep(Duration::from_millis(1_800)).await;
        client.send(press(true)).await;
        client.write(ping()).await;
        let frames = until::<S_RESPONSE_GAMESTAT_PONG>(&mut client).await;
        assert_eq!(hits_on(mob, &frames), 1);
    })
    .await;
}

#[tokio::test]
async fn a_flying_blade_strikes_nobody_once_its_owner_is_dead() {
    let blade = r#"[
        {"TemplateId":10106,"SkillId":210100,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":210120,"DelayMs":0,"Speed":100.0,"Range":100.0,"Radius":100.0,
         "Height":30.0,"Forward":true}]},
        {"TemplateId":10106,"SkillId":210120,"TotalAtk":10.0,"LifeMs":1500,"Impacts":[
            {"DelayMs":1000,"TargetingId":-1,"Power":10.0,
             "Areas":[{"Radius":200.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    for dies in [false, true] {
        with_mob(5, 100.0, (blade, "[]"), |mut client, mob| async move {
            client.send(cast(210_100)).await;
            if dies {
                client
                    .send(C_CHAT {
                        Channel: 0,
                        Message: "/@killme".into(),
                    })
                    .await;
            }
            let frames = until::<S_DESPAWN_PROJECTILE>(&mut client).await;
            assert_eq!(hits_on(mob, &frames), usize::from(!dies));
        })
        .await;
    }
}
