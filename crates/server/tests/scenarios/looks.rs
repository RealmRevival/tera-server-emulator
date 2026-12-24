// SPDX-License-Identifier: AGPL-3.0-only
//! Vouchers that change a character.
use super::*;

const NAME: u32 = 16;

const RED: u32 = 201;
const LASTING: u32 = 206;
const MYSTERY: u32 = 208;
/// A costume for everybody, one for berserkers, and a sword that takes no dye.
const COSTUME: u32 = 500;
const BERSERKER: u32 = 501;
const SWORD: u32 = 510;

/// A world whose vouchers lie in the bag of Alice.
fn setup() -> Setup {
    Setup::new()
        .file(
            "item_metadata.json",
            r#"{"equipment":{},"cooldowns":{},"categories":{"16":"service",
                "500":"style_body","501":"style_body","510":"weapon"},
                "wearers":{"501":[8,0,0,0]},
                "looks":{"vouchers":{"16":"Name"},
                    "dyes":{"201":100,"206":600,"208":800},
                    "dyeable":[500,501],
                    "dye_lists":{
                        "100":{"choice":"Select","colours":[17,34],"hours":1},
                        "600":{"choice":"Free","colours":[]},
                        "800":{"choice":"Random","colours":[],"hours":1}}}}"#,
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

fn piece(id: u64) -> C_ITEM_COLORING_ADD_ITEM {
    C_ITEM_COLORING_ADD_ITEM { DbId: id }
}

/// Chooses a colour as the client does: the choice and the order to dye in one go.
async fn dye(client: &mut TestClient, colour: u32) -> Vec<Vec<u8>> {
    let choice = C_ITEM_COLORING_SET_COLOR { Colour: colour };
    client.send(choice).await;
    ask(client, C_REQUEST_ITEM_COLORING_VALUE {}).await
}

fn dyed(frames: &[Vec<u8>]) -> Vec<bool> {
    let answers = all::<S_RESULT_ITEM_COLORING>(frames);
    answers.iter().map(|answer| answer.Success).collect()
}

/// What the dye window shows last: piece, dye, colour and the seconds it stays.
fn window(frames: &[Vec<u8>]) -> (u64, i32, u32, i32) {
    let shown = all::<S_ITEM_COLORING_BAG>(frames).pop().unwrap();
    (shown.DbId, shown.Dye, shown.Colour, shown.SecondsLeft)
}

fn wardrobe() -> Setup {
    setup().bag(
        1,
        &[
            (201, RED, 1, 3),
            (206, LASTING, 2, 1),
            (208, MYSTERY, 3, 1),
            (500, COSTUME, 4, 1),
            (501, BERSERKER, 5, 1),
            (510, SWORD, 6, 1),
        ],
    )
}

#[tokio::test]
async fn a_dyed_costume_shows_its_colour_to_everybody_until_it_fades() {
    let world = wardrobe()
        .sql("UPDATE inventory_items SET container=14, slot=17 WHERE db_id=500")
        .host(3)
        .await;
    let db = world.db.clone();
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);

    let frames = ask(&mut alice, voucher(RED)).await;
    assert_eq!(all::<S_REQUEST_CONTRACT>(&frames)[0].Type, 43);
    assert_eq!(window(&frames), (0, RED as i32, 0, -1));
    // Neither what takes no dye, nor what is for another class or belongs to somebody else.
    for other in [510, 501, 999] {
        let frames = ask(&mut alice, piece(other)).await;
        assert!(says(&frames, "SMT_CANNOT_REGISTER_ITEM"), "{other}");
    }
    assert_eq!(dyed(&dye(&mut alice, 17).await), [false], "nothing to dye");
    let frames = ask(&mut alice, piece(500)).await;
    assert_eq!(window(&frames), (500, RED as i32, 0, -1));
    boris.frames_so_far().await;

    // A colour that is not on the list becomes the one closest to it.
    let frames = dye(&mut alice, 35).await;
    assert_eq!(dyed(&frames), [true]);
    assert_eq!(window(&frames), (500, RED as i32, 34, 3_600));
    assert!(says(&frames, "SMT_CHANGE_COLOR_PROGRESS_SUCCESS"));
    let worn = all::<S_ITEMLIST>(&frames);
    let worn = worn.iter().flat_map(|list| &list.Items);
    let worn = worn.into_iter().find(|item| item.DbId == 500).unwrap();
    assert_eq!((worn.Dye, worn.DyeSecRemaining), (34, 3_600));
    assert_eq!(worn.DyeExpiryDate - worn.DyeDate, 3_600);
    let seen = all::<S_USER_EXTERNAL_CHANGE>(&boris.frames_so_far().await);
    assert_eq!(seen.last().unwrap().StyleBodyDye, 34);
    let count = |item: u32| {
        let bag = bag(&db, 1).into_iter();
        bag.filter(|row| row.0 == item)
            .map(|row| row.1)
            .sum::<u32>()
    };
    assert_eq!(count(RED), 2);
    // The same colour costs nothing.
    let frames = dye(&mut alice, 34).await;
    assert!(says(&frames, "SMT_CAN_NOT_CHANGE_SAME_COLOR"));
    assert_eq!(count(RED), 2);

    // Who logs in meets the colour, and so does the player.
    drop(boris);
    let mut boris = world.boris().await;
    loop {
        let met = boris.receive_next::<S_SPAWN_USER>().await;
        if met.PlayerId == 1 {
            assert_eq!((met.StyleBody, met.StyleBodyDye), (COSTUME, 34));
            break;
        }
    }
    let entry = db.lock().list("first").unwrap().remove(0);
    assert_eq!(entry.CostumeDye, 34);
    boris.frames_so_far().await;
    tokio::time::sleep(Duration::from_secs(3_615)).await;
    let frames = alice.frames_so_far().await;
    assert!(says(&frames, "SMT_CHANGE_COLOR_END_LIFETIME"));
    let seen = all::<S_USER_EXTERNAL_CHANGE>(&boris.frames_so_far().await);
    assert_eq!(seen.last().unwrap().StyleBodyDye, 0);
    assert_eq!(db.lock().list("first").unwrap().remove(0).CostumeDye, 0);
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn a_lasting_dye_gives_way_to_no_short_one_and_the_server_draws_a_random_colour() {
    let world = wardrobe().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let colour = |db: &Database| db.lock().item(1, 500).unwrap().unwrap().state.dye;
    ask(&mut alice, voucher(MYSTERY)).await;
    ask(&mut alice, piece(500)).await;
    let frames = dye(&mut alice, 1).await;
    assert_eq!(dyed(&frames), [true]);
    let drawn = colour(&db).unwrap().colour;
    assert!(drawn != 1 && drawn.to_le_bytes()[..3].iter().all(|&part| part >= 25));
    // It was the only one, so the window is empty but for the costume.
    assert_eq!(window(&frames).1, 0);
    assert_eq!(dyed(&dye(&mut alice, 2).await), [false]);

    let change = |dye: u32| C_CHANGE_ITEM_COLORING_POTION { Dye: dye as i32 };
    assert!(all::<S_ITEM_COLORING_BAG>(&ask(&mut alice, change(MYSTERY)).await).is_empty());
    assert_eq!(
        window(&ask(&mut alice, change(LASTING)).await).1,
        LASTING as i32
    );
    // Any colour but none, for good.
    assert_eq!(dyed(&dye(&mut alice, 0).await), [false]);
    let frames = dye(&mut alice, 0x1234_5678).await;
    assert_eq!(window(&frames), (500, 0, 0x1234_5678, -1));
    ask(&mut alice, change(RED)).await;
    let frames = dye(&mut alice, 17).await;
    let refusal = "SMT_ITEM_COLORING_MSGBOX_CANNOT_EXECUTE_MESSAGE";
    assert!(says(&frames, refusal));
    assert!(bag(&db, 1).contains(&(RED, 3)));

    // A closed window dyes nothing.
    let open = all::<S_REQUEST_CONTRACT>(&ask(&mut alice, voucher(RED)).await).remove(0);
    let close = C_CANCEL_CONTRACT {
        Type: 43,
        Id: open.Id,
    };
    assert_eq!(
        all::<S_CANCEL_CONTRACT>(&ask(&mut alice, close).await)[0].Id,
        open.Id
    );
    assert!(dyed(&dye(&mut alice, 17).await).is_empty());
    drop(alice);
    world.end().await;
}

/// Others meet the clothes of now on the next map, not those of the login.
#[tokio::test]
async fn clothes_put_on_in_the_world_go_along_to_the_next_map() {
    let world = wardrobe().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    ask(&mut alice, voucher(RED)).await;
    ask(&mut alice, piece(500)).await;
    dye(&mut alice, 17).await;
    ask(&mut alice, wear(4, 17)).await;
    boris.frames_so_far().await;
    alice.unstuck().await;
    arrive(&mut alice).await;
    alice.frames_so_far().await;
    let seen = all::<S_SPAWN_USER>(&boris.frames_so_far().await);
    let met = seen.iter().rfind(|met| met.PlayerId == 1).unwrap();
    assert_eq!((met.StyleBody, met.StyleBodyDye), (COSTUME, 17));
    drop((alice, boris));
    world.end().await;
}
