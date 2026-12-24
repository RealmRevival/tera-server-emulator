// SPDX-License-Identifier: AGPL-3.0-only
//! Campfires: lighting one, what resting there gives, and who does not rest.

use super::*;

const WOOD: u32 = 974;
const FIRE: u32 = 13;
/// Its time stands still at a campfire, unlike that of the next.
const HELD: u32 = 64;
const PLAIN: u32 = 18_806;
/// A skill that only strengthens its caster, which is no fight.
const SKILL: u32 = 10_100;
const BUFF: u32 = 18_807;

fn light() -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: WOOD,
        Amount: 1,
        ..Default::default()
    }
}

async fn camp() -> World {
    Setup::new()
        .level(60)
        .sql("UPDATE characters SET hp=1000")
        .bag(1, &[(1, WOOD, 0, 3)])
        .file(
            "abnormalities.json",
            format!(
                r#"[{{"Id":{HELD},"DurationMs":10000,"Kind":9661,"IsBuff":true}},
                    {{"Id":{PLAIN},"DurationMs":10000,"Kind":1,"IsBuff":true}},
                    {{"Id":{BUFF},"DurationMs":900000,"Kind":2,"IsBuff":true}}]"#
            ),
        )
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10101,"SkillId":{SKILL},"IsNonDamaging":true,"CooldownMs":20000,
                     "StageDurationsMs":[100],"SelfAbnormalities":[{{"DelayMs":0,"AbnormalityId":{BUFF}}}]}}]"#
            ),
        )
        .host(2)
        .await
}

async fn status(client: &mut TestClient) -> (u32, u32) {
    let seen = client.receive_next::<S_USER_STATUS>().await;
    assert_eq!(seen.GameId, player_game_id(1));
    (seen.Status, seen.AffectedByCampfire)
}

async fn seconds(count: f32) {
    tokio::time::sleep(Duration::from_secs_f32(count)).await;
}

#[tokio::test]
async fn a_campfire_burns_for_its_time_and_heals_who_rests_there() {
    let world = camp().await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    // Boris is too far away to rest.
    boris
        .send(C_PLAYER_LOCATION {
            X: boris.entry.X + 500.0,
            Y: boris.entry.Y,
            Z: boris.entry.Z,
            ..Default::default()
        })
        .await;
    alice.send(light()).await;
    let since = tokio::time::Instant::now();
    let fire = alice.receive_next::<S_SPAWN_BONFIRE>().await;
    assert_eq!((fire.Kind, fire.Weak), (FIRE, 0));
    let ahead = (fire.X - alice.entry.X).hypot(fire.Y - alice.entry.Y);
    assert!((29.0..31.0).contains(&ahead), "{ahead}");
    let seen = boris.receive_next::<S_SPAWN_BONFIRE>().await;
    assert_eq!(seen.GameId, fire.GameId);
    assert_eq!(status(&mut alice).await, (2, FIRE));
    assert_eq!(status(&mut boris).await, (2, FIRE));
    let first = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
    let second = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
    let part = (first.MaxHp as f64 * 0.015) as i64;
    assert_eq!(
        (first.CurHp, second.CurHp),
        (1_000 + part, 1_000 + 2 * part)
    );
    assert!((6.0..9.0).contains(&since.elapsed().as_secs_f32()));
    // No second one beside it, and none is taken for that.
    let refused = ask(&mut alice, light()).await;
    assert!(says(&refused, "SMT_REST_CAMPFIRE_EXIST"));
    assert_eq!(bag(&world.db, 1), [(WOOD, 2)]);
    // Everybody hears of both ends of its time, long after the last word.
    async fn until(client: &mut TestClient, since: tokio::time::Instant, second: u64) {
        while since.elapsed().as_secs() < second {
            seconds(5.0).await;
            client.frames_so_far().await;
        }
    }
    until(&mut boris, since, 494).await;
    let weak = boris.receive_next::<S_BONFIRE_STATUS>().await;
    assert!(weak.Weak && (499..502).contains(&since.elapsed().as_secs()));
    until(&mut boris, since, 994).await;
    let gone = boris.receive_next::<S_DESPAWN_BONFIRE>().await;
    assert_eq!((gone.GameId, gone.BurntOut), (fire.GameId, true));
    assert!((999..1_003).contains(&since.elapsed().as_secs()));
    assert_eq!(status(&mut boris).await, (0, 0));
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn at_a_campfire_skills_cool_down_twice_as_fast_and_some_effects_wait() {
    let world = camp().await;
    let (mut alice, boris) = (world.alice().await, world.boris().await);
    alice.send(light()).await;
    assert_eq!(status(&mut alice).await, (2, FIRE));
    for effect in [HELD, PLAIN] {
        console(&mut alice, &format!("/@abnormality {effect}")).await;
    }
    let cast = || C_START_SKILL {
        SkillId: action(SKILL),
        ..Default::default()
    };
    let starts = |frames: Vec<Vec<u8>>| all::<S_CANNOT_START_SKILL>(&frames).is_empty();
    assert!(starts(ask(&mut alice, cast()).await));
    seconds(9.0).await;
    assert!(!starts(ask(&mut alice, cast()).await));
    seconds(1.5).await;
    let ready = ask(&mut alice, cast()).await;
    // The time of one effect is over, that of the other has not begun.
    let ended: Vec<_> = all::<S_ABNORMALITY_END>(&ready);
    assert_eq!(ended.iter().map(|end| end.Id).collect::<Vec<_>>(), [PLAIN]);
    assert!(starts(ready));
    seconds(60.0).await;
    let still = alice.frames_so_far().await;
    assert!(all::<S_ABNORMALITY_END>(&still).is_empty());
    alice
        .send(C_PLAYER_LOCATION {
            X: alice.entry.X - 600.0,
            Y: alice.entry.Y,
            Z: alice.entry.Z,
            ..Default::default()
        })
        .await;
    assert_eq!(status(&mut alice).await, (0, 0));
    let left = tokio::time::Instant::now();
    let ended = alice.receive_next::<S_ABNORMALITY_END>().await;
    assert_eq!(ended.Id, HELD);
    assert!((6.0..11.0).contains(&left.elapsed().as_secs_f32()));
    drop((alice, boris));
    world.end().await;
}
