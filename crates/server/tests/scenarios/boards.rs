// SPDX-License-Identifier: AGPL-3.0-only
//! Notice boards. The one of Highwatch (183:1049, number 11) stands beside Alice and Boris.
use super::*;

const BOARD: i32 = 11;

async fn world(connections: usize) -> World {
    Setup::new()
        .file(
            "npcs.tsv",
            "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
             183\t1049\t100\t1\t5000\t1.0\t1\tBoard\n",
        )
        .file(
            "spawns.tsv",
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
             5\t183\t1049\t16290.0\t1253.0\t-4410.0\n",
        )
        .host(connections)
        .await
}

async fn open(client: &mut TestClient) {
    let npc = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    client.send(C_NPC_CONTACT { GameId: npc }).await;
    let menu = client.receive_next::<S_DIALOG>().await;
    let named = |entry: &&DialogButtonEntry| entry.Text == "Mjusu Kraal Wall of Wordcraft";
    let button = menu.Buttons.iter().find(named).unwrap().Index;
    client
        .send(C_DIALOG {
            Id: menu.Id,
            Index: button,
            ..Default::default()
        })
        .await;
    assert_eq!(client.receive_next::<S_OPEN_BOARD>().await.Board, BOARD);
}

async fn messages(client: &mut TestClient) -> Vec<(String, String)> {
    client.send(C_BOARD_ITEM_LIST { Board: BOARD }).await;
    let list = client.receive_next::<S_BOARD_ITEM_LIST>().await.Messages;
    list.into_iter().map(|it| (it.Name, it.Text)).collect()
}

fn write(text: &str) -> C_WRITE_BOARD {
    C_WRITE_BOARD {
        Text: text.into(),
        Board: BOARD,
    }
}

async fn may_write(client: &mut TestClient) -> bool {
    client.send(C_REQUEST_WRITE_BOARD { Board: BOARD }).await;
    let answer = client.receive_next::<S_REQUEST_WRITE_BOARD_RESULT>().await;
    answer.Allowed
}

fn row(name: &str, text: &str) -> (String, String) {
    (name.into(), text.into())
}

#[tokio::test]
async fn everybody_leaves_one_message_a_day() {
    let world = world(2).await;
    let mut alice = world.alice().await;
    // Without a board in front of it nobody reads or writes.
    let frames = ask(&mut alice, C_BOARD_ITEM_LIST { Board: BOARD }).await;
    assert!(all::<S_BOARD_ITEM_LIST>(&frames).is_empty());
    drop(alice);

    let mut alice = world.alice().await;
    open(&mut alice).await;
    assert!(messages(&mut alice).await.is_empty() && may_write(&mut alice).await);
    let frames = ask(&mut alice, write("<b>Seventy</b>\nat last")).await;
    let list = &all::<S_BOARD_ITEM_LIST>(&frames)[0];
    assert_eq!(list.Messages[0].Text, "bSeventy/b at last");
    assert!(!may_write(&mut alice).await);
    tokio::time::sleep(Duration::from_secs(60)).await;
    let frames = ask(&mut alice, write("again")).await;
    assert!(says(&frames, "SMT_BOARD_INPUT_WARNING_MESSAGE"));

    // The next day.
    let earlier = "UPDATE board_messages SET written_at=written_at-86400";
    world.sql.execute_batch(earlier).unwrap();
    assert!(may_write(&mut alice).await);
    for bad in ["", "<>", &"x".repeat(81)] {
        let frames = ask(&mut alice, write(bad)).await;
        assert!(says(&frames, "SMT_BOARD_WRITE_FAIL"), "{bad:?}");
    }
    tokio::time::sleep(Duration::from_secs(60)).await;
    ask(&mut alice, write("back")).await;
    let known = [row("Alice", "back"), row("Alice", "bSeventy/b at last")];
    assert_eq!(messages(&mut alice).await, known);
    // Another board is not open, and whoever blocks the author reads nothing of it.
    let other = C_BOARD_ITEM_LIST { Board: BOARD - 1 };
    let frames = ask(&mut alice, other).await;
    assert!(all::<S_BOARD_ITEM_LIST>(&frames).is_empty());
    {
        let mut store = world.db.lock();
        assert_eq!(store.board_messages(BOARD, 2).unwrap().len(), 2);
        store.block_user(2, "Alice").unwrap();
        assert!(store.board_messages(BOARD, 2).unwrap().is_empty());
    }
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_full_board_forgets_the_oldest_and_still_fits_into_a_packet() {
    let world = world(1).await;
    {
        let batch = world.sql.unchecked_transaction().unwrap();
        for number in 0..500 {
            batch
                .execute(
                    "INSERT INTO board_messages(board,author,name,text,written_at)
                     VALUES (?1,9000+?2,'Somebody12345678',printf('%080d',?2),0)",
                    [BOARD, number],
                )
                .unwrap();
        }
        batch.commit().unwrap();
    }
    let mut alice = world.alice().await;
    open(&mut alice).await;
    ask(&mut alice, write("newest")).await;
    let shown = messages(&mut alice).await;
    assert_eq!(shown[0], row("Alice", "newest"));
    assert!((200..500).contains(&shown.len()), "{}", shown.len());
    let kept = world.db.lock().board_messages(BOARD, 1).unwrap();
    assert_eq!(kept.len(), 500);
    assert!(kept[499].text.ends_with("01"), "the first one is gone");

    // A flood of requests for the list is answered only in part.
    tokio::time::sleep(Duration::from_secs(60)).await;
    for _ in 0..50 {
        alice.send(C_BOARD_ITEM_LIST { Board: BOARD }).await;
    }
    let lists = all::<S_BOARD_ITEM_LIST>(&alice.frames_so_far().await).len();
    assert!((5..=8).contains(&lists), "{lists}");
    drop(alice);
    world.end().await;
}
