// SPDX-License-Identifier: AGPL-3.0-only
//! Emotes that come with a costume.
use super::*;

const KIMONO: u32 = 141_823;
const SUIT: u32 = 141_824;
const WINGS: u32 = 211_899;
const DANCE: u32 = 48;
const FLUTTER: u32 = 51;
const WAVE: u32 = 20;

/// Alice has two costumes; only the first one gives an emote to a character like her.
fn setup() -> Setup {
    let emote =
        |race: i32| format!(r#"{{"Emote":{DANCE},"Race":{race},"Gender":1,"Items":[{KIMONO}]}}"#);
    Setup::new()
        .file(
            "item_metadata.json",
            format!(
                r#"{{"equipment":{{}},"cooldowns":{{}},"categories":{{"{KIMONO}":"style_body",
                    "{SUIT}":"style_body","{WINGS}":"style_back"}},"costume_emotes":[{},
                    {{"Emote":{FLUTTER},"Race":0,"Gender":1,"Items":[{WINGS}]}},
                    {{"Emote":49,"Race":1,"Gender":1,"Items":[{KIMONO}]}}]}}"#,
                emote(0)
            ),
        )
        .bag(
            1,
            &[(100, KIMONO, 0, 1), (101, SUIT, 1, 1), (102, WINGS, 2, 1)],
        )
        .sql("UPDATE characters SET race=0,gender=1")
}

fn listed(frames: &[Vec<u8>]) -> Option<Vec<i32>> {
    let mut lists = all::<S_AVAILABLE_SOCIAL_LIST>(frames);
    let list = lists.pop()?;
    Some(list.Emotes.into_iter().map(|one| one.Id).collect())
}

fn emotes(frames: &[Vec<u8>]) -> Vec<u32> {
    let shown = all::<S_SOCIAL>(frames).into_iter();
    shown.map(|one| one.Animation).collect()
}

#[tokio::test]
async fn a_costume_brings_its_emote_and_takes_it_along() {
    let world = setup().host(3).await;
    let db = world.db.clone();
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let play = |emote| C_SOCIAL {
        Emote: emote,
        ..Default::default()
    };
    // Without the costume only the general ones work.
    assert!(emotes(&ask(&mut alice, play(DANCE)).await).is_empty());
    assert_eq!(emotes(&ask(&mut alice, play(WAVE)).await), [WAVE]);
    assert_eq!(listed(&ask(&mut alice, wear(1, 17)).await), None);
    let frames = ask(&mut alice, wear(0, 17)).await;
    assert_eq!(listed(&frames), Some(vec![DANCE as i32]));
    assert_eq!(emotes(&ask(&mut alice, play(DANCE)).await), [DANCE]);
    // Not one that the costume gives to others.
    assert!(emotes(&ask(&mut alice, play(49)).await).is_empty());
    loop {
        let seen = boris.receive_next::<S_SOCIAL>().await;
        if seen.Animation == DANCE {
            assert_eq!(seen.Target, player_game_id(1));
            break;
        }
    }
    // It is there after a login, and goes with the costume.
    drop(alice);
    let mut alice = companions::relog(&db, world.address, "first", 1).await;
    assert_eq!(emotes(&ask(&mut alice, play(DANCE)).await), [DANCE]);
    let frames = ask(&mut alice, wear(0, 17)).await;
    assert_eq!(listed(&frames), Some(Vec::new()));
    let frames = ask(&mut alice, wear(2, 18)).await;
    assert_eq!(listed(&frames), Some(vec![FLUTTER as i32]));
    assert!(emotes(&ask(&mut alice, play(DANCE)).await).is_empty());
    drop((alice, boris));
    world.end().await;
}
