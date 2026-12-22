// SPDX-License-Identifier: AGPL-3.0-only
//! Gear that binds to whoever wears it (contract 32), and items bound on pickup.
use super::*;
use tera_database::{Container, Item};
use tera_protocol::sysmsg;

/// Bind when worn: two swords, a ring, a unique ring, one for level 60 and a lance.
const SWORD: u32 = 299201;
const BLADE: u32 = 299202;
const RING: u32 = 299203;
const UNIQUE: u32 = 299204;
const LATER: u32 = 299205;
const LANCE: u32 = 299206;
/// Bound on pickup, and never bound.
const LOOT: u32 = 299207;
const FREE: u32 = 299208;
const POTION: u32 = 299209;

const ITEMS: &str = r#"{"equipment":{},"cooldowns":{},"unique":[299204],
    "categories":{"299201":"dual","299202":"dual","299203":"ring","299204":"ring","299205":"dual",
        "299206":"lance","299207":"dual","299208":"dual","299209":"combat"},
    "wearers":{"299205":[0,0,0,60],"299206":[2,0,0,0]},
    "bound_when_worn":[299201,299202,299203,299204,299205,299206],
    "bind_on_pickup":[299207]}"#;

/// A world with the rows `items` (instance, owner, template, container, slot).
async fn world(
    temp: &tempfile::TempDir,
    items: &[(i64, i32, u32, u32, u32)],
    connections: usize,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    for &(id, owner, item, container, slot) in items {
        sql.execute(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (?1,?2,?3,?4,?5,1)",
            rusqlite::params![id, owner, item, container, slot],
        )
        .unwrap();
    }
    std::fs::write(temp.path().join("item_metadata.json"), ITEMS).unwrap();
    std::fs::write(
        temp.path().join("gameplay.json"),
        r#"{"Storefronts":[{"Name":"Supplies","ZoneId":5,"Position":[16260.0,1253.0,-4410.0],
            "Radius":250.0,"Offers":[{"ItemId":299207,"BuyPrice":10},
                {"ItemId":299201,"SellPrice":40}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, connections).await;
    (db, address, server)
}

/// What the client asks with for the item `id` in bag slot `from`.
fn ask(id: u64, from: i32, to: i32) -> C_REQUEST_CONTRACT {
    let mut data = id.to_le_bytes().to_vec();
    for field in [0, from, to, 0x5EED] {
        data.extend(i32::to_le_bytes(field));
    }
    C_REQUEST_CONTRACT {
        Type: 32,
        Data: data,
        ..Default::default()
    }
}

fn wear(from: u32, to: u32) -> C_MOVE_ITEM {
    C_MOVE_ITEM {
        GameId: player_game_id(1),
        FromSlot: from,
        ToContainer: 14,
        ToSlot: to,
        ..Default::default()
    }
}

fn agree(contract: i32) -> C_BIND_ITEM_EXECUTE {
    C_BIND_ITEM_EXECUTE {
        ContractId: contract,
    }
}

fn text(name: &str) -> String {
    sysmsg::format(name, &[])
}

async fn message(client: &mut TestClient) -> String {
    client.receive_next::<S_SYSTEM_MESSAGE>().await.Message
}

fn item(db: &Database, id: i64) -> Item {
    db.lock().item(1, id).unwrap().unwrap()
}

/// Container, slot and binding of an item of Alice.
fn place(db: &Database, id: i64) -> (u32, u32, bool) {
    let item = item(db, id);
    let position = item.position;
    (position.container as u32, position.slot, item.soulbound)
}

/// Asks, agrees and waits until the contract is closed.
async fn bind(client: &mut TestClient, id: u64, from: i32, to: i32) {
    client.send(ask(id, from, to)).await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    client
        .send(C_BIND_ITEM_BEGIN_PROGRESS {
            ContractId: contract.Id,
        })
        .await;
    client.send(agree(contract.Id)).await;
    assert_eq!(client.receive_next::<S_EQUIP_ITEM>().await.ItemDbId, id);
    let closed = client.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (32, contract.Id));
}

#[tokio::test]
async fn the_clients_own_bytes_wear_and_bind_a_sword() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) =
        world(&temp, &[(0x0102, 1, SWORD, 0, 3), (100, 1, FREE, 14, 1)], 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // Without the question nothing is worn.
    alice.send(wear(3, 1)).await;
    assert_eq!(message(&mut alice).await, text("SMT_CANT_UNBIND_NOT_BOUND"));
    alice
        .send(C_USE_ITEM {
            ItemId: SWORD,
            DbId: 0x0102,
            ..Default::default()
        })
        .await;
    assert_eq!(message(&mut alice).await, text("SMT_CANT_UNBIND_NOT_BOUND"));
    assert_eq!(place(&db, 0x0102), (0, 3, false));

    // The request as the client writes it: stamp, offsets of the empty name and of the 24
    // bytes, their number, type, target and parameter.
    let data = [
        2, 1, 0, 0, 0, 0, 0, 0, // instance
        0, 0, 0, 0, // pocket
        3, 0, 0, 0, // slot
        1, 0, 0, 0, // profile slot
        0xEF, 0xBE, 0xAD, 0xDE, // left unset
    ];
    let mut body = vec![7, 0, 0, 0, 0x11, 0x22, 0x33, 0x44];
    body.extend([34, 0, 36, 0, 24, 0]);
    body.extend([32, 0, 0, 0]);
    body.extend([0; 12]);
    body.extend([0, 0]);
    body.extend(data);
    alice
        .write(frame(opcode::C_REQUEST_CONTRACT, &body).unwrap())
        .await;
    let answer = loop {
        let packet = alice.read().await;
        if field_u16(&packet, 2).unwrap() == opcode::S_REQUEST_CONTRACT {
            break packet;
        }
    };
    // The client reads offset and number of the data at 8 and 10, the type at 28 and the
    // contract at 32, and opens its question only for exactly these 24 bytes.
    let offset = usize::from(field_u16(&answer, 8).unwrap());
    assert_eq!(field_u16(&answer, 10).unwrap(), 24);
    assert_eq!(answer[offset..offset + 24], data);
    assert_eq!(answer[28..32], [32, 0, 0, 0]);
    let contract = i32::from_le_bytes(answer[32..36].try_into().unwrap());
    assert_eq!(place(&db, 0x0102), (0, 3, false), "not yet");

    // Agreed twice at once: worn once.
    alice.send(agree(contract)).await;
    alice.send(agree(contract)).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    let worn = loop {
        let list = alice.receive_next::<S_ITEMLIST>().await;
        if list.Container == 14 {
            break list;
        }
    };
    assert_eq!(
        (worn.Items[0].DbId, worn.Items[0].SoulboundStatus),
        (0x0102, 1)
    );
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    ping(&mut alice).await;
    // What was worn before takes its place in the bag and stays free.
    assert_eq!(place(&db, 0x0102), (14, 1, true));
    assert_eq!(place(&db, 100), (0, 3, false));

    // Bound gear comes off and on again without a question, also after a new login.
    drop(alice);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(wear(3, 1)).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!(place(&db, 0x0102), (0, 3, true));
    alice.send(wear(3, 1)).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!(place(&db, 0x0102), (14, 1, true));
    alice.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    // And no second contract opens for it.
    alice.send(ask(0x0102, 3, 1)).await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    ping(&mut alice).await;
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn refusals_come_before_the_question() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(
        &temp,
        &[
            (100, 1, LATER, 0, 0),
            (101, 1, LANCE, 0, 1),
            (102, 1, UNIQUE, 14, 8),
            (103, 1, UNIQUE, 0, 2),
            (104, 1, FREE, 0, 3),
            (105, 1, POTION, 0, 4),
            (106, 1, SWORD, 100, 0),
            (107, 1, SWORD, 0, 5),
            (108, 1, SWORD, 101, 0),
            (109, 1, FREE, 101, 1),
            (200, 2, SWORD, 0, 0),
        ],
        1,
    )
    .await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    for (id, item, refusal) in [
        (100, LATER, "SMT_BATTLE_WEAR_ITEM_DISABLE_LEVEL"),
        (101, LANCE, "SMT_BATTLE_USE_ITEM_DISABLE_CLASS"),
        (103, UNIQUE, "SMT_ALREADY_EQUIP_UNIQUE_ITEM"),
    ] {
        alice.send(ask(id, 0, 0)).await;
        let refusal = sysmsg::format(refusal, &[("ItemName", &format!("@item:{item}"))]);
        assert_eq!(message(&mut alice).await, refusal);
    }
    // In the extra pocket.
    alice.send(ask(108, 0, 1)).await;
    assert_eq!(
        message(&mut alice).await,
        text("SMT_CANNOT_CONTINUE_CONTRACT")
    );
    // Items that do not bind this way, one in the bank, worn or of somebody else, and none.
    for id in [104, 105, 106, 109, 102, 200, 0, 999, u64::MAX] {
        alice.send(ask(id, 0, 0)).await;
        alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    }
    ping(&mut alice).await;
    // A dead player is asked nothing.
    alice
        .send(C_CHAT {
            Message: "/@killme".into(),
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    alice.send(ask(107, 5, 1)).await;
    assert_eq!(
        message(&mut alice).await,
        text("SMT_CANNOT_CONTINUE_CONTRACT")
    );
    assert_eq!(place(&db, 107), (0, 5, false));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn rings_take_both_slots_and_what_was_worn_unbound_stays_usable() {
    let temp = tempfile::tempdir().unwrap();
    let mut items = vec![
        (100, 1, RING, 0, 0),
        (101, 1, RING, 0, 1),
        (102, 1, RING, 0, 2),
        // Worn before binding existed.
        (103, 1, BLADE, 14, 1),
        (104, 1, UNIQUE, 14, 8),
        (105, 1, SWORD, 0, 3),
    ];
    // The bag is full.
    items.extend((4..72).map(|slot| (200 + i64::from(slot), 1, POTION, 0, slot)));
    let (db, address, server) = world(&temp, &items, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // Unbound gear moves between its slots without a question, and stays unbound.
    alice
        .send(C_MOVE_ITEM {
            FromContainer: 14,
            ..wear(8, 9)
        })
        .await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!(place(&db, 104), (14, 9, false));
    // Without a named slot the free one, then the named one; what was there comes off.
    bind(&mut alice, 100, 0, 0).await;
    assert_eq!(place(&db, 100), (14, 8, true));
    bind(&mut alice, 101, 1, 9).await;
    assert_eq!(place(&db, 101), (14, 9, true));
    assert_eq!(place(&db, 104), (0, 1, false));
    // A worn sword for one that would have to be bound first: slot 0 is free again, so the
    // worn one goes there. With no free slot it stays on.
    alice.send(wear(0, 0)).await;
    {
        let sql = rusqlite::Connection::open(temp.path().join("test.db")).unwrap();
        sql.execute(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
             VALUES (1,?1,0,0,1)",
            [POTION],
        )
        .unwrap();
    }
    alice
        .send(C_MOVE_ITEM {
            FromContainer: 14,
            FromSlot: 1,
            ToContainer: 0,
            ToSlot: 3,
            ..wear(0, 0)
        })
        .await;
    assert_eq!(message(&mut alice).await, text("SMT_INVEN_FULL"));
    assert_eq!(place(&db, 103), (14, 1, false));
    // With the contract the two change places although the bag is full.
    bind(&mut alice, 105, 3, 1).await;
    assert_eq!(place(&db, 105), (14, 1, true));
    assert_eq!(place(&db, 103), (0, 3, false));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_question_without_a_yes_changes_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(
        &temp,
        &[
            (100, 1, SWORD, 0, 0),
            (101, 1, BLADE, 0, 1),
            (102, 1, RING, 0, 2),
        ],
        2,
    )
    .await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let refused = text("SMT_CANNOT_CONTINUE_CONTRACT");
    // Cancelled.
    alice.send(ask(100, 0, 1)).await;
    let first = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice
        .send(C_CANCEL_CONTRACT {
            Type: 32,
            Id: first,
        })
        .await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    alice.send(agree(first)).await;
    // Replaced by the next question: the old number does nothing.
    alice.send(ask(100, 0, 1)).await;
    let second = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice.send(ask(101, 1, 1)).await;
    let third = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice.send(agree(second)).await;
    ping(&mut alice).await;
    // The item was moved within the bag and is still found; another one took its place.
    alice
        .send(C_MOVE_ITEM {
            ToContainer: 0,
            ToSlot: 0,
            ..wear(1, 0)
        })
        .await;
    alice.receive_next::<S_ITEMLIST>().await;
    alice.send(agree(third)).await;
    assert_eq!(alice.receive_next::<S_EQUIP_ITEM>().await.ItemDbId, 101);
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!(place(&db, 101), (14, 1, true));
    assert_eq!(place(&db, 100), (0, 1, false));
    // Thrown away meanwhile.
    alice.send(ask(102, 2, 8)).await;
    let gone = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice
        .send(C_DEL_ITEM {
            Slot: 2,
            Amount: 1,
            ..Default::default()
        })
        .await;
    alice.send(agree(gone)).await;
    assert_eq!(message(&mut alice).await, refused);
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    // Death takes the question back.
    alice.send(ask(100, 1, 1)).await;
    let last = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice
        .send(C_CHAT {
            Message: "/@killme".into(),
            ..Default::default()
        })
        .await;
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, last);
    alice.send(agree(last)).await;
    // Nor does a player who leaves in front of the question find anything changed.
    drop(alice);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(ask(100, 1, 1)).await;
    let open = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    assert_ne!(open, last);
    drop(alice);
    server.await.unwrap();
    assert_eq!(place(&db, 100), (0, 1, false));
}

#[tokio::test]
async fn loot_gear_is_bound_at_once_and_bound_gear_can_be_sold() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(
        &temp,
        &[
            // From before items were bound on pickup.
            (100, 1, LOOT, 0, 0),
            (101, 1, SWORD, 0, 1),
        ],
        1,
    )
    .await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // The client does not ask about it: wearing it binds it.
    alice.send(wear(0, 1)).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!(place(&db, 100), (14, 1, true));
    bind(&mut alice, 101, 1, 1).await;
    alice.send(wear(1, 1)).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    assert_eq!(place(&db, 101), (0, 1, true));

    // The merchant sells the one bound, and buys the other.
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 9,
            ..Default::default()
        })
        .await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice.receive_next::<S_STORE_BASKET>().await;
    alice
        .send(C_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(1),
            ContractId: contract,
            ItemId: LOOT,
            Amount: 1,
        })
        .await;
    alice.receive_next::<S_STORE_BASKET>().await;
    alice
        .send(C_STORE_SELL_ADD_BASKET {
            Items: vec![SellBasketItem {
                ItemId: SWORD,
                Amount: 1,
                Pocket: 0,
                Slot: 1,
            }],
            GameId: player_game_id(1),
            ContractId: contract,
        })
        .await;
    alice.receive_next::<S_STORE_BASKET>().await;
    alice
        .send(C_STORE_COMMIT {
            GameId: player_game_id(1),
            ContractId: contract,
        })
        .await;
    alice.receive_next::<S_STORE_BASKET>().await;
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!(
        bag.iter()
            .map(|item| (item.template, item.soulbound))
            .collect::<Vec<_>>(),
        [(LOOT, true)]
    );
    assert_eq!(db.lock().money(1).unwrap(), 100_000 - 10 + 40);
    drop(alice);
    server.await.unwrap();
}
