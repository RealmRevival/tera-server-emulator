// SPDX-License-Identifier: AGPL-3.0-only
//! Adventures of partners.
use super::*;
use tera_database::Companion;

const TICKET: u32 = 207_499;
const ORE: u32 = 98_666;
const SCROLL: u32 = 98_667;
const SWORD: u32 = 30_000;
/// Four partners of Alice, a pet of hers, and a partner of another character on her account.
const RUMI: u64 = 1;
const COCO: u64 = 2;
const LOO: u64 = 3;
const KUN: u64 = 4;
const PET: u64 = 5;
const OTHER: u64 = 6;
const FOREIGN: u64 = 7;
/// Areas: eight hours, one for level 5 and above, and a closed one.
const WOODS: i32 = 1;
const PEAK: i32 = 2;
const CLOSED: i32 = 3;
const HOURS: i64 = 28_800;

fn setup() -> Setup {
    let kind = |id: i32, partner: bool| {
        let (npc, energy, grade) = if partner {
            (85_000, 300, 1)
        } else {
            (84_000, 100, 0)
        };
        format!(
            r#"{{"Id":{id},"Partner":{partner},"Npc":{{"HuntingZoneId":1023,"TemplateId":{npc}}},
                "MaxEnergy":{energy},"MaxLevel":10,"Grade":{grade},"Name":"N{id}"}}"#
        )
    };
    let area = |id: i32, energy: i32, least: i32, closed: bool| {
        format!(
            r#"{{"Id":{id},"Energy":{energy},"Closed":{closed},"Runs":[{{"Grade":1,"LeastLevel":{least},
                "MostLevel":10,"Seconds":{HOURS},"Reward":100,"GreatReward":101}}]}}"#
        )
    };
    let bag = format!(
        r#"[1.0,[{{"Item":{ORE},"Min":120,"Max":160}},{{"Item":{SCROLL},"Min":30,"Max":40}}]]"#
    );
    let companions = format!(
        r#"{{"Storage":10,"Templates":[{},{},{},{},{}],"Adventures":{{
            "Areas":[{},{},{}],
            "Rewards":{{"100":[{{"Chance":1.0,"Grade":2,"Bags":[{bag}]}}],
                "101":[{{"Chance":1.0,"Grade":4,"Bags":[{bag}]}}]}},
            "Tickets":[{{"Item":{TICKET},"Seconds":14400}}]}}}}"#,
        kind(1001, true),
        kind(1004, true),
        kind(1007, true),
        kind(1010, true),
        kind(84, false),
        area(WOODS, 210, 1, false),
        area(PEAK, 90, 5, false),
        area(CLOSED, 90, 1, true),
    );
    Setup::new()
        .file(
            "item_metadata.json",
            format!(
                r#"{{"equipment":{{}},"cooldowns":{{}},"categories":{{}},
                    "max_stacks":{{"{TICKET}":1000,"{ORE}":1000,"{SCROLL}":1000}}}}"#
            ),
        )
        .file("companions.json", companions)
        .file(
            "npcs.tsv",
            "header\n\
             1023\t84000\t840\t1\t10\t1\t0\tLuna\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t60\t110\t[]\n\
             1023\t85000\t850\t1\t10\t1\t0\tRumi\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t180\t280\t[]\n",
        )
        .bag(1, &[(100, TICKET, 0, 5)])
        .sql(&format!(
            "INSERT INTO owned_companions(id,character_id,template,energy) VALUES
             ({RUMI},1,1001,300),({COCO},1,1004,300),({LOO},1,1007,300),({KUN},1,1010,300),
             ({PET},1,84,100),({FOREIGN},2,1001,300);"
        ))
}

fn leave(companion: u64, area: i32) -> C_REQUEST_SERVANT_LEAVING_FOR_ADVENTURE {
    C_REQUEST_SERVANT_LEAVING_FOR_ADVENTURE {
        CompanionId: companion,
        Area: area,
    }
}

fn fetch(companion: u64) -> C_REQUEST_RECEIVE_SERVANT_ADVENTURE_REWARD {
    C_REQUEST_RECEIVE_SERVANT_ADVENTURE_REWARD {
        CompanionId: companion,
    }
}

async fn send(client: &mut TestClient, companion: u64, area: i32) -> (bool, i32, Vec<Vec<u8>>) {
    let frames = ask(client, leave(companion, area)).await;
    let answer = all::<S_RESPONSE_SERVANT_LEAVING_FOR_ADVENTURE>(&frames).remove(0);
    assert_eq!((answer.CompanionId, answer.Area), (companion, area));
    (answer.Error == 0, answer.Count, frames)
}

async fn away(client: &mut TestClient) -> S_RESPONSE_SERVANT_ADVENTURE_LIST {
    let request = C_REQUEST_SERVANT_ADVENTURE_LIST { Login: 1 };
    all::<S_RESPONSE_SERVANT_ADVENTURE_LIST>(&ask(client, request).await).remove(0)
}

fn known(db: &Database, id: u64) -> Companion {
    let mut all = db.lock().companions(1, 0).unwrap().into_iter();
    all.find(|one| one.id == id as i64).unwrap()
}

#[tokio::test]
async fn a_partner_goes_and_brings_items_even_while_its_owner_is_offline() {
    let world = setup().host(2).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let request = C_REQUEST_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID {
        Area: WOODS,
        ServantId: 1001,
        CompanionId: RUMI,
    };
    let frames = ask(&mut alice, request).await;
    let time = all::<S_RESPONSE_SERVANT_ADVENTURE_END_TIME_BY_FIELD_ID>(&frames).remove(0);
    assert_eq!((time.CompanionId, time.Seconds), (RUMI, HOURS));

    for (companion, area, refusal) in [
        (PET, WOODS, "SMT_CANNOT_ADVENTURE_START"),
        (RUMI, 99, "SMT_CANNOT_ADVENTURE_START"),
        (RUMI, PEAK, "SMT_CANNOT_ADVENTURE_START"),
        (RUMI, CLOSED, "SMT_CANNOT_ADVENTURE_HIDEFIELD"),
    ] {
        let (gone, count, frames) = send(&mut alice, companion, area).await;
        assert!(!gone && count == 0 && says(&frames, refusal), "{refusal}");
    }
    let (gone, ..) = send(&mut alice, FOREIGN, WOODS).await;
    assert!(!gone);
    let call = C_REQUEST_SPAWN_SERVANT {
        ServantId: 1001,
        CompanionId: RUMI,
    };
    ask(&mut alice, call.clone()).await;
    let (gone, _, frames) = send(&mut alice, RUMI, WOODS).await;
    assert!(
        !gone
            && says(
                &frames,
                "SMT_CANNOT_ADVENTURE_BECAUSE_SELECT_PARTNER_SPAWNED"
            )
    );
    ask(&mut alice, C_REQUEST_DESPAWN_SERVANT::default()).await;

    // Two clicks at once send it once, and take its strength once.
    alice.send(leave(RUMI, WOODS)).await;
    let frames = ask(&mut alice, leave(RUMI, WOODS)).await;
    let answers = all::<S_RESPONSE_SERVANT_LEAVING_FOR_ADVENTURE>(&frames);
    let answers = answers.iter().map(|one| (one.Error == 0, one.Count));
    assert_eq!(answers.collect::<Vec<_>>(), [(true, 1), (false, 1)]);
    assert_eq!(known(&db, RUMI).energy, 90);
    let listed = away(&mut alice).await;
    assert_eq!((listed.MostOfCharacter, listed.MostOfAccount), (-1, 3));
    assert_eq!(
        (listed.Count, listed.Adventures.len(), listed.Login),
        (1, 1, 1)
    );
    assert_eq!(listed.Adventures[0].Area, WOODS);

    // Whoever is away does nothing else, and is not let go.
    let refusal = "SMT_CANNOT_TARGET_ADVENTURING_SERVANT";
    let frames = ask(&mut alice, call.clone()).await;
    assert!(says(&frames, refusal) && all::<S_REQUEST_SPAWN_SERVANT>(&frames).is_empty());
    let farewell = C_DELETE_SERVANT { CompanionId: RUMI };
    assert!(says(&ask(&mut alice, farewell).await, refusal));
    let promote = C_REQUEST_SERVANT_LEVEL_UP {
        MaterialId: RUMI,
        CompanionId: COCO,
    };
    assert!(says(&ask(&mut alice, promote).await, refusal));
    let frames = ask(&mut alice, fetch(RUMI)).await;
    assert!(says(&frames, "SMT_CANNOT_GET_ADVENTURE_REWARD"));
    drop(alice);

    // The time runs on without its owner.
    world
        .sql
        .execute("UPDATE companion_adventures SET ends_at=ends_at-28800", [])
        .unwrap();
    let mut alice = companions::relog(&db, world.address, "first", 1).await;
    assert_eq!(away(&mut alice).await.Adventures[0].Seconds, 0);
    // A full bag loses nothing: the partner waits.
    for slot in 1..120 {
        let sword =
            "INSERT INTO inventory_items(character_id,item_id,container,slot) VALUES (1,?1,0,?2)";
        world.sql.execute(sword, [SWORD, slot]).unwrap();
    }
    let frames = ask(&mut alice, fetch(RUMI)).await;
    assert!(says(&frames, "SMT_INVEN_FULL"));
    assert_eq!(away(&mut alice).await.Count, 1);
    world
        .sql
        .execute("DELETE FROM inventory_items WHERE item_id=?1", [SWORD])
        .unwrap();
    alice.send(fetch(RUMI)).await;
    let frames = ask(&mut alice, fetch(RUMI)).await;
    let answers = all::<S_RESPONSE_RECEIVE_SERVANT_ADVENTURE_REWARD>(&frames);
    let mut done = answers.iter().filter(|answer| answer.Error == 0);
    let done = done.next().unwrap();
    assert_eq!((done.Area, done.Count, done.Items.len()), (WOODS, 0, 2));
    assert!([2, 4].contains(&done.Grade) && (120..=160).contains(&done.Items[0].Amount));
    let held = |item: u32| {
        let held = bag(&db, 1).into_iter().filter(|held| held.0 == item);
        held.map(|held| held.1 as i32).sum::<i32>()
    };
    assert_eq!(
        (held(ORE), held(SCROLL)),
        (done.Items[0].Amount, done.Items[1].Amount)
    );
    assert!(!all::<S_REQUEST_SPAWN_SERVANT>(&ask(&mut alice, call).await).is_empty());
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn an_account_has_three_partners_away_at_most() {
    let world = setup()
        .sql(&format!(
            "INSERT INTO characters (id,account_name,name,race,gender,class,appearance,details,shape,created_at_unix)
             SELECT 9,account_name,'Carla',race,gender,class,appearance,details,shape,created_at_unix FROM characters WHERE id=1;
             INSERT INTO owned_companions(id,character_id,template,energy) VALUES ({OTHER},9,1001,300);
             INSERT INTO companion_adventures VALUES ({OTHER},{WOODS},9999999999,1);"
        ))
        .host(1)
        .await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let listed = away(&mut alice).await;
    assert_eq!((listed.Count, listed.Adventures.len()), (1, 0));
    assert_eq!(send(&mut alice, RUMI, WOODS).await.1, 2);
    assert_eq!(send(&mut alice, COCO, WOODS).await.1, 3);
    let (gone, count, frames) = send(&mut alice, LOO, WOODS).await;
    assert!(!gone && count == 3 && says(&frames, "SMT_CANNOT_ADVENTURE_START"));

    // Called back, it brings nothing, and the strength is gone.
    let back = C_REQUEST_SERVANT_CANCEL_ADVENTURE { CompanionId: COCO };
    let frames = ask(&mut alice, back.clone()).await;
    let answer = all::<S_RESPONSE_SERVANT_CANCEL_ADVENTURE>(&frames).remove(0);
    assert_eq!((answer.Error, answer.Count), (0, 2));
    let frames = ask(&mut alice, back).await;
    assert_ne!(
        all::<S_RESPONSE_SERVANT_CANCEL_ADVENTURE>(&frames)[0].Error,
        0
    );
    // Not somebody else's, on the same account or on another one.
    for id in [OTHER, FOREIGN] {
        let frames = ask(
            &mut alice,
            C_REQUEST_SERVANT_CANCEL_ADVENTURE { CompanionId: id },
        )
        .await;
        assert_ne!(
            all::<S_RESPONSE_SERVANT_CANCEL_ADVENTURE>(&frames)[0].Error,
            0
        );
    }
    assert_eq!(known(&db, COCO).energy, 90);
    let (gone, _, frames) = send(&mut alice, COCO, WOODS).await;
    assert!(!gone && says(&frames, "SMT_CANNOT_SPAWN_PARTNER_LACK_ENERGY"));
    assert_eq!(send(&mut alice, KUN, WOODS).await.1, 3);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn tickets_shorten_an_adventure_and_none_is_wasted() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    let ticket = |amount, item: u32| C_REQUEST_SERVANT_ADVENTURE_REDUCE_TIME {
        CompanionId: RUMI,
        Item: item as i32,
        Amount: amount,
    };
    let shortened =
        |frames: &[Vec<u8>]| all::<S_RESPONSE_SERVANT_ADVENTURE_REDUCE_TIME>(frames).remove(0);
    // Nobody is away yet.
    let frames = ask(&mut alice, ticket(1, TICKET)).await;
    assert_ne!(shortened(&frames).Error, 0);
    assert!(send(&mut alice, RUMI, WOODS).await.0);
    for request in [ticket(0, TICKET), ticket(-1, TICKET), ticket(1, ORE)] {
        assert_ne!(shortened(&ask(&mut alice, request).await).Error, 0);
    }
    assert_eq!(bag(&db, 1), [(TICKET, 5)]);
    let half = shortened(&ask(&mut alice, ticket(1, TICKET)).await);
    assert_eq!((half.Error, half.Amount), (0, 1));
    assert!((HOURS / 2 - 60..=HOURS / 2).contains(&half.Seconds));
    // Four more are offered, and one is enough.
    let rest = shortened(&ask(&mut alice, ticket(4, TICKET)).await);
    assert_eq!((rest.Error, rest.Amount, rest.Seconds), (0, 1, 0));
    assert_eq!(bag(&db, 1), [(TICKET, 3)]);
    assert_ne!(
        shortened(&ask(&mut alice, ticket(1, TICKET)).await).Error,
        0
    );
    let frames = ask(&mut alice, fetch(RUMI)).await;
    let brought = all::<S_RESPONSE_RECEIVE_SERVANT_ADVENTURE_REWARD>(&frames).remove(0);
    assert_eq!((brought.Error, brought.Items.len()), (0, 2));
    drop(alice);
    world.end().await;
}
