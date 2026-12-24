// SPDX-License-Identifier: AGPL-3.0-only
//! Friend requests between two online players.
use super::*;

const FRIENDS: u32 = 0;
const ASKED: u32 = 1;
const WAS_ASKED: u32 = 2;

async fn pair() -> (TestClient, TestClient, tokio::task::JoinHandle<()>) {
    let (address, server) = start_test_world(None).await;
    let alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    (alice, boris, server)
}

fn ask(name: &str, message: &str) -> C_ADD_FRIEND {
    C_ADD_FRIEND {
        Name: name.into(),
        Message: message.into(),
    }
}

async fn friends(client: &mut TestClient) -> Vec<FriendEntry> {
    client.receive_next::<S_FRIEND_LIST>().await.Friends
}

/// The next system message without its parameters' separators.
async fn message(client: &mut TestClient) -> String {
    let text = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    text.replace('\x0b', " ")
}

#[tokio::test]
async fn a_friend_request_is_accepted_and_noted_on_both_sides() {
    let (mut alice, mut boris, server) = pair().await;
    alice.send(ask("boris", "From the dungeon")).await;
    let mine = friends(&mut alice).await.remove(0);
    assert_eq!((mine.Name.as_str(), mine.Type), ("Boris", ASKED));
    let list = boris.receive_next::<S_FRIEND_LIST>().await;
    // The kind the client opens its question for, at its place in the raw entry.
    let bytes = list.encode().unwrap();
    let first = usize::from(u16::from_le_bytes([bytes[6], bytes[7]]));
    assert_eq!(bytes[first + 0x3b..first + 0x3f], WAS_ASKED.to_le_bytes());
    let request = &list.Friends[0];
    assert_eq!(
        (request.Name.as_str(), request.MyNote.as_str()),
        ("Alice", "From the dungeon")
    );

    // Only the asked player can accept. Boris's own request crosses hers and changes nothing.
    let accept = |name: &str| C_ACCEPT_FRIEND { Name: name.into() };
    let states = boris.receive_next::<S_UPDATE_FRIEND_INFO>().await;
    assert_eq!(states.Friends[0].Status, 2);
    alice.send(accept("Boris")).await;
    boris.send(ask("Alice", "")).await;
    assert_eq!(
        message(&mut boris).await,
        message_id("SMT_FRIEND_ALREADY_EXIST")
    );

    // The client's own bytes: the offset of the name, then the name.
    let mut wire = vec![18, 0, 0, 0, 6, 0];
    wire[2..4].copy_from_slice(&opcode::C_ACCEPT_FRIEND.to_le_bytes());
    wire.extend("Alice\0".encode_utf16().flat_map(u16::to_le_bytes));
    boris.write(wire).await;
    assert_eq!(
        message(&mut boris).await,
        format!("{} UserName Alice", message_id("SMT_FRIEND_ADD_SUCCESS"))
    );
    assert_eq!(friends(&mut boris).await[0].Type, FRIENDS);
    // Friends see each other online; before the answer neither did.
    let states = boris.receive_next::<S_UPDATE_FRIEND_INFO>().await;
    assert_eq!(states.Friends[0].Status, 0);
    assert_eq!(
        message(&mut alice).await,
        format!(
            "{} UserName Boris",
            message_id("SMT_FRIEND_SOMEONE_ADDED_ME")
        )
    );
    assert_eq!(friends(&mut alice).await[0].Type, FRIENDS);

    // A note is private and at most 20 characters long; the longer one gets no answer.
    for memo in ["123456789012345678901", "Heals well"] {
        alice
            .send(C_CHANGE_FRIEND_MEMO {
                Memo: memo.into(),
                Id: mine.Id,
            })
            .await;
    }
    let changed = alice.receive_next::<S_RESULT_CHANGE_FRIEND_MEMO>().await;
    assert_eq!((changed.Memo.as_str(), changed.Id), ("Heals well", mine.Id));
    assert_eq!(changed.encode().unwrap()[4..10], {
        let id = mine.Id.to_le_bytes();
        [10, 0, id[0], id[1], id[2], id[3]]
    });
    boris
        .write(frame(opcode::C_UPDATE_FRIEND_INFO, &[]).unwrap())
        .await;
    let hers = friends(&mut boris).await.remove(0);
    assert_eq!(hers.MyNote, "From the dungeon");

    // Ending the friendship ends it for both.
    boris.send(C_DELETE_FRIEND { Id: hers.Id }).await;
    assert!(friends(&mut boris).await.is_empty());
    assert_eq!(
        message(&mut boris).await,
        format!("{} UserName Alice", message_id("SMT_FRIEND_DELETE_SUCCESS"))
    );
    assert_eq!(alice.receive_next::<S_DELETE_FRIEND>().await.Id, mine.Id);
    assert!(friends(&mut alice).await.is_empty());
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn crossing_requests_leave_one_open_request() {
    let (mut alice, mut boris, server) = pair().await;
    alice.send(ask("Boris", "")).await;
    boris.send(ask("Alice", "")).await;
    let kinds = [
        friends(&mut alice).await[0].Type,
        friends(&mut boris).await[0].Type,
    ];
    // Whoever came second is refused and already has the other's request to answer.
    let (asked, asker_name) = if kinds == [ASKED, WAS_ASKED] {
        (&mut boris, "Alice")
    } else {
        assert_eq!(kinds, [WAS_ASKED, ASKED]);
        (&mut alice, "Boris")
    };
    asked
        .send(C_ACCEPT_FRIEND {
            Name: asker_name.into(),
        })
        .await;
    for client in [&mut alice, &mut boris] {
        let list = friends(client).await;
        assert_eq!((list.len(), list[0].Type), (1, FRIENDS));
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn blocks_beat_requests_and_repeated_requests_stop() {
    let (mut alice, mut boris, server) = pair().await;
    alice.send(ask("Nobody", "")).await;
    assert_eq!(
        message(&mut alice).await,
        message_id("SMT_FRIEND_NOT_EXIST_USER")
    );
    alice.send(ask("Alice", "")).await;
    assert_eq!(
        message(&mut alice).await,
        message_id("SMT_FRIEND_INVALID_TARGET")
    );

    // Boris refuses once and blocks once; both take the request away from Alice.
    alice.send(ask("Boris", "")).await;
    assert_eq!(friends(&mut alice).await[0].Type, ASKED);
    let request = friends(&mut boris).await.remove(0);
    boris.send(C_DELETE_FRIEND { Id: request.Id }).await;
    assert!(friends(&mut alice).await.is_empty());
    alice.send(ask("Boris", "")).await;
    assert_eq!(friends(&mut alice).await[0].Type, ASKED);
    boris
        .send(C_BLOCK_USER {
            Name: "Alice".into(),
            ServerId: 2800,
        })
        .await;
    assert!(friends(&mut alice).await.is_empty());
    boris.receive_next::<S_USER_BLOCK_LIST>().await;

    alice.send(ask("Boris", "")).await;
    assert_eq!(
        message(&mut alice).await,
        format!("{} UserName Boris", message_id("SMT_FRIEND_BLOCKED_USER"))
    );
    // Three requests to one player are the most of a day.
    alice.send(ask("Boris", "")).await;
    assert_eq!(
        message(&mut alice).await,
        message_id("SMT_FRIEND_OVER_TRIED")
    );
    boris.send(ask("Alice", "")).await;
    assert_eq!(
        message(&mut boris).await,
        format!(
            "{} UserName Alice",
            message_id("SMT_FRIEND_CANT_INVITE_IS_BAN_USER")
        )
    );
    drop((alice, boris));
    server.await.unwrap();
}
