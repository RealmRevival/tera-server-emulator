// SPDX-License-Identifier: AGPL-3.0-only
//! Private chat channels: who may do what, and what the others hear.
use super::*;

const BANNED: &str = "SMT_CHAT_BAN_CHANNEL";

fn create(name: &str, invited: &[u32]) -> C_CREATE_PRIVATE_CHANNEL {
    let invited = invited.iter();
    C_CREATE_PRIVATE_CHANNEL {
        Members: invited
            .map(|&player| PrivateChannelMemberId { PlayerId: player })
            .collect(),
        Name: name.into(),
        Password: 1234,
    }
}

fn join(name: &str, password: u16) -> C_JOIN_PRIVATE_CHANNEL {
    C_JOIN_PRIVATE_CHANNEL {
        Name: name.into(),
        Password: password,
    }
}

fn password(old: u16, new: u16) -> C_CHANGE_CHANNEL_PASSWORD {
    C_CHANGE_CHANNEL_PASSWORD {
        Index: 0,
        Password: old,
        NewPassword: new,
    }
}

fn kick(name: &str) -> C_KICK_CHANNEL_MEMBER {
    C_KICK_CHANNEL_MEMBER {
        Name: name.into(),
        Index: 0,
    }
}

async fn joined(client: &mut TestClient) -> Vec<JoinedChannelEntry> {
    send_empty(client, opcode::C_REUQUEST_JOINED_CHANNEL_LIST).await;
    let list = client.receive_next::<S_REQUEST_JOINED_CHANNEL_LIST>().await;
    list.Channels
}

#[tokio::test]
async fn the_owner_of_a_channel_changes_its_password_and_throws_out() {
    let world = Setup::new().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let says = |frames: &[Vec<u8>], text: &str| kit::says(frames, text);

    // Nobody joins what does not exist, and names and passwords have limits.
    boris.send(join("Raid", 1234)).await;
    told(&mut boris, "SMT_CHAT_DONT_JOIN_CHANNEL_PRIVATE").await;
    for name in ["R", "RaidersOf", "<b>"] {
        alice.send(create(name, &[])).await;
        told(&mut alice, "SMT_CHAT_CANT_MAKE_CHANNEL_IS_NAME").await;
    }
    alice.send(create("Raid", &[])).await;
    let mine = alice.receive_next::<S_JOIN_PRIVATE_CHANNEL>().await;
    boris.send(create("raid", &[])).await;
    told(&mut boris, "SMT_CHAT_CANT_MAKE_CHANNEL_IS_SAME_NAME").await;

    boris.send(join("raid", 1234)).await;
    boris.receive_next::<S_JOIN_PRIVATE_CHANNEL>().await;
    let seen = joined(&mut boris).await;
    let seen = seen.iter();
    let seen = seen.map(|it| (it.Name.as_str(), it.Index, it.Password, it.Members));
    assert_eq!(seen.collect::<Vec<_>>(), [("Raid", 0, 1234, 2)]);

    // A guest changes nothing.
    for frames in [
        ask(&mut boris, password(1234, 1)).await,
        ask(&mut boris, kick("Alice")).await,
    ] {
        assert!(says(&frames, "SMT_CHAT_CANT_COMMAND_IS_UNAUTHORIZED"));
    }
    let frames = ask(&mut alice, password(1, 5678)).await;
    assert!(says(&frames, "SMT_CHAT_CANT_COMMAND_IS_PASSWORD_FAIL"));
    let frames = ask(&mut alice, password(1234, 5678)).await;
    assert!(says(&frames, "SMT_CHAT_CHANGE_PASSWORD"));
    let frames = ask(&mut alice, kick("Clara")).await;
    assert!(says(&frames, "SMT_CHAT_CHARACTER_NONEXISTENT"));

    // Boris is out at once and hears it; Alice reads who is gone.
    boris.frames_so_far().await;
    let frames = ask(&mut alice, kick("boris")).await;
    let gone = all::<S_PRIVATE_CHANNEL_NOTICE>(&frames);
    assert_eq!((gone.len(), gone[0].Name.as_str()), (1, "Boris"));
    let frames = boris.frames_so_far().await;
    let left = all::<S_LEAVE_PRIVATE_CHANNEL>(&frames);
    assert_eq!((left.len(), left[0].ChannelId), (1, mine.ChannelId));
    assert!(says(&frames, BANNED));
    assert!(joined(&mut boris).await.is_empty());
    let line = C_CHAT {
        Message: "still here".into(),
        Channel: 11,
    };
    boris.send(line).await;
    ping_through(&mut boris).await;
    assert!(all::<S_CHAT>(&alice.frames_so_far().await).is_empty());
    boris.send(join("raid", 1234)).await;
    told(&mut boris, "SMT_CHAT_CANT_COMMAND_IS_PASSWORD_FAIL").await;

    // A stranger asks for the channel by its number and learns nothing, least of all the password.
    let asked = C_REQUEST_PRIVATE_CHANNEL_INFO {
        ChannelId: mine.ChannelId,
    };
    let frames = ask(&mut boris, asked).await;
    assert!(all::<S_REQUEST_PRIVATE_CHANNEL_INFO>(&frames).is_empty());
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn nobody_is_taken_into_a_channel_by_whom_it_blocks() {
    let world = Setup::new().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    world.db.lock().block_user(2, "Alice").unwrap();
    let frames = ask(&mut alice, create("Raid", &[2, 99])).await;
    assert!(says(&frames, "SMT_CHAT_CANT_INVITE_CHANNEL_IS_LIMIT"));
    assert!(joined(&mut boris).await.is_empty());

    world.db.lock().unblock_user(2, 1).unwrap();
    let invite = C_EDIT_PRIVATE_CHANNEL {
        Members: vec![PrivateChannelMemberId { PlayerId: 2 }],
        Name: "Raid".into(),
        Password: 1234,
    };
    alice.send(invite).await;
    let taken = boris.receive_next::<S_JOIN_PRIVATE_CHANNEL>().await;
    assert_eq!(taken.Name, "Raid");
    drop((alice, boris));
    world.end().await;
}

/// The client keeps its channels through a teleport, and so does the server.
#[tokio::test]
async fn a_channel_outlasts_a_journey_and_ends_with_a_logout() {
    let world = Setup::new().host(3).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    alice.send(create("Raid", &[2])).await;
    boris.receive_next::<S_JOIN_PRIVATE_CHANNEL>().await;
    console(&mut alice, "/@force_load_topo").await;
    alice.receive_next::<S_LOAD_TOPO>().await;
    arrive(&mut alice).await;
    ping_through(&mut alice).await;
    let line = C_CHAT {
        Message: "back again".into(),
        Channel: 11,
    };
    alice.send(line).await;
    let heard = boris.receive_next::<S_CHAT>().await;
    assert_eq!((heard.Channel, heard.Message.as_str()), (11, "back again"));

    // Boris gets the channel once its owner is gone, and Alice does not come back into it.
    drop(alice);
    while boris.receive_next::<S_PRIVATE_CHANNEL_NOTICE>().await.Name != "Boris" {}
    let mut alice = world.alice().await;
    assert!(joined(&mut alice).await.is_empty());
    let frames = ask(&mut boris, password(1234, 1111)).await;
    assert!(says(&frames, "SMT_CHAT_CHANGE_PASSWORD"));
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn a_flood_of_channels_is_held_back() {
    let world = Setup::new().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    alice.send(create("Raid", &[])).await;
    alice.receive_next::<S_JOIN_PRIVATE_CHANNEL>().await;
    for _ in 0..50 {
        boris.send(join("Raid", 1234)).await;
        boris.send(C_LEAVE_PRIVATE_CHANNEL { Index: 0 }).await;
    }
    let frames = boris.frames_so_far().await;
    assert!(says(&frames, "SMT_CHAT_PENALTY_START"));
    let heard = all::<S_PRIVATE_CHANNEL_NOTICE>(&alice.frames_so_far().await);
    assert!((10..=20).contains(&heard.len()), "{}", heard.len());
    drop((alice, boris));
    world.end().await;
}
