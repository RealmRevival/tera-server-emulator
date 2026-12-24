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
    let row = boris.receive_next::<S_ADD_BLOCKED_USER>().await;
    assert_eq!((row.Name.as_str(), row.ServerId), ("Alice", 2800));
    // Again is once too often.
    boris
        .send(C_BLOCK_USER {
            Name: "alice".into(),
            ServerId: 2800,
        })
        .await;
    assert_eq!(
        message(&mut boris).await,
        message_id("SMT_BANLIST_CANT_REG_ALREADY_USERNAME")
    );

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

#[tokio::test]
async fn introductions_notes_and_the_time_played_are_kept() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    let clara = C_CREATE_USER {
        Name: "Clara".into(),
        ..Default::default()
    };
    assert!(db.lock().create("third", &clara).unwrap());
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("INSERT INTO character_play_time VALUES (1, 3600);")
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let limits = tera_database::FriendLimits {
        entries: 10,
        asks: 3,
    };
    db.lock().ask_friend(1, "Boris", "", &limits, 0).unwrap();
    assert!(db.lock().accept_friend(2, "Alice").unwrap().is_some());
    let introduce = |text: &str| C_CHANGE_MY_PROFILE { Text: text.into() };
    alice.send(introduce(" Tank, evenings ")).await;
    let own = alice.receive_next::<S_RESULT_CHANGE_MY_PROFILE>().await;
    assert_eq!(own.Text, "Tank, evenings");
    let news = boris.receive_next::<S_CHANGE_FRIEND_PROFILE>().await;
    boris
        .write(frame(opcode::C_UPDATE_FRIEND_INFO, &[]).unwrap())
        .await;
    let list = boris.receive_next::<S_FRIEND_LIST>().await;
    assert_eq!(
        (news.Text.as_str(), news.Id),
        ("Tank, evenings", list.Friends[0].Id)
    );
    assert_eq!(list.Friends[0].TheirNote, "Tank, evenings");
    assert_eq!(list.PersonalNote, "");

    // A note about somebody blocked is kept; nobody writes into the list of somebody else.
    boris
        .send(C_BLOCK_USER {
            Name: "Clara".into(),
            ServerId: 2800,
        })
        .await;
    let blocked = boris.receive_next::<S_ADD_BLOCKED_USER>().await;
    for (client, memo) in [(&mut boris, "sells rocks"), (&mut alice, "is nice")] {
        client
            .send(C_EDIT_BLOCKED_USER_MEMO {
                Memo: memo.into(),
                Id: blocked.Id,
                ServerId: 2800,
            })
            .await;
        client.frames_so_far().await;
    }
    let kept = db.lock().blocked_users(2).unwrap();
    assert_eq!(
        (kept[0].name.as_str(), kept[0].memo.as_str()),
        ("Clara", "sells rocks")
    );

    // The mail window finds names, whoever is offline too.
    for (asked, found) in [("clara", Some("Clara")), ("Nobody", None)] {
        alice
            .send(C_FINDNAME {
                Name: asked.into(),
                Kind: 1,
            })
            .await;
        if let Some(found) = found {
            let answer = alice.receive_next::<S_FINDNAME>().await;
            assert_eq!((answer.Name.as_str(), answer.Kind), (found, 1));
        } else {
            let missing = tera_protocol::sysmsg::format("SMT_CANNOT_SENDPARCEL_NO_RECEIVER", &[]);
            let answer = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
            assert_eq!(answer.Message, missing);
        }
    }

    alice.send(C_PLAY_TIME {}).await;
    let played = alice.receive_next::<S_PLAY_TIME>().await.Seconds;
    assert!((3_600..3_700).contains(&played), "{played}");
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    drop(alice);
    let mut clara = TestClient::connect(address, "third", 3).await;
    clara.send(C_PLAY_TIME {}).await;
    assert!(clara.receive_next::<S_PLAY_TIME>().await.Seconds < 100);
    drop((boris, clara));
    server.await.unwrap();
    assert!(db.lock().play_time(1).unwrap() > 3_600);
}

/// Friends see what a player shows of itself and where it is, unless it hides.
#[tokio::test]
async fn friends_see_state_and_place_and_nobody_else_does() {
    let world = Setup::new().host(2).await;
    let limits = tera_database::FriendLimits {
        entries: 10,
        asks: 3,
    };
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let show = |state| C_CHANGE_MY_STATE { State: state };
    // Strangers hear nothing, not even with an open request.
    world
        .db
        .lock()
        .ask_friend(1, "Boris", "", &limits, 0)
        .unwrap();
    kit::ask(&mut alice, show(1)).await;
    let heard = boris.frames_so_far().await;
    assert!(all::<S_CHANGE_FRIEND_STATE>(&heard).is_empty());

    assert!(world.db.lock().accept_friend(2, "Alice").unwrap().is_some());
    alice
        .send(C_VISIT_NEW_SECTION {
            MapId: 1,
            GuardId: 24,
            SectionId: 183_001,
        })
        .await;
    alice.receive_next::<S_VISIT_NEW_SECTION>().await;
    for (state, place) in [(1, [1, 24, 183_001]), (2, [0; 3]), (0, [1, 24, 183_001])] {
        alice.send(show(state)).await;
        let news = boris.receive_next::<S_CHANGE_FRIEND_STATE>().await;
        assert_eq!(news.State, state);
        send_empty(&mut boris, opcode::C_UPDATE_FRIEND_INFO).await;
        let seen = boris.receive_next::<S_UPDATE_FRIEND_INFO>().await;
        let seen = &seen.Friends[0];
        assert_eq!((seen.Id, seen.Status), (news.Id, state));
        assert_eq!([seen.WorldId, seen.GuardId, seen.SectionId], place);
    }

    // States that do not exist change nothing, and a flood stays with its author.
    tokio::time::sleep(Duration::from_secs(60)).await;
    for state in [-1, 4, i32::MAX] {
        alice.send(show(state)).await;
    }
    for number in 0..60 {
        alice.send(show(number % 2)).await;
    }
    ping_through(&mut alice).await;
    let heard = all::<S_CHANGE_FRIEND_STATE>(&boris.frames_so_far().await);
    assert!((1..=5).contains(&heard.len()), "{}", heard.len());
    assert!(heard.iter().all(|news| (0..2).contains(&news.State)));
    send_empty(&mut boris, opcode::C_UPDATE_FRIEND_INFO).await;
    let seen = boris.receive_next::<S_UPDATE_FRIEND_INFO>().await;
    assert_eq!(
        seen.Friends[0].Status, 1,
        "the last one counts all the same"
    );
    drop((alice, boris));
    world.end().await;
}

/// The client reads both numbers of a blocked player, then level and class.
#[test]
fn a_row_of_the_block_list_carries_the_server() {
    let row = BlockedUserEntry {
        Id: 7,
        Level: 65,
        Class: 3,
        ..Default::default()
    };
    let list = S_USER_BLOCK_LIST {
        BlockList: vec![row],
    };
    let bytes = list.encode().unwrap();
    let first = usize::from(u16::from_le_bytes([bytes[6], bytes[7]]));
    let numbers = [8, 12, 16, 20].map(|at| i32_at(&bytes, first + at));
    assert_eq!(numbers, [7, 2800, 65, 3]);
}

fn codes(frames: &[Vec<u8>], wanted: u16) -> usize {
    let codes = frames.iter().map(|frame| field_u16(frame, 2).unwrap());
    codes.filter(|&code| code == wanted).count()
}

/// More than anybody can write today, as a database may hold it: 130 blocked players with long
/// notes, and 100 friends who say much about themselves.
#[tokio::test]
async fn lists_that_are_too_long_for_a_packet_keep_nobody_out() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    for number in 0..100 {
        let friend = C_CREATE_USER {
            Name: format!("Friend{number}"),
            ..Default::default()
        };
        let account = format!("friend{number}");
        assert!(db.lock().create(&account, &friend).unwrap());
    }
    let crabs = "🦀".repeat(256);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch("BEGIN").unwrap();
    for number in 0..130 {
        let block = "INSERT INTO character_blocked_users(id, character_id, blocked_name)
                     VALUES (?1, 1, 'Nobody' || ?1)";
        sql.execute(block, [number + 1]).unwrap();
        let memo = "INSERT INTO character_blocked_user_memos VALUES (?1, ?2)";
        sql.execute(memo, (number + 1, &crabs)).unwrap();
    }
    for number in 0..100 {
        let friend = "INSERT INTO character_friends(character_id, friend_name)
                      VALUES (1, 'Friend' || ?1)";
        sql.execute(friend, [number]).unwrap();
    }
    sql.execute(
        "INSERT INTO character_introductions SELECT id, ?1 FROM characters",
        [&crabs],
    )
    .unwrap();
    sql.execute_batch("COMMIT").unwrap();

    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // One more than anybody can block now, and somebody who does not exist.
    let block = |name: &str| C_BLOCK_USER {
        Name: name.into(),
        ServerId: 2800,
    };
    let blocked = &alice.blocked.BlockList;
    assert_eq!(blocked.len(), 130);
    assert_eq!(blocked[0].MyNote, "🦀".repeat(10));
    alice.send(block("Boris")).await;
    told(&mut alice, "SMT_BANLIST_MAX_USER").await;
    alice.send(block("Nowhere")).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message_id("SMT_FRIEND_NOT_EXIST_USER"));
    alice
        .send(C_REMOVE_BLOCKED_USER {
            PlayerId: 1,
            ServerId: 2800,
        })
        .await;
    let removed = alice.receive_next::<S_REMOVE_BLOCKED_USER>().await;
    assert_eq!((removed.Id, removed.ServerId), (1, 2800));

    alice
        .write(frame(opcode::C_UPDATE_FRIEND_INFO, &[]).unwrap())
        .await;
    let list = alice.receive_next::<S_FRIEND_LIST>().await;
    assert_eq!(list.Friends.len(), 100);
    assert_eq!(list.Friends[99].TheirNote, "🦀".repeat(10));
    // What can be written today is not cut.
    sql.execute("UPDATE character_introductions SET text=''", [])
        .unwrap();
    alice
        .send(C_CHANGE_MY_PROFILE {
            Text: crabs.clone(),
        })
        .await;
    let own = alice.receive_next::<S_RESULT_CHANGE_MY_PROFILE>().await;
    assert_eq!(own.Text, "🦀".repeat(100));
    drop(alice);
    server.await.unwrap();
}

/// Others have only so much room for what one player sends.
#[tokio::test]
async fn a_flood_of_lines_pings_and_introductions_is_held_back() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.send(ask("Boris", "")).await;
    boris.receive_next::<S_FRIEND_LIST>().await;
    boris
        .send(C_ACCEPT_FRIEND {
            Name: "Alice".into(),
        })
        .await;
    boris.receive_next::<S_FRIEND_LIST>().await;
    alice.frames_so_far().await;
    boris.frames_so_far().await;
    for _ in 0..60 {
        alice
            .send(C_SHARE_USER_PING {
                Place: "1@2@0,0,0".into(),
                Unk: 0,
                Kind: 156,
            })
            .await;
        alice.send(C_CHANGE_MY_PROFILE { Text: "x".into() }).await;
        alice
            .send(C_CHAT {
                Channel: 1,
                Message: "<FONT>x</FONT>".into(),
            })
            .await;
    }
    let own = alice.frames_so_far().await;
    // Every change is stored and answered.
    assert_eq!(codes(&own, S_RESULT_CHANGE_MY_PROFILE::OPCODE), 60);
    let heard = boris.frames_so_far().await;
    let pings = codes(&heard, S_SHARE_USER_PING::OPCODE);
    let news = codes(&heard, S_CHANGE_FRIEND_PROFILE::OPCODE);
    let lines = codes(&heard, S_CHAT::OPCODE);
    assert!((5..=20).contains(&pings), "{pings}");
    assert!((3..=6).contains(&news), "{news}");
    assert!((20..=50).contains(&lines), "{lines}");
    drop((alice, boris));
    server.await.unwrap();
}
