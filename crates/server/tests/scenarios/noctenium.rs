// SPDX-License-Identifier: AGPL-3.0-only
//! Noctenium: infusions that skills use up, and elixirs that last for a time.

use super::class_mechanics::{blow, cast, learned, world_with_a_target};
use super::*;

const INFUSION: u32 = 1_300;
const INFUSED: u32 = 902;
const ELIXIR: u32 = 922;
/// A shot of a Gunner that noctenium makes 11% stronger, and one it knows nothing of.
const SHOT: u32 = 40_101;
const OTHER: u32 = 10_100;
/// A shot of an Archer that it makes 15% faster.
const FAST: u32 = 50_100;

async fn world(class: i32, skill: u32) -> (tempfile::TempDir, Database, TestClient) {
    let template = 10_101 + class as u32;
    let effects = format!(
        r#"[{{"Id":{INFUSED},"DurationMs":2147483647,"IsBuff":true,"Kind":49,"Infinite":true,
             "TooltipValues":[{{"EffectType":203,"Value":1.0}}]}},
            {{"Id":{ELIXIR},"DurationMs":1800000,"IsBuff":true,"Kind":49,
             "TooltipValues":[{{"EffectType":282,"Value":1.0}},{{"EffectType":317,"Value":1.0}}]}}]"#
    );
    let skills = [blow(template, skill), blow(template, OTHER)].join(",");
    let files = [
        ("player_skills.json", format!("[{skills}]")),
        ("abnormalities.json", effects),
        learned(class, &[skill, OTHER]),
    ];
    let (temp, db, address, _server) = world_with_a_target(class, &files, 1).await;
    db.lock().exchange(1, &[(INFUSION, 2)], 0).unwrap().unwrap();
    let client = TestClient::connect(address, "first", 1).await;
    (temp, db, client)
}

fn infuse() -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: INFUSION,
        Amount: 1,
        ..Default::default()
    }
}

async fn left(client: &mut TestClient) -> i32 {
    client
        .receive_next::<S_PLAYER_CHANGE_NOCTAN_COUNT>()
        .await
        .Count
}

async fn damage(client: &mut TestClient, skill: u32) -> f64 {
    let seen = cast(client, skill, 0).await;
    assert_eq!(seen.hits.len(), 1, "{seen:?}");
    seen.hits[0].1
}

#[tokio::test]
async fn an_infusion_strengthens_its_skills_until_the_last_is_used() {
    let shots = [SHOT, OTHER, SHOT, SHOT];
    let (_temp, _db, mut plain) = world(9, SHOT).await;
    let mut before = Vec::new();
    for skill in shots {
        before.push(damage(&mut plain, skill).await);
    }
    let (_temp, db, mut client) = world(9, SHOT).await;
    // Switching it on, off and on again takes none.
    client.send(infuse()).await;
    assert_eq!(left(&mut client).await, 2);
    client.send(infuse()).await;
    let off = client.receive_next::<S_ABNORMALITY_END>().await;
    assert_eq!(off.Id, INFUSED);
    client.send(infuse()).await;
    assert_eq!(left(&mut client).await, 2);
    assert_eq!(db.lock().amount_in_bag(1, INFUSION).unwrap(), 2);
    let expected = [
        (1.11, 1, false),
        (1.0, 1, false),
        (1.11, 0, true),
        (1.0, 0, false),
    ];
    for ((skill, before), (more, held, ends)) in shots.into_iter().zip(before).zip(expected) {
        let seen = cast(&mut client, skill, 0).await;
        let ratio = seen.hits[0].1 / before;
        assert!((ratio - more).abs() < 0.01, "{ratio} instead of {more}");
        assert_eq!(db.lock().amount_in_bag(1, INFUSION).unwrap(), held);
        assert_eq!(seen.ended.contains(&INFUSED), ends, "{seen:?}");
    }
    // Without any there is nothing to switch on.
    let nothing = ask(&mut client, infuse()).await;
    assert!(all::<S_ABNORMALITY_BEGIN>(&nothing).is_empty());
}

#[tokio::test]
async fn an_elixir_does_more_and_takes_no_infusion() {
    let (_temp, db, mut client) = world(5, FAST).await;
    let speed = async |client: &mut TestClient| {
        client
            .send(C_START_SKILL {
                SkillId: action(FAST),
                X: 16260.0,
                Y: 1253.0,
                Z: -4410.0,
                ..Default::default()
            })
            .await;
        let stage = client.receive_next::<S_ACTION_STAGE>().await;
        client.receive_next::<S_ACTION_END>().await;
        f64::from(stage.Speed)
    };
    let plain = speed(&mut client).await;
    console(&mut client, &format!("/@abnormality {ELIXIR}")).await;
    let told = client.receive_next::<S_NOCTAN_VARIATION_INFO>().await;
    assert_eq!((told.Active, told.Variation), (true, 1));
    let ratio = speed(&mut client).await / plain;
    assert!((ratio - 1.225).abs() < 0.001, "{ratio}");
    assert_eq!(db.lock().amount_in_bag(1, INFUSION).unwrap(), 2);
    tokio::time::sleep(Duration::from_secs(1_800)).await;
    let ended = client.frames_so_far().await;
    let told = all::<S_NOCTAN_VARIATION_INFO>(&ended);
    assert_eq!(told.iter().map(|it| it.Active).collect::<Vec<_>>(), [false]);
    assert!((speed(&mut client).await / plain - 1.0).abs() < 0.001);
}
