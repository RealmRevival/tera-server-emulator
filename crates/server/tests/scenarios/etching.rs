// SPDX-License-Identifier: AGPL-3.0-only
//! Etchings: an item use with a piece of gear as its target.

use super::{merchant::ping_past, *};

/// Body armor etchings of the client: 6,200 HP for good, and 1,300 HP for a time.
const LASTING: u32 = 20801;
const SHORT: u32 = 6343;
/// An etching whose effect nobody knows.
const UNKNOWN: u32 = 299_050;
const ARMOR: u32 = 299_051;
const LOW_ARMOR: u32 = 299_052;
const RING: u32 = 299_053;
/// Its options are still to be chosen.
const ENIGMATIC: u32 = 299_054;

/// Alice wears armor (100) and has another one (101), low armor (102), a ring (103), unidentified
/// armor (104) and etchings in the bag (105 to 107).
async fn world(
    temp: &Path,
    connections: usize,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let path = temp.join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,{ARMOR},14,3,1),(101,1,{ARMOR},0,0,1),(102,1,{LOW_ARMOR},0,1,1),
                    (103,1,{RING},0,2,1),(104,1,{ENIGMATIC},0,3,1),(105,1,{LASTING},0,4,5),
                    (106,1,{SHORT},0,5,5),(107,1,{UNKNOWN},0,6,1),(200,2,{ARMOR},0,0,1);
             INSERT INTO item_traits(instance,unidentified) VALUES (104,2);"
        ))
        .unwrap();
    let file = |name: &str, text: &str| std::fs::write(temp.join(name), text).unwrap();
    file(
        "item_metadata.json",
        r#"{"equipment":{},"cooldowns":{},
            "categories":{"299051":"bodymail","299052":"bodymail","299053":"ring",
                "299054":"bodymail"},"unidentified":{"299054":2},
            "option_pools":{"299054":[1]},
            "max_stacks":{"20801":10,"6343":10},"etchings":{"20801":3,"6343":3,"299050":3},
            "wearers":{"20801":[0,0,0,60],"6343":[0,0,0,60],"299051":[0,0,0,60],
                "299052":[0,0,0,59],"299053":[0,0,0,65],"299054":[0,0,0,60]}}"#,
    );
    file(
        "passivity_pools.json",
        r#"[{"Id":1,"Passivities":[4010002,4010240]}]"#,
    );
    file(
        "passivities.json",
        r#"[{"Id":4010240,"Type":1,"Method":2,"Value":6200.0,"Condition":0},
            {"Id":4010002,"Type":1,"Method":2,"Value":1300.0,"Condition":0,"LastsS":3}]"#,
    );
    // The armor is worn at level 60.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET level=60", [])
        .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, connections).await;
    (db, address, server)
}

fn etch(item: u32, gear: u64) -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item,
        Target: gear,
        ..Default::default()
    }
}

async fn told(client: &mut TestClient, message: &str) {
    let text = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(text, tera_protocol::sysmsg::format(message, &[]));
}

async fn tooltip(client: &mut TestClient, id: u64) -> S_SHOW_ITEM_TOOLTIP {
    client
        .send(C_SHOW_ITEM_TOOLTIP_EX {
            Name: "Alice".into(),
            Type: 20,
            DbId: id,
            ..Default::default()
        })
        .await;
    client.receive_next().await
}

fn left(db: &Database, item: u32) -> u64 {
    db.lock().amount_in_bag(1, item).unwrap()
}

#[tokio::test]
async fn an_etching_works_on_worn_gear_and_outlasts_a_logout() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(temp.path(), 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    async fn hp(client: &mut TestClient) -> i64 {
        client.receive_next::<S_PLAYER_STAT_UPDATE>().await.MaxHp
    }
    // The one in the bag first: it changes nothing about the character.
    alice.send(etch(LASTING, 101)).await;
    let done = alice.receive_next::<S_ENCHANT_SCROLL_RESULT>().await;
    assert_eq!((done.Success, done.DbId, done.ItemId), (true, 101, ARMOR));
    let shown = tooltip(&mut alice, 101).await;
    assert_eq!((shown.Etching1, shown.EtchingSecRemaining1), (4010240, 0));
    assert_eq!((shown.Etching2, shown.Etching5), (0, 0));

    // On worn armor, first for a time, then for good: the newer one replaces the older.
    alice.send(etch(SHORT, 100)).await;
    let short = hp(&mut alice).await;
    alice.receive_next::<S_ENCHANT_SCROLL_RESULT>().await;
    let shown = tooltip(&mut alice, 100).await;
    assert_eq!(shown.Etching1, 4010002);
    assert!((1..=3).contains(&shown.EtchingSecRemaining1));
    alice.send(etch(LASTING, 100)).await;
    let lasting = hp(&mut alice).await;
    assert_eq!(lasting - short, 6_200 - 1_300);
    alice.receive_next::<S_ENCHANT_SCROLL_RESULT>().await;

    // For a time again: its end takes it off by itself.
    alice.send(etch(SHORT, 100)).await;
    assert_eq!(hp(&mut alice).await, short);
    alice.receive_next::<S_ENCHANT_SCROLL_RESULT>().await;
    let plain = hp(&mut alice).await;
    assert_eq!(short - plain, 1_300);
    assert_eq!(tooltip(&mut alice, 100).await.Etching1, 0);

    alice.send(etch(LASTING, 100)).await;
    assert_eq!(hp(&mut alice).await, plain + 6_200);
    alice.receive_next::<S_ENCHANT_SCROLL_RESULT>().await;
    assert_eq!((left(&db, LASTING), left(&db, SHORT)), (2, 3));
    drop(alice);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let shown = tooltip(&mut alice, 100).await;
    assert_eq!(shown.Etching1, 4010240);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn an_etching_that_does_not_fit_is_not_used_up() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(temp.path(), 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    for (gear, message) in [
        (102, "SMT_CANNOT_USE_ENCHANTSCROLL_EQUIP_LEVEL"),
        (103, "SMT_CANNOT_USE_ENCHANTSCROLL"),
        (104, "SMT_CANNOT_USE_ENCHANTSCROLL_EQUIP_UNIDENTIFY"),
    ] {
        alice.send(etch(LASTING, gear)).await;
        told(&mut alice, message).await;
    }
    // Somebody else's armor, nothing at all, and an instance of another item.
    for gear in [200, 0, u64::MAX, 9_999] {
        alice.send(etch(LASTING, gear)).await;
    }
    let mut other = etch(LASTING, 101);
    other.DbId = 106;
    alice.send(other).await;
    ping_past(&mut alice).await;
    // Armor in a mail that is being written.
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 8,
            ..Default::default()
        })
        .await;
    let mail = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice
        .send(C_SET_SEND_PARCEL_TYPE {
            ContractId: mail,
            Type: 1,
        })
        .await;
    alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await;
    alice
        .send(C_SET_SEND_PARCEL_ITEM {
            ContractId: mail,
            DbId: 101,
            ItemId: ARMOR,
            Amount: 1,
        })
        .await;
    assert!(alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await.Success);
    alice.send(etch(LASTING, 101)).await;
    told(&mut alice, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    alice.send(etch(UNKNOWN, 100)).await;
    ping_past(&mut alice).await;
    assert_eq!((left(&db, LASTING), left(&db, UNKNOWN)), (5, 1));
    for id in [100, 101, 102, 103, 104] {
        let item = db.lock().item(1, id).unwrap().unwrap();
        assert_eq!(item.state.etching, None, "{id}");
    }
    drop(alice);
    server.await.unwrap();
}
