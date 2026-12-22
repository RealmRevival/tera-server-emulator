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
    alice.send(sale.clone()).await;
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
            DbId: 100,
        })
        .await;
    let basket = alice.receive::<S_STORE_BASKET>().await;
    assert!(basket.SellItems.is_empty() && basket.Profit == 0);
    alice.send(sale.clone()).await;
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
async fn ping_past(client: &mut TestClient) {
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
