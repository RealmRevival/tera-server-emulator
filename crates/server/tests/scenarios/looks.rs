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
                "500":"style_body","501":"style_body","502":"style_body","503":"style_head","510":"weapon"},
                "wearers":{"501":[8,0,0,0],"502":[0,1,1,0],"503":[0,1,1,0]},
                "looks":{"vouchers":{"16":"Name","301":"Race","302":"Gender","303":"Appearance"},
                    "coupons":{
                        "401":{"part":"Hair","drawn":true,"may_refuse":true,"styles":[[[0,0],[{"id":0},{"id":30}]]]},
                        "402":{"part":"Hair","styles":[[[0,0],[{"id":25,"hair_tone":253},{"id":26}]]]},
                        "403":{"part":"HairTone","styles":[[[0,1],[{"id":3}]]]}},
                    "characters":[[0,0,0],[0,1,0],[3,1,0],[4,0,0],[4,1,0]],
                    "faces":[
                        [[0,0],{"skins":[0,1],"hairs":[0,1],"hair_tones":[0],"faces":{"0":[[0],[0]]}}],
                        [[0,1],{"skins":[0,1],"hairs":[0,1],"hair_tones":[0],"faces":{"0":[[0],[0]]}}],
                        [[3,1],{"skins":[0,1],"hairs":[0,1,2],"hair_tones":[0],"faces":{"0":[[0],[0]]}}]],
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

const RACE: u32 = 301;
const GENDER: u32 = 302;
const APPEARANCE: u32 = 303;

/// The answer of the screen that makes characters.
fn body(race: i32, gender: i32, hair: u8) -> C_COMMIT_CHANGE_USER_APPEARANCE {
    C_COMMIT_CHANGE_USER_APPEARANCE {
        Details: vec![7; 32],
        Shape: vec![9; 64],
        Gender: gender,
        Race: race,
        Class: 0,
        Appearance: [101, 1, 0, 0, hair, 0, 2, 0],
        ..Default::default()
    }
}

/// Uses a voucher and waits for the screen.
async fn screen(client: &mut TestClient, item: u32) -> S_START_CHANGE_USER_APPEARANCE {
    client.send(voucher(item)).await;
    let countdown = client
        .receive_next::<S_PREPARE_CHANGE_USER_APPEARANCE>()
        .await;
    assert_eq!(countdown.Seconds, 10);
    client
        .receive_next::<S_START_CHANGE_USER_APPEARANCE>()
        .await
}

/// Sends what the player decided. The character comes back to the world.
async fn decide(client: &mut TestClient, decision: impl Packet) -> (bool, S_LOGIN) {
    client.send(decision).await;
    let end = client.receive_next::<S_END_CHANGE_USER_APPEARANCE>().await;
    assert!(!end.Restart);
    let login = client.receive_next::<S_LOGIN>().await;
    client.receive_next::<S_LOAD_TOPO>().await;
    arrive(client).await;
    client.frames_so_far().await;
    (end.Changed, login)
}

#[tokio::test]
async fn a_new_race_takes_off_what_it_cannot_wear_and_the_others_see_it() {
    let world = setup()
        .items(&[
            (301, 1, RACE, 0, 7, 1),
            (500, 1, COSTUME, 14, 16, 1),
            (502, 1, 502, 14, 17, 1),
            (503, 1, 503, 14, 14, 1),
        ])
        .file(
            "class_skills.json",
            r#"{"-1":[{"SkillId":900,"RequiredLevel":1,"IsActive":true,"Race":0,"Gender":-1,"AutoLearn":false},
                      {"SkillId":901,"RequiredLevel":1,"IsActive":true,"Race":0,"Gender":-1,"AutoLearn":false},
                      {"SkillId":901,"RequiredLevel":1,"IsActive":true,"Race":3,"Gender":-1,"AutoLearn":false}]}"#,
        )
        .sql(
            "INSERT INTO character_learned_skills(character_id,skill_id) VALUES (1,900),(1,901),(1,77);
             INSERT INTO inventory_sizes(owner,container,slots) VALUES (1,0,9);",
        )
        .host(2)
        .await;
    let db = world.db.clone();
    // One slot is free.
    for slot in [1, 2, 3, 4, 5, 6] {
        let filling = format!(
            "INSERT INTO inventory_items(character_id,item_id,container,slot) VALUES (1,510,0,{slot})"
        );
        world.sql.execute_batch(&filling).unwrap();
    }
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let start = screen(&mut alice, RACE).await;
    assert_eq!(
        (start.Kind, start.PlayerId, start.Race, start.Gender),
        (1, 1, 0, 0)
    );
    // The others see the character go, and nothing is used up yet.
    boris.receive_next::<S_DESPAWN_USER>().await;
    assert!(bag(&db, 1).contains(&(RACE, 1)));
    let (changed, login) = decide(&mut alice, body(3, 1, 2)).await;
    assert!(changed);
    assert_eq!(
        (login.Details.clone(), login.Shape.clone()),
        (vec![7; 32], vec![9; 64])
    );
    assert_eq!(login.Appearance, [101, 1, 0, 0, 2, 0, 2, 0]);
    loop {
        let met = boris.receive_next::<S_SPAWN_USER>().await;
        if met.PlayerId == 1 {
            assert_eq!(met.TemplateId, login.TemplateId);
            assert_eq!(
                (met.StyleWeapon, met.StyleBody, met.StyleHead),
                (COSTUME, 0, 0)
            );
            break;
        }
    }
    let card = db.lock().character_card(1).unwrap().unwrap();
    assert_eq!((card.race, card.gender), (3, 1));
    let bag = bag(&db, 1);
    assert!(!bag.contains(&(RACE, 1)));
    // The voucher left a second free slot.
    assert!(bag.contains(&(503, 1)) && bag.contains(&(502, 1)));
    assert_eq!(db.lock().learned_skills(1).unwrap(), [77, 901]);
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn forged_and_foreign_bodies_change_nothing_and_cost_nothing() {
    let world = setup()
        .bag(
            1,
            &[
                (301, RACE, 1, 1),
                (302, GENDER, 2, 1),
                (303, APPEARANCE, 3, 1),
            ],
        )
        .host(1)
        .await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let before = db.lock().list("first").unwrap().remove(0);
    let short = C_COMMIT_CHANGE_USER_APPEARANCE {
        Details: vec![7; 31],
        ..body(0, 0, 1)
    };
    let long = C_COMMIT_CHANGE_USER_APPEARANCE {
        Shape: vec![7; 9_000],
        ..body(0, 0, 1)
    };
    let other_class = C_COMMIT_CHANGE_USER_APPEARANCE {
        Class: 1,
        ..body(0, 0, 1)
    };
    for (item, forged) in [
        (APPEARANCE, short),
        (APPEARANCE, long),
        (APPEARANCE, other_class),
        (APPEARANCE, body(0, 0, 200)),
        (APPEARANCE, body(0, 1, 1)),
        (GENDER, body(3, 1, 1)),
        (RACE, body(1, 1, 1)),
        (RACE, body(99, 0, 1)),
    ] {
        screen(&mut alice, item).await;
        let (changed, _) = decide(&mut alice, forged).await;
        assert!(!changed, "{item}");
    }
    screen(&mut alice, GENDER).await;
    let refused = C_CANCEL_CHANGE_USER_APPEARANCE { Kind: 2 };
    assert!(!decide(&mut alice, refused).await.0);
    // A decision without a screen is nothing.
    let frames = ask(&mut alice, body(0, 0, 1)).await;
    assert!(all::<S_END_CHANGE_USER_APPEARANCE>(&frames).is_empty());
    let after = db.lock().list("first").unwrap().remove(0);
    let looks = |entry: &LobbyEntry| {
        (
            entry.Race,
            entry.Gender,
            entry.Appearance,
            entry.Details.clone(),
        )
    };
    assert_eq!(looks(&after), looks(&before));
    assert_eq!(bag(&db, 1).len(), 4);
    // The countdown can be stopped.
    alice.send(voucher(APPEARANCE)).await;
    alice
        .receive_next::<S_PREPARE_CHANGE_USER_APPEARANCE>()
        .await;
    alice.send(C_CANCEL_PREPARE_CHANGE_USER_APPEARANCE {}).await;
    alice
        .receive_next::<S_CANCEL_PREPARE_CHANGE_USER_APPEARANCE>()
        .await;
    tokio::time::sleep(Duration::from_secs(15)).await;
    let frames = alice.frames_so_far().await;
    assert!(all::<S_START_CHANGE_USER_APPEARANCE>(&frames).is_empty());
    // And the right one works.
    screen(&mut alice, GENDER).await;
    assert!(decide(&mut alice, body(0, 1, 1)).await.0);
    assert!(!bag(&db, 1).contains(&(GENDER, 1)));
    drop(alice);
    world.end().await;
}

/// The client goes away in the middle, or a second one takes the character.
#[tokio::test]
async fn a_lost_connection_leaves_the_character_as_it_was() {
    let world = setup().bag(1, &[(303, APPEARANCE, 3, 1)]).host(3).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    screen(&mut alice, APPEARANCE).await;
    drop(alice);
    let mut alice = world.alice().await;
    assert!(bag(&db, 1).contains(&(APPEARANCE, 1)));
    screen(&mut alice, APPEARANCE).await;
    // While the first client shows the screen, the second plays the character.
    let second = world.alice().await;
    alice.send(body(0, 0, 1)).await;
    let end = alice.receive_next::<S_END_CHANGE_USER_APPEARANCE>().await;
    assert!(!end.Changed);
    assert!(bag(&db, 1).contains(&(APPEARANCE, 1)));
    drop((alice, second));
    world.end().await;
}

const MAGIC_HAIR: u32 = 401;
const JEWEL_HAIR: u32 = 402;
const TINT_FOR_WOMEN: u32 = 403;

fn choose(window: &S_CHANGE_LOOKS_PREMIUM_START, style: Option<i32>) -> C_CHANGE_LOOKS_PREMIUM_TRY {
    let choices = style.into_iter().map(|id| StyleChoice { Id: id });
    C_CHANGE_LOOKS_PREMIUM_TRY {
        Choices: choices.collect(),
        ContractId: window.ContractId,
    }
}

async fn hairdresser(client: &mut TestClient, coupon: u32) -> S_CHANGE_LOOKS_PREMIUM_START {
    let frames = ask(client, voucher(coupon)).await;
    let window = all::<S_CHANGE_LOOKS_PREMIUM_START>(&frames).remove(0);
    assert_eq!(window.Item, coupon as i32);
    window
}

fn hair(world: &World) -> [u8; 2] {
    let entry = world.db.lock().list("first").unwrap().remove(0);
    [entry.Appearance[4], entry.Appearance[5]]
}

#[tokio::test]
async fn hair_coupons_give_their_styles_and_some_let_the_player_go_back() {
    let world = setup()
        .bag(
            1,
            &[
                (401, MAGIC_HAIR, 1, 2),
                (402, JEWEL_HAIR, 2, 1),
                (403, TINT_FOR_WOMEN, 3, 1),
            ],
        )
        .host(3)
        .await;
    let db = world.db.clone();
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    // One for women does nothing for a man.
    let frames = ask(&mut alice, voucher(TINT_FOR_WOMEN)).await;
    assert!(says(&frames, "SMT_CANNOT_USE_CHANGE_GENDER_ITEM"));

    let window = hairdresser(&mut alice, JEWEL_HAIR).await;
    boris.frames_so_far().await;
    let foreign = S_CHANGE_LOOKS_PREMIUM_START {
        ContractId: window.ContractId + 1,
        ..window.clone()
    };
    for forged in [
        choose(&window, Some(7)),
        choose(&window, None),
        choose(&foreign, Some(25)),
    ] {
        let frames = ask(&mut alice, forged).await;
        assert!(all::<S_CHANGE_LOOKS_PREMIUM_RESULT>(&frames).is_empty());
    }
    assert!(bag(&db, 1).contains(&(JEWEL_HAIR, 1)));
    let frames = ask(&mut alice, choose(&window, Some(25))).await;
    assert_eq!(all::<S_CHANGE_LOOKS_PREMIUM_RESULT>(&frames)[0].Choice, 25);
    assert_eq!(hair(&world), [25, 253]);
    assert!(!bag(&db, 1).contains(&(JEWEL_HAIR, 1)));
    let seen = all::<S_USER_CHANGE_FACE_CUSTOM>(&boris.frames_so_far().await).remove(0);
    assert_eq!((seen.GameId, seen.Appearance[4]), (player_game_id(1), 25));

    // Drawn, but only worn after a yes. The coupon is gone either way.
    let window = hairdresser(&mut alice, MAGIC_HAIR).await;
    let frames = ask(&mut alice, choose(&window, None)).await;
    let drawn = all::<S_CHANGE_LOOKS_PREMIUM_RESULT>(&frames)[0].Choice;
    assert!([0, 30].contains(&drawn));
    assert_eq!(hair(&world), [25, 253]);
    assert!(bag(&db, 1).contains(&(MAGIC_HAIR, 1)));
    // A second draw with the same coupon is none.
    let frames = ask(&mut alice, choose(&window, None)).await;
    assert!(all::<S_CHANGE_LOOKS_PREMIUM_RESULT>(&frames).is_empty());
    let close = C_CANCEL_CONTRACT {
        Type: 92,
        Id: window.ContractId,
    };
    ask(&mut alice, close).await;
    let yes = |window: &S_CHANGE_LOOKS_PREMIUM_START| C_COMMIT_FACE_BONE_DATA {
        Details: Vec::new(),
        ContractId: window.ContractId,
    };
    ask(&mut alice, yes(&window)).await;
    assert_eq!(hair(&world), [25, 253], "closed");

    let window = hairdresser(&mut alice, MAGIC_HAIR).await;
    ask(&mut alice, yes(&window)).await;
    assert_eq!(hair(&world), [25, 253], "nothing was tried on");
    let frames = ask(&mut alice, choose(&window, None)).await;
    let drawn = all::<S_CHANGE_LOOKS_PREMIUM_RESULT>(&frames)[0].Choice as u8;
    ask(&mut alice, yes(&window)).await;
    assert_eq!(hair(&world), [drawn, 253]);
    assert_eq!(bag(&db, 1), [(NAME, 1), (TINT_FOR_WOMEN, 1)]);
    // Who comes later sees it too.
    drop(boris);
    let mut boris = world.boris().await;
    loop {
        let met = boris.receive_next::<S_SPAWN_USER>().await;
        if met.PlayerId == 1 {
            assert_eq!(met.Appearance[4], drawn);
            break;
        }
    }
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn a_fitted_hat_sits_the_same_for_everybody_and_after_a_login() {
    const HAT: u32 = 520;
    let world = setup()
        .items(&[(520, 1, HAT, 14, 14, 1), (521, 1, HAT, 0, 7, 1)])
        .host(4)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let request = C_REQUEST_CONTRACT {
        Type: 91,
        ..Default::default()
    };
    let window = all::<S_REQUEST_CONTRACT>(&ask(&mut alice, request).await).remove(0);
    let price = C_REQUEST_ACCESSORY_COST_INFO {
        ContractId: window.Id,
        DbId: 520,
    };
    let price = all::<S_RESPONSE_ACCESSORY_COST_INFO>(&ask(&mut alice, price).await).remove(0);
    assert_eq!((price.Item, price.Amount), (0, 0));
    let fit = |item: u64, scale: f32| C_COMMIT_ACCESSORY_TRANSFORM {
        ContractId: window.Id,
        DbId: item,
        Fit: StyleTransform {
            Scale: scale,
            TransZ: 1.3,
            DebugX: 900.0,
            ..Default::default()
        },
    };
    let saved = |frames: &[Vec<u8>]| {
        let answers = all::<S_COMMIT_ACCESSORY_TRANSFORM_RESULT>(frames);
        answers
            .iter()
            .map(|answer| answer.Success)
            .collect::<Vec<_>>()
    };
    // Not in the bag, and not as large as a house.
    assert_eq!(saved(&ask(&mut alice, fit(521, 0.5)).await), [false]);
    assert_eq!(saved(&ask(&mut alice, fit(520, 50.0)).await), [false]);
    boris.frames_so_far().await;
    assert_eq!(saved(&ask(&mut alice, fit(520, 0.5)).await), [true]);
    let seen = all::<S_ITEM_TRANSFORM_DATA>(&boris.frames_so_far().await).remove(0);
    assert_eq!((seen.GameId, seen.Item), (player_game_id(1), HAT as i32));
    assert_eq!(
        (seen.Fit.Scale, seen.Fit.TransZ, seen.Fit.DebugX),
        (0.5, 1.3, 0.0)
    );
    drop(alice);
    let mut alice = world.alice().await;
    let own = alice.receive_next::<S_ITEM_TRANSFORM_DATA>().await;
    assert_eq!((own.Item, own.Fit.Scale), (HAT as i32, 0.5));
    drop(boris);
    let mut boris = world.boris().await;
    loop {
        let met = boris.receive_next::<S_SPAWN_USER>().await;
        if met.PlayerId == 1 {
            assert_eq!(met.StyleHeadTransform.Scale, 0.5);
            assert!(met.UsedStyleHeadTransform);
            break;
        }
    }
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn the_free_store_gives_the_vouchers_and_they_work() {
    let product = |id: u32| {
        format!(
            r#"{{"TemplateId":{id},"Name":"Voucher","ShopCategory":"Consumables","RawCategory":"service","Source":"Emulator","Price":0,"Amount":1}}"#
        )
    };
    let products = [NAME, 301, 302].map(product).join(",");
    let world = setup()
        .sql("DELETE FROM inventory_items")
        .file("shop_items.json", format!("[{products}]"))
        .host(1)
        .await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    alice
        .write(frame(opcode::C_SHOW_AWESOMIUMWEB_SHOP, &[]).unwrap())
        .await;
    let contract = alice.receive::<S_REQUEST_CONTRACT>().await.Id;
    for item in [NAME, 301, 302] {
        let purchase = C_BUY_INGAMESTORE_TCATPRODUCT {
            ContractId: contract,
            ProductId: item as i32,
            Quantity: 1,
        };
        ask(&mut alice, purchase).await;
    }
    let mut got = bag(&db, 1);
    got.sort_unstable();
    assert_eq!(got, [(NAME, 1), (301, 1), (302, 1)]);
    ask(&mut alice, voucher(NAME)).await;
    take_name(&mut alice, "Selene").await;
    assert_eq!(screen(&mut alice, RACE).await.Kind, 1);
    assert_eq!(bag(&db, 1).len(), 2);
    drop(alice);
    world.end().await;
}

/// Uses the voucher again and confirms a name in the window that is open already.
async fn refused(client: &mut TestClient, message: &str) {
    for frames in [
        ask(client, rename("Selene")).await,
        ask(client, voucher(NAME)).await,
    ] {
        assert!(says(&frames, message), "{message}");
        assert!(!renamed(&frames));
    }
}

#[tokio::test]
async fn nobody_takes_a_new_name_during_a_trade() {
    let world = setup().host(2).await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    ask(&mut alice, voucher(NAME)).await;
    alice.send(trades::ask("Boris")).await;
    let id = boris.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    let kind = trades::TRADE;
    refused(&mut alice, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    boris.send(C_ACCEPT_CONTRACT { Type: kind, Id: id }).await;
    alice.receive_next::<S_TRADE_BOX>().await;
    refused(&mut alice, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    ask(&mut boris, C_CANCEL_CONTRACT { Type: kind, Id: id }).await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    take_name(&mut alice, "Selene").await;
    drop((alice, boris));
    world.end().await;
}

/// The board of the match shows the names of both teams.
#[tokio::test]
async fn nobody_takes_a_new_name_in_a_battleground() {
    let world = battlegrounds::setup()
        .file(
            "item_metadata.json",
            r#"{"equipment":{},"categories":{"16":"service"},"cooldowns":{},"looks":{"vouchers":{"16":"Name"}}}"#,
        )
        .bag(1, &[(100, NAME, 0, 1)])
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let opened = |frames: &[Vec<u8>]| all::<S_OPEN_CHANGE_CHARACTER_NAME_POPUP>(frames).len();
    assert_eq!(opened(&ask(&mut alice, voucher(NAME)).await), 1);
    // The match has opened, and Alice has not gone there yet.
    battlegrounds::wait_together(&mut alice, &mut boris).await;
    alice.receive_next::<S_BATTLE_FIELD_ENTRANCE_INFO>().await;
    refused(&mut alice, "SMT_CHANGENAME_IMPOSSIBLE_2").await;
    alice.send(C_ENTER_BATTLE_FIELD {}).await;
    battlegrounds::travels(&mut alice).await;
    battlegrounds::enter(&mut boris, battlegrounds::ALONE).await;
    alice.frames_so_far().await;
    // The way there has closed the window, and no other one opens.
    let frames = ask(&mut alice, voucher(NAME)).await;
    assert!(says(&frames, "SMT_CHANGENAME_IMPOSSIBLE_2"));
    assert_eq!(opened(&frames), 0);
    assert!(!renamed(&ask(&mut alice, rename("Selene")).await));
    alice.send(C_LEAVE_PARTY {}).await;
    battlegrounds::travels(&mut alice).await;
    alice.frames_so_far().await;
    assert_eq!(opened(&ask(&mut alice, voucher(NAME)).await), 1);
    take_name(&mut alice, "Selene").await;
    drop((alice, boris));
    world.end().await;
}

/// Three extra pockets, and what lies in the bag of [`setup`] is in the first.
const POCKETS: &str = "INSERT INTO bag_pockets(owner,pocket) VALUES (1,1),(1,2),(1,3);
     UPDATE inventory_items SET container=101 WHERE character_id=1 AND container=0;";

#[tokio::test]
async fn vouchers_coupons_and_dyes_work_out_of_the_extra_pockets() {
    let world = setup()
        .sql(POCKETS)
        .items(&[
            (201, 1, RED, 107, 3, 1),
            (402, 1, JEWEL_HAIR, 108, 0, 1),
            (500, 1, COSTUME, 108, 7, 1),
        ])
        .host(1)
        .await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    ask(&mut alice, voucher(RED)).await;
    let frames = ask(&mut alice, piece(500)).await;
    assert_eq!(window(&frames), (500, RED as i32, 0, -1));
    assert_eq!(dyed(&dye(&mut alice, 17).await), [true]);
    let costume = db.lock().item(1, 500).unwrap().unwrap();
    assert_eq!(costume.state.dye.unwrap().colour, 17);
    assert_eq!(costume.position.slot, 7);

    let window = hairdresser(&mut alice, JEWEL_HAIR).await;
    ask(&mut alice, choose(&window, Some(25))).await;
    assert_eq!(hair(&world), [25, 253]);

    let frames = ask(&mut alice, voucher(NAME)).await;
    assert!(!says(&frames, "SMT_CANT_USE_ITEM_NOW"));
    take_name(&mut alice, "Selene").await;
    // Only the costume is left.
    let left = db.lock().bag_items(1).unwrap();
    assert_eq!(
        left.iter().map(|item| item.db_id).collect::<Vec<_>>(),
        [500]
    );
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn gear_a_new_race_cannot_wear_goes_into_a_pocket_before_the_mail() {
    let filling: Vec<_> = (0..40)
        .map(|slot| (600 + i64::from(slot), 1, SWORD, 0, slot, 1))
        .collect();
    let world = setup()
        .sql(POCKETS)
        .items(&[
            (301, 1, RACE, 107, 0, 1),
            (502, 1, 502, 14, 17, 1),
            (503, 1, 503, 14, 14, 1),
        ])
        .items(&filling)
        .host(1)
        .await;
    let mut alice = world.alice().await;
    screen(&mut alice, RACE).await;
    assert!(decide(&mut alice, body(3, 1, 2)).await.0);
    let places = [503, 502].map(|id| {
        let at = world.db.lock().item(1, id).unwrap().unwrap().position;
        (at.container.bag_number(), at.slot)
    });
    // The voucher for the name has the first slot.
    assert_eq!(places, [(Some(1), 1), (Some(1), 2)]);
    assert_eq!(world.db.lock().bag_items(1).unwrap().len(), 43);
    drop(alice);
    world.end().await;
}
