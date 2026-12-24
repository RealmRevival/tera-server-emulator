// SPDX-License-Identifier: AGPL-3.0-only
//! Vouchers that change a character.
use super::*;

const NAME: u32 = 16;

/// A world whose vouchers lie in the bag of Alice.
fn setup() -> Setup {
    Setup::new()
        .file(
            "item_metadata.json",
            r#"{"equipment":{},"cooldowns":{},"categories":{"16":"service"},
                "looks":{"vouchers":{"16":"Name"}}}"#,
        )
        .bag(1, &[(100, NAME, 0, 1)])
}

fn voucher(item: u32) -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item,
        ..Default::default()
    }
}

fn wish(name: &str) -> C_REQUEST_USABLE_CHARACTER_NAME {
    C_REQUEST_USABLE_CHARACTER_NAME { Name: name.into() }
}

fn rename(name: &str) -> C_REQUEST_CHANGE_CHARACTER_NAME {
    C_REQUEST_CHANGE_CHARACTER_NAME { Name: name.into() }
}

/// What the client is told about a name: 0 free, 1 taken, 2 forbidden.
fn verdicts(frames: &[Vec<u8>]) -> Vec<i32> {
    let verdicts = all::<S_RESULT_USABLE_CHARACTER_NAME>(frames);
    verdicts.iter().map(|verdict| verdict.Result).collect()
}

fn renamed(frames: &[Vec<u8>]) -> bool {
    let answers = all::<S_RESULT_CHANGE_CHARACTER_NAME>(frames);
    answers.iter().any(|answer| answer.Success)
}

/// Asks for `name` and gets it. The test client calls itself by its name to see the last frame.
async fn take_name(client: &mut TestClient, name: &str) -> Vec<Vec<u8>> {
    client.send(rename(name)).await;
    client.name = name.into();
    let frames = client.frames_so_far().await;
    assert!(renamed(&frames), "{name}");
    frames
}

fn names(world: &World, query: &str) -> Vec<String> {
    let mut rows = world.sql.prepare(query).unwrap();
    let rows = rows.query_map([], |row| row.get(0)).unwrap();
    rows.map(Result::unwrap).collect()
}

#[tokio::test]
async fn a_new_name_stands_everywhere_the_old_one_stood() {
    let world = setup()
        .sql(
            "INSERT INTO character_friends(character_id,friend_name) VALUES (1,'Boris'),(2,'Alice');
             INSERT INTO character_blocked_users(character_id,blocked_name) VALUES (2,'Alice');
             INSERT INTO guilds(id,name,name_key,leader_id,founded) VALUES (9,'Owls','owls',2,0);
             INSERT INTO guild_ranks(guild_id,id,name) VALUES (9,1,'Master'),(9,2,'Recruit');
             INSERT INTO guild_members(character_id,guild_id,rank_id) VALUES (2,9,1),(1,9,2);
             INSERT INTO character_parcels
                 (id,character_id,recipient,sender_id,sender,sender_lists,title,body,sent_at) VALUES
                 (1,2,'Boris',1,'Alice',1,'Hello','',unixepoch()),
                 (2,1,'Alice',2,'Boris',1,'Hello','',unixepoch()),
                 (3,1,'Alice',1,'Trade Broker',0,'Returned','',unixepoch());
             INSERT INTO broker_offers
                 (seller,seller_name,instance,item_id,amount,enchant,price,registered_at)
                 VALUES (1,'Alice',900,5,1,0,10,unixepoch());
             INSERT INTO broker_history
                 VALUES (1,1,'Alice',901,5,1,0,0,0,10,unixepoch());",
        )
        .host(3)
        .await;
    let db = world.db.clone();
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);

    // Without the window nothing happens.
    let early = ask(&mut alice, wish("Selene")).await;
    assert!(verdicts(&early).is_empty());
    assert!(!renamed(&ask(&mut alice, rename("Selene")).await));
    let frames = ask(&mut alice, voucher(NAME)).await;
    assert_eq!(all::<S_OPEN_CHANGE_CHARACTER_NAME_POPUP>(&frames).len(), 1);
    // Taken in any case of the letters, and names the client would not send.
    assert_eq!(verdicts(&ask(&mut alice, wish("bORIS")).await), [1]);
    for forged in ["", "A", "Two Words", "<b>Bold", "Sel\u{200b}ene", "Аlice"] {
        assert_eq!(verdicts(&ask(&mut alice, wish(forged)).await), [2]);
        assert_eq!(verdicts(&ask(&mut alice, rename(forged)).await), [2]);
    }
    assert_eq!(verdicts(&ask(&mut alice, wish("Selene")).await), [0]);
    assert_eq!(bag(&db, 1), [(NAME, 1)]);
    boris.frames_so_far().await;

    take_name(&mut alice, "Selene").await;
    assert!(bag(&db, 1).is_empty());
    // Who stands near reads it over the head, friends and guild in their windows.
    let seen = boris.frames_so_far().await;
    let overhead = all::<S_USER_CHANGE_NAME>(&seen);
    assert_eq!(overhead.len(), 1);
    assert_eq!(overhead[0].Name, "Selene");
    assert_eq!(overhead[0].GameId, player_game_id(1));
    assert_eq!(all::<S_FRIEND_LIST>(&seen)[0].Friends[0].Name, "Selene");
    assert_eq!(
        all::<S_USER_BLOCK_LIST>(&seen)[0].BlockList[0].Name,
        "Selene"
    );
    assert_eq!(all::<S_UPDATE_GUILD_MEMBER>(&seen)[0].Name, "Selene");
    // A second change needs a second voucher.
    assert!(!renamed(&ask(&mut alice, rename("Luna")).await));

    for (query, expected) in [
        (
            "SELECT name FROM characters ORDER BY id",
            vec!["Selene", "Boris"],
        ),
        (
            "SELECT friend_name FROM character_friends ORDER BY character_id",
            vec!["Boris", "Selene"],
        ),
        (
            "SELECT blocked_name FROM character_blocked_users",
            vec!["Selene"],
        ),
        (
            "SELECT sender||'>'||recipient FROM character_parcels ORDER BY id",
            vec!["Selene>Boris", "Boris>Selene", "Trade Broker>Selene"],
        ),
        ("SELECT seller_name FROM broker_offers", vec!["Selene"]),
        ("SELECT seller_name FROM broker_history", vec!["Selene"]),
    ] {
        assert_eq!(names(&world, query), expected, "{query}");
    }
    // Who comes later meets the new name, and whispers go there.
    drop(boris);
    let mut boris = world.boris().await;
    loop {
        let met = boris.receive_next::<S_SPAWN_USER>().await;
        if met.PlayerId == 1 {
            assert_eq!(met.Name, "Selene");
            break;
        }
    }
    drop((alice, boris));
    world.end().await;
}

/// Boris takes the name between the question of Alice and her confirmation.
#[tokio::test]
async fn a_name_taken_in_the_last_moment_costs_nothing() {
    let world = setup().bag(2, &[(200, NAME, 0, 1)]).host(2).await;
    let db = world.db.clone();
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    ask(&mut alice, voucher(NAME)).await;
    let own = C_USE_ITEM {
        OwnerId: player_game_id(2),
        ..voucher(NAME)
    };
    ask(&mut boris, own).await;
    assert_eq!(verdicts(&ask(&mut alice, wish("Selene")).await), [0]);
    take_name(&mut boris, "selene").await;
    let frames = ask(&mut alice, rename("Selene")).await;
    assert_eq!(verdicts(&frames), [1]);
    assert!(!renamed(&frames));
    assert_eq!(bag(&db, 1), [(NAME, 1)]);
    // Two clicks on another one change it once; the name Boris had is free now.
    alice.send(rename("Boris")).await;
    let frames = take_name(&mut alice, "Boris").await;
    let changed = all::<S_RESULT_CHANGE_CHARACTER_NAME>(&frames);
    assert_eq!(changed.len(), 1);
    drop((alice, boris));
    let both = names(&world, "SELECT name FROM characters ORDER BY id");
    assert_eq!(both, ["Boris", "selene"]);
    world.end().await;
}

#[tokio::test]
async fn nobody_changes_the_name_in_a_party_or_without_the_voucher() {
    let world = setup().host(2).await;
    let db = world.db.clone();
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    ask(&mut alice, voucher(NAME)).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    alice.frames_so_far().await;
    let frames = ask(&mut alice, rename("Selene")).await;
    assert!(says(&frames, "SMT_CHANGENAME_IMPOSSIBLE_1"));
    let frames = ask(&mut alice, voucher(NAME)).await;
    assert!(says(&frames, "SMT_CHANGENAME_IMPOSSIBLE_1"));
    send_empty(&mut alice, opcode::C_LEAVE_PARTY).await;
    alice.frames_so_far().await;
    // The voucher goes while the window is open.
    world
        .sql
        .execute("DELETE FROM inventory_items", [])
        .unwrap();
    let frames = ask(&mut alice, rename("Selene")).await;
    assert!(says(&frames, "SMT_CANT_USE_ITEM_NOW"));
    assert_eq!(db.lock().character_name(1).unwrap().unwrap(), "Alice");
    drop((alice, boris));
    world.end().await;
}
