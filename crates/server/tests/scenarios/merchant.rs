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
    let sale = C_STORE_SELL_ADD_BASKET {
        GameId: game_id,
        ContractId: contract.Id,
        Items: vec![StoreSaleRequest {
            ItemId: 299011,
            Amount: 2,
            Pocket: 0,
            Slot: 0,
        }],
    };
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
    let mut full = sale.clone();
    full.Items[0].Amount = 3;
    alice.send(full).await;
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

    let mut single = sale;
    single.Items[0].Amount = 1;
    alice.send(single).await;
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
