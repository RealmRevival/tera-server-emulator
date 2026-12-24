// SPDX-License-Identifier: AGPL-3.0-only
//! HP and MP that come at once: with an abnormality, or with each use of a skill.
use super::*;
use kit::{all, frames_within};

/// Takes three quarters of the maximum.
const WOUND: u32 = 801;
/// Gives 15% of it.
const VEIL: u32 = 800;
/// Takes three times as much as there is.
const DOOM: u32 = 802;

/// A Warrior before a wolf of a million HP. The Combo Attack strikes twice, costs 100 MP and puts
/// `debuff` on the wolf.
async fn before_a_wolf(debuff: u32) -> (kit::World, TestClient, S_SPAWN_NPC) {
    let world = kit::Setup::new()
        .file(
            "gameplay.json",
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":1,
                "MaxHp":1000000,"Exp":7,"Behavior":{"RespawnMs":600000},
                "Spawns":[{"ZoneId":5,"X":16300.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
        )
        .file(
            "abnormalities.json",
            r#"[{"Id":800,"DurationMs":500,"IsBuff":true,
                    "HpAtOnce":{"Method":3,"Value":1.15,"OfMaximum":true}},
                {"Id":801,"DurationMs":500,"HpAtOnce":{"Method":3,"Value":0.25,"OfMaximum":true}},
                {"Id":802,"DurationMs":500,"HpAtOnce":{"Method":3,"Value":-2.0,"OfMaximum":true}},
                {"Id":803,"DurationMs":500}]"#,
        )
        .file(
            "class_skills.json",
            r#"{"0":[{"SkillId":1,"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true},
                {"SkillId":2,"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":false,"AutoLearn":true},
                {"SkillId":10100,"RequiredLevel":1,"Race":-1,"Gender":-1,"IsActive":true,"AutoLearn":true}]}"#,
        )
        .file(
            "passivities.json",
            r#"[{"Id":1,"Type":226,"Method":3,"Value":0.1,"Condition":1,"Once":true},
                {"Id":2,"Type":232,"Method":2,"Value":0.05,"Condition":0}]"#,
        )
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10101,"SkillId":10100,"Categories":[9999],"MpCost":100,
                    "PhysicalFactor":1.0,"StageDurationsMs":[600],"AttackRange":300.0,
                    "Impacts":[
                        {{"DelayMs":0,"TargetingId":1,"TargetingIndex":0,"Power":1.0,"Areas":[{{"Radius":300.0,"Angle":360.0,"Atk":1.0}}]}},
                        {{"DelayMs":200,"TargetingId":2,"TargetingIndex":1,"Power":1.0,"Areas":[{{"Radius":300.0,"Angle":360.0,"Atk":1.0}}]}}],
                    "TargetAbnormalities":[{{"DelayMs":0,"AbnormalityId":{debuff},
                        "Landing":{{"Rate":1000.0}}}}]}}]"#
            ),
        )
        .host(1)
        .await;
    let mut alice = world.alice().await;
    let wolf = alice.receive_next::<S_SPAWN_NPC>().await;
    (world, alice, wolf)
}

fn own_changes(frames: &[Vec<u8>]) -> Vec<S_CREATURE_CHANGE_HP> {
    let mut changes = all::<S_CREATURE_CHANGE_HP>(frames);
    changes.retain(|change| change.Target == player_game_id(1));
    changes
}

async fn afflict(client: &mut TestClient, id: u32) -> S_CREATURE_CHANGE_HP {
    kit::console(client, &format!("/@abnormality {id} 500")).await;
    let frames = client.frames_so_far().await;
    own_changes(&frames).remove(0)
}

/// What a share of `max` comes to, cut off.
fn share(max: i64, value: f64) -> i64 {
    (max as f64 * value + 1e-6) as i64
}

#[tokio::test]
async fn an_abnormality_takes_or_gives_hp_as_it_begins() {
    let (world, mut alice, _) = before_a_wolf(803).await;
    let hurt = afflict(&mut alice, WOUND).await;
    assert_eq!(hurt.Diff, -share(hurt.MaxHp, 0.75));
    let healed = afflict(&mut alice, VEIL).await;
    assert!((healed.Diff - share(healed.MaxHp, 0.15)).abs() <= 1);
    assert_eq!(healed.CurHp, hurt.CurHp + healed.Diff);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_monster_dies_of_an_abnormality_that_takes_all_its_hp() {
    let (world, mut alice, wolf) = before_a_wolf(DOOM).await;
    alice.send(swing()).await;
    let frames = frames_within(&mut alice, Duration::from_secs(1)).await;
    let gone = all::<S_DESPAWN_NPC>(&frames);
    assert!(gone.iter().any(|it| it.GameId == wolf.GameId));
    drop(alice);
    world.end().await;
}

fn swing() -> C_START_SKILL {
    C_START_SKILL {
        SkillId: kit::action(10_100),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16300.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_skill_gives_mp_as_it_begins_and_hp_once_however_often_it_strikes() {
    let (world, mut alice, wolf) = before_a_wolf(803).await;
    let hurt = afflict(&mut alice, WOUND).await;
    alice.send(swing()).await;
    let frames = frames_within(&mut alice, Duration::from_millis(500)).await;
    let hits = all::<S_EACH_SKILL_RESULT>(&frames);
    let hits = hits.iter().filter(|hit| hit.Target == wolf.GameId);
    assert_eq!(hits.count(), 2);
    let gained: Vec<i64> = own_changes(&frames).iter().map(|it| it.Diff).collect();
    assert_eq!(gained, [share(hurt.MaxHp, 0.1)]);
    let mp = all::<S_PLAYER_CHANGE_MP>(&frames);
    let wanted = share(i64::from(mp[0].Max), 0.05) as i32;
    assert!(mp.iter().any(|it| it.Diff == wanted), "{mp:?}");
    drop(alice);
    world.end().await;
}
