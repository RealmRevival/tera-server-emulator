// SPDX-License-Identifier: AGPL-3.0-only

//! The dressing room sells costumes for Vanguard points.

use super::*;
use tera_database::Container;

const VANGUARD: i32 = 609;
const DRESSING_ROOM: i32 = 77;
const ROBE: u32 = 200_530;
/// Takes a higher grade than anybody has.
const HIGH_RANK: u32 = 200_531;
/// Priced, but not shown in the dressing room.
const HIDDEN: u32 = 200_532;
/// Belongs to an event.
const EVENT: u32 = 200_533;
/// For Lancers only.
const LANCER: u32 = 200_534;
const PRICE: i32 = 1_200;

fn fixture(directory: &Path, points: i32) -> (Database, Arc<RuntimeCatalog>) {
    let db = empty_inventory_fixture(&directory.join("test.db"));
    db.lock().set_reputation(1, VANGUARD, points).unwrap();
    let write = |name: &str, text: &str| std::fs::write(directory.join(name), text).unwrap();
    write(
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},
            "max_stacks":{"200530":1},"lifetimes":{"200530":259200},"event_items":[200533],
            "wearers":{"200534":[2,0,0,1]}}"#,
    );
    write(
        "vanguard.json",
        r#"{"FromLevel":20,"Reputation":609,"ResetWeekday":2,"Limits":[],"WeeklyBonuses":[],
            "PayLetter":{"Sender":"","Title":"","Body":""},
            "BonusLetter":{"Sender":"","Title":"","Body":""},"Requests":[]}"#,
    );
    write(
        "reputations.json",
        r#"[{"Id":609,"Group":3,"Grade":6,"MostPoints":20000,"Goods":{
            "200530":{"Price":1200,"Grade":6,"DressingRoom":true},
            "200531":{"Price":1200,"Grade":7,"DressingRoom":true},
            "200532":{"Price":100,"Grade":6},
            "200533":{"Price":100,"Grade":6,"DressingRoom":true},
            "200534":{"Price":100,"Grade":6,"DressingRoom":true}}}]"#,
    );
    (db, Arc::new(RuntimeCatalog::from_cache(directory).unwrap()))
}

fn state(db: &Database) -> (i32, Vec<u32>) {
    let store = db.lock();
    let items = store.items(1, Container::Inventory).unwrap();
    let points = store.reputations(1).unwrap()[0].1;
    (points, items.iter().map(|row| row.template).collect())
}

fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
    let kind = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == P::OPCODE;
    let packets = frames.iter().filter(kind);
    packets.map(|frame| P::decode(frame).unwrap()).collect()
}

fn says(frames: &[Vec<u8>], name: &str) -> bool {
    let wanted = tera_protocol::sysmsg::format(name, &[]);
    let said = all::<S_SYSTEM_MESSAGE>(frames);
    said.iter().any(|said| said.Message == wanted)
}

async fn buy(alice: &mut TestClient, item: u32) -> Vec<Vec<u8>> {
    alice
        .send(C_STYLE_SHOP_BUY_REPUTATION_ITEM { ItemId: item })
        .await;
    alice.frames_so_far().await
}

fn at(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[tokio::test]
async fn the_dressing_room_sells_costumes_for_vanguard_points() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog) = fixture(temp.path(), 2 * PRICE + 100);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let start = state(&db);

    // Nothing is for sale before it opens.
    let refused = |frames: &[Vec<u8>]| says(frames, "SMT_STYLESHOP_BUY_ERROR");
    assert!(refused(&buy(&mut alice, ROBE).await));
    alice
        .send(C_REQUEST_CONTRACT {
            Type: DRESSING_ROOM,
            ..Default::default()
        })
        .await;
    let frames = alice.frames_so_far().await;
    let contract = &all::<S_REQUEST_CONTRACT>(&frames)[0];
    assert_eq!(contract.Type, DRESSING_ROOM);
    // The offsets the client reads.
    let kind = opcode::S_REQUEST_STYLE_SHOP_MARK_PRODUCTLIST;
    let list = frames
        .iter()
        .find(|frame| field_u16(frame, 2).unwrap() == kind)
        .unwrap();
    let head = [4, 6].map(|offset| field_u16(list, offset).unwrap());
    assert_eq!(head, [3, 8]);
    let next = field_u16(list, 10).unwrap() as usize;
    // 36 bytes and the end of an empty text.
    assert_eq!((next, list.len()), (8 + 38, 8 + 3 * 38));
    assert_eq!(
        (at(list, 8 + 10), at(list, next + 10)),
        (ROBE as i32, HIGH_RANK as i32)
    );
    assert_eq!((at(list, 8 + 31), list[8 + 26]), (2, 0));

    for item in [HIDDEN, EVENT, 98_309, 0, u32::MAX] {
        assert!(refused(&buy(&mut alice, item).await), "{item}");
    }
    let frames = buy(&mut alice, LANCER).await;
    assert!(says(&frames, "SMT_BATTLE_USE_ITEM_DISABLE_CLASS"));
    assert!(says(
        &buy(&mut alice, HIGH_RANK).await,
        "SMT_CANNOT_BUY_REPUTATION_ITEM"
    ));
    assert_eq!(state(&db), start);

    // Each request buys one and pays for it, until the points run out.
    for bought in 1..=2 {
        let frames = buy(&mut alice, ROBE).await;
        assert_eq!(
            all::<S_SUCCESS_STYLE_SHOP_BUY_REPUTATION_ITEM>(&frames).len(),
            1
        );
        let left = 2 * PRICE + 100 - bought * PRICE;
        assert_eq!(all::<S_UPDATE_NPCGUILD>(&frames)[0].Points, left);
        assert_eq!(state(&db), (left, vec![ROBE; bought as usize]));
    }
    let frames = buy(&mut alice, ROBE).await;
    assert!(says(&frames, "SMT_STYLESHOP_REPUTATION_POINT_ERROR"));
    assert!(all::<S_SUCCESS_STYLE_SHOP_BUY_REPUTATION_ITEM>(&frames).is_empty());
    let ends = db.lock().items(1, Container::Inventory).unwrap()[0].ends_at;
    assert!(ends.is_some(), "it is worn for half a year");

    // A full bag takes no points.
    {
        let mut store = db.lock();
        store.set_reputation(1, VANGUARD, 5_000).unwrap();
        let slots = store.container_slots(1, Container::Inventory).unwrap();
        for _ in 2..slots {
            store.exchange(1, &[(299_001, 1)], 0).unwrap().unwrap();
        }
    }
    assert!(says(&buy(&mut alice, ROBE).await, "SMT_INVEN_FULL"));
    assert_eq!(state(&db).0, 5_000);

    alice
        .send(C_CANCEL_CONTRACT {
            Type: DRESSING_ROOM,
            Id: contract.Id,
        })
        .await;
    let ended = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((ended.Type, ended.Id), (DRESSING_ROOM, contract.Id));
    assert!(refused(&buy(&mut alice, ROBE).await));
    assert_eq!(state(&db).0, 5_000);

    drop(alice);
    server.await.unwrap();
}
