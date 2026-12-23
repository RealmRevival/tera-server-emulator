// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn storefront_checks_range_and_settles_mixed_baskets_atomically() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = test_store(&database);
    {
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection.execute_batch(
            "INSERT INTO inventory_items (db_id, character_id, item_id, container, slot, amount)
             VALUES (100, 1, 299011, 0, 0, 3), (200, 2, 299011, 0, 0, 5);",
        ).unwrap();
    }
    let rules = temp.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{
        "Storefronts": [{
            "Name": "Local Supplies",
            "ZoneId": 5,
            "Position": [16260.0, 1253.0, -4410.0],
            "Radius": 250.0,
            "Offers": [
                {"ItemId": 299010, "BuyPrice": 600},
                {"ItemId": 299011, "SellPrice": 40}
            ]
        }]
    }"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let game_id = player_game_id(1);
    let open = C_REQUEST_CONTRACT {
        Type: 9,
        ..Default::default()
    };
    alice.send(open.clone()).await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    let contract = alice.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.RecipientName, "Local Supplies");
    let sell_list = alice.receive::<S_STORE_SELL_LIST>().await;
    assert_eq!(sell_list.ContractId, contract.Id);
    assert!(!sell_list.Tabs[0].Items.is_empty());
    assert!(alice.receive::<S_STORE_BASKET>().await.BuyItems.is_empty());

    let buy = C_STORE_BUY_ADD_BASKET {
        GameId: game_id,
        ContractId: contract.Id,
        ItemId: 299010,
        Amount: 2,
    };
    let selling = |amount: u32| C_STORE_SELL_ADD_BASKET {
        Items: vec![SellBasketItem {
            ItemId: 299011,
            Amount: amount,
            Pocket: 0,
            Slot: 0,
        }],
        GameId: game_id,
        ContractId: contract.Id,
    };
    let sale = selling(2);
    let commit = C_STORE_COMMIT {
        GameId: game_id,
        ContractId: contract.Id,
    };
    alice
        .send(C_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(2),
            ..buy.clone()
        })
        .await;
    ping(&mut alice).await;
    let mut batch = sale.clone();
    batch.Items.push(sale.Items[0].clone());
    alice.send(batch.clone()).await;
    ping(&mut alice).await;
    batch.Items[1].Amount = 1;
    alice.send(batch).await;
    let quote = alice.receive::<S_STORE_BASKET>().await;
    assert_eq!(
        (quote.Profit, quote.SellItems.len(), quote.SellItems[0].DbId),
        (120, 2, 100)
    );
    alice
        .send(C_STORE_SELL_DEL_BASKET {
            GameId: game_id,
            ContractId: contract.Id,
            ItemId: 299011,
            Amount: 3,
            Pocket: 0,
            Slot: 0,
        })
        .await;
    assert!(alice.receive::<S_STORE_BASKET>().await.SellItems.is_empty());
    alice.send(sale.clone()).await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await.Profit, 80);
    alice
        .send(C_STORE_SELL_DEL_BASKET {
            GameId: game_id,
            ContractId: contract.Id,
            ItemId: 299011,
            Amount: 2,
            Pocket: 0,
            Slot: 6,
        })
        .await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await.Profit, 80);
    alice.send(buy.clone()).await;
    let basket = alice.receive::<S_STORE_BASKET>().await;
    assert_eq!((basket.Cost, basket.Profit), (1200, 80));

    // Removal takes the amount from the newest lines of that item and keeps the rest.
    alice
        .send(C_STORE_BUY_ADD_BASKET {
            Amount: 1,
            ..buy.clone()
        })
        .await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await.Cost, 1800);
    let remove_buy = C_STORE_BUY_DEL_BASKET {
        GameId: game_id,
        ContractId: contract.Id,
        ItemId: 299010,
        Amount: 2,
    };
    alice.send(remove_buy.clone()).await;
    let basket = alice.receive::<S_STORE_BASKET>().await;
    assert_eq!(
        (
            basket.Cost,
            basket.BuyItems.len(),
            basket.BuyItems[0].Amount
        ),
        (600, 1, 1)
    );
    alice
        .send(C_STORE_BUY_DEL_BASKET {
            Amount: 5,
            ..remove_buy.clone()
        })
        .await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await.Cost, 600);
    alice
        .send(C_STORE_BUY_ADD_BASKET {
            Amount: 1,
            ..buy.clone()
        })
        .await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await.Cost, 1200);
    alice
        .send(C_STORE_SELL_DEL_BASKET {
            GameId: game_id,
            ContractId: contract.Id,
            ItemId: 299011,
            Amount: 2,
            Pocket: 0,
            Slot: 0,
        })
        .await;
    let basket = alice.receive::<S_STORE_BASKET>().await;
    assert!(basket.SellItems.is_empty() && basket.Profit == 0);
    alice.send(selling(3)).await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await.Profit, 120);
    alice
        .send(C_STORE_SELL_DEL_BASKET {
            GameId: game_id,
            ContractId: contract.Id,
            ItemId: 299011,
            Amount: 1,
            Pocket: 0,
            Slot: 0,
        })
        .await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await.Profit, 80);

    alice.send(commit.clone()).await;
    alice.expect(opcode::S_INVEN_USERDATA).await;
    let bag = alice.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Money, 98_880);
    assert_eq!(
        bag.Items
            .iter()
            .map(|item| (item.Id, item.Amount))
            .collect::<Vec<_>>(),
        [(299011, 1), (299010, 2)]
    );
    alice.expect(opcode::S_ITEMLIST).await;
    alice.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let empty = alice.receive::<S_STORE_BASKET>().await;
    assert!(empty.BuyItems.is_empty() && empty.SellItems.is_empty());
    alice.send(commit.clone()).await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await, empty);

    alice.send(selling(1)).await;
    alice.expect(opcode::S_STORE_BASKET).await;
    alice.send(buy.clone()).await;
    alice.expect(opcode::S_STORE_BASKET).await;
    alice
        .send(C_MOVE_ITEM {
            GameId: game_id,
            FromSlot: 0,
            ToSlot: 7,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_ITEMLIST).await;
    alice.send(commit.clone()).await;
    assert!(
        alice
            .receive::<S_CHAT>()
            .await
            .Message
            .contains("Trade failed")
    );
    assert_eq!(alice.receive::<S_STORE_BASKET>().await, empty);
    alice
        .send(C_STORE_BUY_ADD_BASKET {
            Amount: 500,
            ..buy.clone()
        })
        .await;
    alice.expect(opcode::S_STORE_BASKET).await;
    alice.send(commit.clone()).await;
    assert!(
        alice
            .receive::<S_CHAT>()
            .await
            .Message
            .contains("Trade failed")
    );
    assert_eq!(alice.receive::<S_STORE_BASKET>().await, empty);

    alice.send(buy).await;
    alice.expect(opcode::S_STORE_BASKET).await;
    alice
        .send(C_PLAYER_LOCATION {
            X: 17260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 17260.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract.Id);
    alice.send(commit).await;
    alice.send(open).await;
    // Refused, but answered: the client waits for the reply before it asks again.
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    ping(&mut alice).await;
    drop(alice);
    server.await.unwrap();

    let db = Store::open(&database).unwrap();
    use tera_database::Container;
    assert_eq!(db.money(1).unwrap(), 98_880);
    assert_eq!(
        db.items(1, Container::Inventory)
            .unwrap()
            .iter()
            .map(|item| (item.template, item.amount))
            .collect::<Vec<_>>(),
        [(299010, 2), (299011, 1)]
    );
    assert_eq!(db.money(2).unwrap(), 100_000);
    assert_eq!(db.item(2, 200).unwrap().unwrap().amount, 5);
}

#[tokio::test]
async fn middle_sale_can_be_readded_without_reopening_the_shop() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = test_store(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id, character_id, item_id, container, slot, amount)
         VALUES (105, 1, 200001, 0, 7, 2), (106, 1, 6551, 0, 8, 1), (107, 1, 6561, 0, 9, 3);",
        )
        .unwrap();
    let rules = temp.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Storefronts": [{
        "Name": "Supplies", "ZoneId": 5, "Position": [16260.0, 1253.0, -4410.0],
        "Radius": 250.0, "Offers": [
            {"ItemId": 6551, "SellPrice": 2000},
            {"ItemId": 6561, "SellPrice": 2000},
            {"ItemId": 200001, "BuyPrice": 5000, "SellPrice": 500}
        ]
    }]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::default();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 9,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    let id = alice.receive::<S_REQUEST_CONTRACT>().await.Id;
    alice.expect(opcode::S_STORE_SELL_LIST).await;
    alice.expect(opcode::S_STORE_BASKET).await;
    let game_id = player_game_id(1);
    let add = |item, amount, slot| C_STORE_SELL_ADD_BASKET {
        GameId: game_id,
        ContractId: id,
        Items: vec![SellBasketItem {
            ItemId: item,
            Amount: amount,
            Pocket: 0,
            Slot: slot,
        }],
    };
    // Desktop sends one request per right-click. Basket order differs from inventory order.
    let middle = add(6561, 3, 9);
    for (request, profit) in [
        (add(6551, 1, 8), 2000),
        (middle.clone(), 8000),
        (add(200001, 2, 7), 9000),
    ] {
        alice.send(request).await;
        assert_eq!(alice.receive::<S_STORE_BASKET>().await.Profit, profit);
    }
    alice
        .send(C_STORE_SELL_DEL_BASKET {
            GameId: game_id,
            ContractId: id,
            ItemId: 6561,
            Amount: 3,
            Pocket: 0,
            Slot: 9,
        })
        .await;
    let lines = |basket: &S_STORE_BASKET| {
        basket
            .SellItems
            .iter()
            .map(|s| (s.Slot, s.DbId, s.ItemId, s.Amount))
            .collect::<Vec<_>>()
    };
    let quote = alice.receive::<S_STORE_BASKET>().await;
    assert_eq!(quote.Profit, 3000);
    assert_eq!(lines(&quote), [(8, 106, 6551, 1), (7, 105, 200001, 2)]);
    alice.send(middle).await;
    let quote = alice.receive::<S_STORE_BASKET>().await;
    assert_eq!((quote.ContractId, quote.Profit), (id, 9000));
    assert_eq!(
        lines(&quote),
        [(8, 106, 6551, 1), (7, 105, 200001, 2), (9, 107, 6561, 3)]
    );
    alice
        .send(C_STORE_COMMIT {
            GameId: game_id,
            ContractId: id,
        })
        .await;
    alice.expect(opcode::S_INVEN_USERDATA).await;
    let bag = alice.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Money, 109_000);
    assert!(bag.Items.is_empty());
    alice.expect(opcode::S_ITEMLIST).await;
    alice.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    assert!(alice.receive::<S_STORE_BASKET>().await.SellItems.is_empty());
    drop(alice);
    server.await.unwrap();
    let db = Store::open(&database).unwrap();
    assert_eq!(db.money(1).unwrap(), 109_000);
    assert!(
        db.items(1, tera_database::Container::Inventory)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn granted_items_take_a_slot_per_full_stack_and_need_room_for_all() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{},"max_stacks":{"299010":10}}"#,
    )
    .unwrap();
    let rules = temp.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Storefronts": [{
            "Name": "Local Supplies", "ZoneId": 5, "Position": [16260.0, 1253.0, -4410.0],
            "Radius": 250.0, "Offers": [{"ItemId": 299010, "BuyPrice": 10}]
        }]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let store = db.clone();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let gm = |command: &str| C_CHAT {
        Message: command.into(),
        Channel: 0,
    };
    let amounts = |bag: S_ITEMLIST| -> Vec<_> {
        let items = bag.Items.iter();
        items.map(|item| (item.Id, item.Amount)).collect()
    };

    // Item 299001 does not stack.
    alice.send(gm("/@makeitem 299001 2")).await;
    let bag = alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!(amounts(bag), [(299001, 1), (299001, 1)]);

    alice
        .send(C_REQUEST_CONTRACT {
            Type: 9,
            ..Default::default()
        })
        .await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    let buy = C_STORE_BUY_ADD_BASKET {
        GameId: player_game_id(1),
        ContractId: contract,
        ItemId: 299010,
        Amount: 25,
    };
    let commit = C_STORE_COMMIT {
        GameId: player_game_id(1),
        ContractId: contract,
    };
    alice.send(buy.clone()).await;
    alice.send(commit.clone()).await;
    let bag = alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!(amounts(bag)[2..], [(299010, 10), (299010, 10), (299010, 5)]);
    ping_past(&mut alice).await;

    // One free slot and five places in the last stack: 25 more do not fit, and cost nothing.
    let slots = store
        .lock()
        .container_slots(1, tera_database::Container::Inventory)
        .unwrap();
    let left = slots - 5 - 1;
    alice.send(gm(&format!("/@makeitem 299001 {left}"))).await;
    let bag = alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!(bag.Items.len() as u32, slots - 1);
    ping_past(&mut alice).await;
    let money = store.lock().money(1).unwrap();
    alice.send(buy.clone()).await;
    alice.send(commit.clone()).await;
    let refusal = alice.receive_next::<S_CHAT>().await.Message;
    assert!(refusal.contains("Check inventory space"), "{refusal}");
    assert_eq!(store.lock().money(1).unwrap(), money);
    // 15 do.
    alice
        .send(C_STORE_BUY_ADD_BASKET { Amount: 15, ..buy })
        .await;
    alice.send(commit).await;
    let bag = amounts(alice.receive_next::<S_ITEMLIST>().await);
    let bought: Vec<_> = bag.iter().filter(|row| row.0 == 299010).collect();
    assert_eq!(bought, [&(299010, 10); 4]);

    drop(alice);
    server.await.unwrap();
}

/// Skips every frame the server still had to send.
pub(super) async fn ping_past(client: &mut TestClient) {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
}

async fn ping(client: &mut TestClient) {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
}

#[test]
fn sale_request_uses_a_linked_selection_after_the_client_prefix() {
    // Synthetic GF 115.02 request with a single selection at packet byte 28.
    let mut packet = vec![48, 0];
    packet.extend(opcode::C_STORE_SELL_ADD_BASKET.to_le_bytes());
    packet.extend([0; 8]);
    packet.extend([1, 0, 28, 0]);
    packet.extend(7_u64.to_le_bytes());
    packet.extend(11_i32.to_le_bytes());
    packet.extend([28, 0, 0, 0]);
    for value in [6551_u32, 3, 0, 6] {
        packet.extend(value.to_le_bytes());
    }
    let request = C_STORE_SELL_ADD_BASKET::decode(&packet).unwrap();
    assert_eq!((request.GameId, request.ContractId), (7, 11));
    assert_eq!(request.Items.len(), 1);
    let row = &request.Items[0];
    assert_eq!(
        (row.ItemId, row.Amount, row.Pocket, row.Slot),
        (6551, 3, 0, 6)
    );
}

const LOOT: u32 = 299020;
const SWORD: u32 = 299021;
const KEEPSAKE: u32 = 299022;
const STORE_GOOD: u32 = 299023;
const HANDED_OUT: u32 = 299024;
const SOLD_HERE: u32 = 299025;
const JUNK: u32 = 299026;
/// Every Reaper begins with five, which are bound.
const SOLUTION: u32 = 200999;

/// Alice and Boris next to a merchant who sells [`SOLD_HERE`] for less than the client pays.
async fn market(
    temp: &std::path::Path,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let path = temp.join("test.db");
    let db = empty_inventory_fixture(&path);
    let file = |name: &str, text: &str| std::fs::write(temp.join(name), text).unwrap();
    file(
        "item_metadata.json",
        r#"{"equipment":{},"cooldowns":{},"categories":{"299021":"dual"},
            "max_stacks":{"299020":100,"299025":100},
            "sell_prices":{"299020":180,"299021":5000,"299023":70,"299024":90,"299025":100,
                "299026":0,"200999":30000}}"#,
    );
    file(
        "shop_items.json",
        r#"[{"TemplateId":299023,"Name":"Free","ShopCategory":"Consumables","Price":900}]"#,
    );
    file(
        "quests.json",
        r#"[{"QuestId":825201,"IsMission":false,"Title":"","Tasks":[{"Id":1,"Kind":2,
            "Objectives":[{}],"GrantedItems":[{"ItemId":299024,"Amount":1}]}]}]"#,
    );
    file(
        "rules.json",
        r#"{"Storefronts": [{"Name": "Supplies", "ZoneId": 5,
            "Position": [16260.0, 1253.0, -4410.0], "Radius": 250.0,
            "Offers": [{"ItemId": 299025, "BuyPrice": 40},
                {"ItemId": 299023, "SellPrice": 5}]}]}"#,
    );
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,299020,0,0,30),(102,1,299022,0,2,1),(103,1,299023,0,3,1),
                    (104,1,299024,0,4,1),(105,1,299025,0,5,2),(106,1,299026,0,6,1),
                    (107,1,299020,101,0,7),(108,1,299021,14,1,1),(110,1,200999,0,9,1),(200,2,299020,0,0,50);
             INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant,soulbound)
             VALUES (101,1,299021,0,1,1,9,1),(109,1,299021,0,7,1,9,1),(111,1,200999,0,8,5,0,1);",
        )
        .unwrap();
    let crystal = tera_database::Crystal {
        socket: 0,
        item: 299002,
        bound: false,
    };
    let state = tera_database::ItemState {
        crystals: vec![crystal],
        ..Default::default()
    };
    assert!(db.lock().set_item_state(1, 109, &state).unwrap());
    let mut catalog = RuntimeCatalog::from_cache(temp).unwrap();
    catalog
        .load_gameplay_rules(&temp.join("rules.json"))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    (db, address, server)
}

#[tokio::test]
async fn every_merchant_buys_loot_and_gear_but_nothing_that_is_free() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = market(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 9,
            ..Default::default()
        })
        .await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice.receive_next::<S_STORE_BASKET>().await;
    let row = |item, amount, pocket, slot| SellBasketItem {
        ItemId: item,
        Amount: amount,
        Pocket: pocket,
        Slot: slot,
    };
    let sell = |rows: &[SellBasketItem]| C_STORE_SELL_ADD_BASKET {
        GameId: player_game_id(1),
        ContractId: contract,
        Items: rows.to_vec(),
    };
    let commit = C_STORE_COMMIT {
        GameId: player_game_id(1),
        ContractId: contract,
    };

    // Refused in the client's words, with everything that was selected along with it.
    for (item, slot) in [
        (KEEPSAKE, 2),
        (STORE_GOOD, 3),
        (HANDED_OUT, 4),
        (SOLUTION, 8),
    ] {
        let rows = [row(LOOT, 1, 0, 0), row(item, 1, 0, slot)];
        alice.send(sell(&rows)).await;
        let refusal = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        let name = format!("@item:{item}");
        let expected =
            tera_protocol::sysmsg::format("SMT_MERCHANT_CANT_SELL_ITEM", &[("ItemName", &name)]);
        assert_eq!(refusal, expected);
    }
    alice.send(sell(&[row(SWORD, 1, 0, 7)])).await;
    let refusal = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    let expected = tera_protocol::sysmsg::format("SMT_YOU_MUST_DETACH_CRYSTAL", &[]);
    assert_eq!(refusal, expected);
    // Requests no client makes: more than there is, nothing, another item, somebody else's
    // stack, worn gear, unknown bags. None of them reaches the basket.
    for forged in [
        row(LOOT, 31, 0, 0),
        row(LOOT, 0, 0, 0),
        row(LOOT, u32::MAX, 0, 0),
        row(SWORD, 1, 0, 0),
        row(LOOT, 50, 0, 17),
        row(SWORD, 1, 14, 1),
        row(LOOT, 1, 100, 0),
        row(LOOT, 1, 101, 0),
        row(LOOT, 1, u32::MAX, 0),
    ] {
        alice.send(sell(&[forged])).await;
    }
    ping_past(&mut alice).await;

    // The sum stands in the basket before the sale. The enchanted, bound sword
    // brings its plain price, the merchant's own good no more than it costs there.
    let rows = [
        row(LOOT, 30, 0, 0),
        row(SWORD, 1, 0, 1),
        row(SOLD_HERE, 2, 0, 5),
        row(JUNK, 1, 0, 6),
        row(LOOT, 7, 1, 0),
        row(SOLUTION, 1, 0, 9),
    ];
    let sum = 30 * 180 + 5000 + 2 * 40 + 7 * 180 + 30_000;
    alice.send(sell(&rows)).await;
    let basket = alice.receive_next::<S_STORE_BASKET>().await;
    assert_eq!((basket.Profit, basket.Cost), (sum, 0));
    let places: Vec<_> = basket
        .SellItems
        .iter()
        .map(|r| (r.Pocket, r.Slot))
        .collect();
    assert_eq!(places, [(0, 0), (0, 1), (0, 5), (0, 6), (1, 0), (0, 9)]);
    // The same slot number in the other bag is another stack.
    let take_back = |pocket, amount| C_STORE_SELL_DEL_BASKET {
        GameId: player_game_id(1),
        ContractId: contract,
        ItemId: LOOT,
        Amount: amount,
        Pocket: pocket,
        Slot: 0,
    };
    alice.send(take_back(1, 7)).await;
    let basket = alice.receive_next::<S_STORE_BASKET>().await;
    assert_eq!(basket.Profit, sum - 7 * 180);
    alice.send(sell(&rows[4..5])).await;
    assert_eq!(alice.receive_next::<S_STORE_BASKET>().await.Profit, sum);

    // Two commits at once pay once.
    alice.send(commit.clone()).await;
    alice.send(commit).await;
    let bag = alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!(bag.Money, 100_000 + sum);
    ping_past(&mut alice).await;
    drop(alice);
    server.await.unwrap();
    let store = db.lock();
    assert_eq!(store.money(1).unwrap(), 100_000 + sum);
    let left = store.items(1, tera_database::Container::Inventory).unwrap();
    let left: Vec<_> = left.iter().map(|item| item.db_id).collect();
    assert_eq!(left, [102, 103, 104, 109, 111]);
    for sold in [100, 101, 105, 106, 107, 110] {
        assert!(store.item(1, sold).unwrap().is_none(), "{sold}");
    }
    assert!(store.item(1, 108).unwrap().is_some());
    assert_eq!(store.item(2, 200).unwrap().unwrap().amount, 50);
}

#[tokio::test]
async fn a_merchant_without_goods_talks_and_says_goodbye() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    // Forsil has the title of a merchant and no goods; what the free store has is not hers.
    file(
        "villager_services.json",
        r#"[{"HuntingZoneId":83,"TemplateId":1011,"Services":1,"Title":"Shard Merchant"}]"#,
    );
    file(
        "shop_items.json",
        r#"[{"TemplateId":206854,"Name":"Legacy Essence","Price":695}]"#,
    );
    file(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":83,"TemplateId":1011},"Name":"Forsil",
            "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
            "Spawns":[{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let forsil = alice.receive_next::<S_SPAWN_NPC>().await;
    // Twice: the first goodbye leaves nothing open.
    for _ in 0..2 {
        let contact = C_NPC_CONTACT {
            GameId: forsil.GameId,
        };
        alice.send(contact).await;
        let menu = alice.receive_next::<S_DIALOG>().await;
        assert!(menu.Buttons.is_empty());
        let goodbye = C_DIALOG {
            Id: menu.Id,
            Index: 1,
            ..Default::default()
        };
        alice.send(goodbye).await;
        assert_eq!(alice.receive_next::<S_DIALOG_CLOSE>().await.Id, menu.Id);
        let more = alice.frames_so_far().await;
        let shop = |frame: &Vec<u8>| field_u16(frame, 2).unwrap() == S_STORE_SELL_LIST::OPCODE;
        assert!(!more.iter().any(shop));
    }
    drop(alice);
    server.await.unwrap();
}
