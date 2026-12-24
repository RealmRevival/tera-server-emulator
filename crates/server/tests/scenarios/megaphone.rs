// SPDX-License-Identifier: AGPL-3.0-only
//! Megaphones: one line for the whole server.
use super::*;

const MEGAPHONE: u32 = 200_861;
const CHANNEL: u32 = 213;

fn shout(instance: i64, line: &str) -> C_REQUEST_MEGAPHONE {
    C_REQUEST_MEGAPHONE {
        Message: line.into(),
        DbId: instance,
    }
}

fn heard(frames: &[Vec<u8>]) -> Vec<String> {
    let lines = all::<S_CHAT>(frames).into_iter();
    lines
        .filter(|line| line.Channel == CHANNEL)
        .map(|line| line.Message)
        .collect()
}

#[tokio::test]
async fn a_megaphone_reaches_everybody_and_is_used_up() {
    let world = Setup::new()
        .bag(1, &[(900, MEGAPHONE, 0, 3), (901, 6_550, 1, 5)])
        .items(&[(902, 1, 152_711, 101, 0, 1), (903, 2, MEGAPHONE, 0, 0, 1)])
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);

    // Markup is taken out, and the client shows the pause.
    let line = "<FONT>Selling <b>gold</b>\nhere</FONT>";
    let frames = ask(&mut alice, shout(900, line)).await;
    let wanted = "<FONT>Selling bgold/b here</FONT>";
    assert_eq!(heard(&frames), [wanted]);
    assert_eq!(heard(&boris.frames_so_far().await), [wanted]);
    let pause = &all::<S_START_COOLTIME_ITEM>(&frames)[0];
    assert_eq!((pause.ItemId, pause.Cooldown), (MEGAPHONE, 5));
    assert_eq!(bag(&world.db, 1), [(MEGAPHONE, 2), (6_550, 5)]);

    // Too soon, too long, nothing to say, no megaphone, and one of somebody else.
    let frames = ask(&mut alice, shout(902, "again")).await;
    assert!(says(&frames, "SMT_CHAT_CANT_USE_MEGAPHONE_COOLTIME"));
    tokio::time::sleep(Duration::from_secs(5)).await;
    let frames = ask(&mut alice, shout(900, &"x".repeat(51))).await;
    assert!(says(&frames, "SMT_CHAT_CANT_INPUT_MEGAPHONE"));
    ask(&mut alice, shout(900, "<FONT> </FONT>")).await;
    for instance in [901, 903, 12_345] {
        let frames = ask(&mut alice, shout(instance, "free")).await;
        assert!(says(&frames, "SMT_CHAT_CANT_USE_MEGAPHONE_AMOUNT"));
    }
    assert!(heard(&boris.frames_so_far().await).is_empty());
    assert_eq!(bag(&world.db, 1), [(MEGAPHONE, 2), (6_550, 5)]);
    assert_eq!(bag(&world.db, 2), [(MEGAPHONE, 1)]);

    // The last one of a stack in the pocket goes as well. Who blocks Alice does not hear her.
    world.db.lock().block_user(2, "Alice").unwrap();
    let frames = ask(&mut alice, shout(902, &"x".repeat(50))).await;
    assert_eq!(heard(&frames).len(), 1);
    assert!(heard(&boris.frames_so_far().await).is_empty());
    let pocket = world.db.lock().items(1, tera_database::Container::Pocket);
    assert!(pocket.unwrap().is_empty());
    drop((alice, boris));
    world.end().await;
}
