// SPDX-License-Identifier: AGPL-3.0-only

//! Tokens open their own shop. The XX token (98309) sells level 20 gear for 5 tokens; Lancer
//! glyph tokens (97000) sell glyphs.

use super::*;
use tera_database::Container;

const XX: u32 = 98309;
const GEAR: u32 = 19740;
const PRICE: i32 = 5;
const SHOP: i32 = 20;

/// A good of the XX shop and a token with a shop that both belong to an event in the test catalog.
const EVENT_GEAR: u32 = 19741;
const EVENT_TOKEN: u32 = 201041;

/// Alice's bag as `(db_id, item, slot, amount)` rows, and a catalog that knows a few tokens.
fn fixture(
    directory: &Path,
    bag: &[(i64, u32, u32, u32)],
) -> (Database, Arc<RuntimeCatalog>, PathBuf) {
    let path = directory.join("test.db");
    let db = empty_inventory_fixture(&path);
    let connection = rusqlite::Connection::open(&path).unwrap();
    for &(id, item, slot, amount) in bag {
        connection
            .execute(
                "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
                 VALUES (?1,1,?2,0,?3,?4)",
                (id, item, slot, amount),
            )
            .unwrap();
    }
    std::fs::write(
        directory.join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{},
            "max_stacks":{"98309":10,"89897":10,"299010":10},
            "lifetimes":{"19740":1440},"event_items":[19741,201041]}"#,
    )
    .unwrap();
    let token = |id| {
        format!(
            r#"{{"TemplateId":{id},"Name":"","Category":"etc","CombatItemType":"MEDAL_USEABLE","LinkSkillId":0,"VehicleId":0}}"#
        )
    };
    std::fs::write(
        directory.join("item_use.json"),
        format!(
            "[{}]",
            [XX, 4921, 89897, EVENT_TOKEN, 206854].map(token).join(",")
        ),
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(directory).unwrap();
    (db, Arc::new(catalog), path)
}

fn bag(db: &Database) -> Vec<(u32, u32)> {
    let items = db.lock().items(1, Container::Inventory).unwrap();
    items.iter().map(|row| (row.template, row.amount)).collect()
}

/// Sends a ping and returns the other frames that came before its answer.
async fn until_pong(client: &mut TestClient) -> Vec<Vec<u8>> {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let mut frames = Vec::new();
    loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).unwrap() == opcode::S_RESPONSE_GAMESTAT_PONG {
            return frames;
        }
        frames.push(packet);
    }
}

fn use_token(token: u32, db_id: u64) -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: token,
        DbId: db_id,
        ..Default::default()
    }
}

fn add(contract: i32, item: u32, amount: i32) -> C_MEDAL_STORE_BUY_ADD_BASKET {
    C_MEDAL_STORE_BUY_ADD_BASKET {
        GameId: player_game_id(1),
        ContractId: contract,
        ItemId: item,
        Amount: amount,
    }
}

fn remove(contract: i32, item: u32, amount: i32) -> C_MEDAL_STORE_BUY_DEL_BASKET {
    C_MEDAL_STORE_BUY_DEL_BASKET {
        GameId: player_game_id(1),
        ContractId: contract,
        ItemId: item,
        Amount: amount,
    }
}

fn commit(contract: i32) -> C_MEDAL_STORE_COMMIT {
    C_MEDAL_STORE_COMMIT {
        GameId: player_game_id(1),
        ContractId: contract,
    }
}

/// What the client sends by itself after a purchase.
fn ask_again(menu: i32) -> C_REQUEST_CONTRACT {
    C_REQUEST_CONTRACT {
        Type: SHOP,
        Data: menu.to_le_bytes().to_vec(),
        Param: menu,
        ..Default::default()
    }
}

/// Uses the XX token and returns the contract of its shop.
async fn open(client: &mut TestClient) -> i32 {
    client.send(use_token(XX, 0)).await;
    let contract = client.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, SHOP);
    client.expect(opcode::S_MEDAL_STORE_SELL_LIST).await;
    contract.Id
}

fn at(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[tokio::test]
async fn a_token_opens_its_shop_and_pays_over_several_stacks() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog, _) = fixture(temp.path(), &[(100, XX, 0, 3), (101, XX, 5, 4)]);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let user = player_game_id(1).to_le_bytes();

    alice.send(use_token(XX, 101)).await;
    let contract = alice.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(
        (contract.Type, contract.SenderId),
        (SHOP, player_game_id(1))
    );
    let shop = tera_assets::token_shop(XX).unwrap();
    // The offsets the client reads.
    let list = alice.expect(opcode::S_MEDAL_STORE_SELL_LIST).await;
    assert_eq!(field_u16(&list, 4).unwrap() as usize, shop.tabs.len());
    assert_eq!(
        (field_u16(&list, 6).unwrap(), &list[8..16]),
        (37, &user[..])
    );
    assert_eq!((at(&list, 16), at(&list, 20)), (contract.Id, 983090));
    assert_eq!((at(&list, 24), at(&list, 28)), (7, 0));
    assert_eq!((list[32], at(&list, 33)), (0, XX as i32));
    assert_eq!(field_u16(&list, 37).unwrap(), 37);
    // One of the goods belongs to an event and is not on offer.
    let goods = shop.tabs[0].goods.len() - 1;
    assert_eq!(field_u16(&list, 41).unwrap() as usize, goods);
    assert_eq!(at(&list, 45), 983091);
    let first = field_u16(&list, 43).unwrap() as usize;
    assert_eq!(field_u16(&list, first).unwrap() as usize, first);
    assert_eq!(field_u16(&list, first + 2).unwrap() as usize, first + 26);
    assert_eq!((at(&list, first + 4), at(&list, first + 8)), (19740, PRICE));
    let no_limits = [0, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0];
    assert_eq!(list[first + 12..first + 26], no_limits);

    // The request as the client writes it.
    let mut request = Vec::from(32_u16.to_le_bytes());
    request.extend(opcode::C_MEDAL_STORE_BUY_ADD_BASKET.to_le_bytes());
    request.extend([0; 8]);
    request.extend(user);
    for value in [contract.Id, GEAR as i32, 1] {
        request.extend(value.to_le_bytes());
    }
    alice.write(request).await;
    let basket = alice.expect(opcode::S_MEDAL_STORE_BASKET).await;
    assert_eq!(basket.len(), 32 + 12);
    assert_eq!(
        (
            field_u16(&basket, 4).unwrap(),
            field_u16(&basket, 6).unwrap()
        ),
        (1, 32)
    );
    assert_eq!((&basket[8..16], at(&basket, 16)), (&user[..], contract.Id));
    assert_eq!(
        (at(&basket, 20), at(&basket, 24), at(&basket, 28)),
        (7, 0, PRICE)
    );
    assert_eq!((at(&basket, 36), at(&basket, 40)), (GEAR as i32, 1));
    assert_eq!(bag(&db), [(XX, 3), (XX, 4)], "nothing is paid yet");

    // Two commits in a row buy once.
    alice.send(commit(contract.Id)).await;
    alice.send(commit(contract.Id)).await;
    let accepted = alice.receive::<S_ACCEPT_CONTRACT>().await;
    assert_eq!((accepted.Type, accepted.Id), (SHOP, contract.Id));
    assert_eq!(accepted.RecipientId, 0);
    alice.expect(opcode::S_INVEN_USERDATA).await;
    let shown = alice.receive::<S_ITEMLIST>().await.Items;
    let shown: Vec<_> = shown
        .iter()
        .map(|row| (row.Id as u32, row.Amount))
        .collect();
    assert_eq!(shown, [(GEAR, 1), (XX, 2)]);
    alice.expect(opcode::S_ITEMLIST).await;
    alice.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    assert!(until_pong(&mut alice).await.is_empty());
    assert_eq!(bag(&db), [(GEAR, 1), (XX, 2)]);

    // The purchase ended the contract. The client asks for the next one on the same menu.
    alice.send(add(contract.Id, GEAR, 1)).await;
    assert!(until_pong(&mut alice).await.is_empty());
    alice.send(ask_again(983090)).await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    let next = alice.receive::<S_REQUEST_CONTRACT>().await.Id;
    assert_ne!(next, contract.Id);
    let list = alice.receive::<S_MEDAL_STORE_SELL_LIST>().await;
    assert_eq!((list.ContractId, list.TokensOwned), (next, 2));

    // Two tokens are not five; the basket stays for another try.
    alice.send(add(next, GEAR, 1)).await;
    alice.expect(opcode::S_MEDAL_STORE_BASKET).await;
    alice.send(commit(next)).await;
    let refusal = tera_protocol::sysmsg::format(
        "SMT_MEDALSTORE_LACK_MEDAL_ITEM",
        &[("ItemName", "@item:98309")],
    );
    assert_eq!(alice.receive::<S_SYSTEM_MESSAGE>().await.Message, refusal);
    assert_eq!(bag(&db), [(GEAR, 1), (XX, 2)]);
    alice.send(remove(next, GEAR, 1)).await;
    let basket = alice.receive::<S_MEDAL_STORE_BASKET>().await;
    assert_eq!((basket.Items.len(), basket.Cost), (0, 0));
    alice.send(commit(next)).await;
    assert!(until_pong(&mut alice).await.is_empty(), "nothing to buy");

    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_token_shop_takes_nothing_from_forged_requests() {
    let temp = tempfile::tempdir().unwrap();
    let stock = [
        (100, XX, 0, 10),
        (101, 89897, 1, 2),
        (102, 4921, 2, 1),
        (103, EVENT_TOKEN, 3, 1),
    ];
    let (db, catalog, _) = fixture(temp.path(), &stock);
    let before = bag(&db);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    // A token that opens nothing says why. A token that is not there does not even do that.
    for (token, id, reason) in [
        (89897, 101, "A merchant takes this token"),
        (4921, 102, "No shop for this token is known"),
        (EVENT_TOKEN, 103, "its event is over"),
    ] {
        alice.send(use_token(token, id)).await;
        let answer = alice.receive::<S_CHAT>().await.Message;
        assert!(answer.contains(reason), "{token}: {answer}");
    }
    alice.send(use_token(97000, 0)).await;
    alice.send(use_token(XX, 101)).await;
    alice.send(ask_again(983090)).await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    assert!(until_pong(&mut alice).await.is_empty());

    let contract = open(&mut alice).await;
    // Goods of another shop, goods of an event, the token itself, other contracts and other
    // players.
    assert!(
        tera_assets::token_shop(XX)
            .unwrap()
            .price(EVENT_GEAR)
            .is_some()
    );
    alice.send(add(contract, EVENT_GEAR, 1)).await;
    let foreign = tera_assets::token_shop(97000).unwrap().tabs[0].goods[0].0;
    alice.send(add(contract, foreign, 1)).await;
    alice.send(add(contract, XX, 1)).await;
    alice.send(add(contract + 1, GEAR, 1)).await;
    let stranger = player_game_id(2);
    alice
        .send(C_MEDAL_STORE_BUY_ADD_BASKET {
            GameId: stranger,
            ..add(contract, GEAR, 1)
        })
        .await;
    alice.send(remove(contract, GEAR, 1)).await;
    alice.send(ask_again(60901)).await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    assert!(until_pong(&mut alice).await.is_empty());

    // Amounts: gear does not stack, so only single copies go in.
    let full = tera_protocol::sysmsg::format("SMT_MERCHANT_CANNOT_INSERT_BASKET_FULL", &[]);
    for amount in [0, -1, i32::MIN, 2, i32::MAX] {
        alice.send(add(contract, GEAR, amount)).await;
        assert_eq!(alice.receive::<S_SYSTEM_MESSAGE>().await.Message, full);
    }
    for lines in 1..=18 {
        alice.send(add(contract, GEAR, 1)).await;
        let basket = alice.receive::<S_MEDAL_STORE_BASKET>().await;
        assert_eq!(
            (basket.Items.len(), basket.Cost),
            (lines, lines as i32 * PRICE)
        );
    }
    alice.send(add(contract, GEAR, 1)).await;
    assert_eq!(alice.receive::<S_SYSTEM_MESSAGE>().await.Message, full);
    alice.send(remove(contract, GEAR, -1)).await;
    alice
        .send(C_MEDAL_STORE_COMMIT {
            GameId: stranger,
            ContractId: contract,
        })
        .await;
    alice.send(commit(contract + 1)).await;
    assert!(until_pong(&mut alice).await.is_empty());
    alice.send(commit(contract)).await;
    alice.expect(opcode::S_SYSTEM_MESSAGE).await;
    assert_eq!(bag(&db), before);

    // Closing the window ends the contract.
    let close = C_CANCEL_CONTRACT {
        Type: SHOP,
        Id: contract,
    };
    alice.send(close).await;
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract);
    alice.send(add(contract, GEAR, 1)).await;
    alice.send(commit(contract)).await;
    assert!(until_pong(&mut alice).await.is_empty());

    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_full_bag_or_tokens_gone_meanwhile_refuse_the_purchase() {
    let temp = tempfile::tempdir().unwrap();
    let (db, catalog, path) = fixture(temp.path(), &[(100, XX, 0, 6), (101, XX, 1, 4)]);
    let slots = db.lock().container_slots(1, Container::Inventory).unwrap();
    let connection = rusqlite::Connection::open(&path).unwrap();
    for slot in 2..slots {
        connection
            .execute(
                "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                 VALUES (1,299001,0,?1,1)",
                [slot],
            )
            .unwrap();
    }
    let before = bag(&db);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let contract = open(&mut alice).await;

    // Five tokens leave both stacks in place, so there is no slot for the goods.
    alice.send(add(contract, GEAR, 1)).await;
    alice.expect(opcode::S_MEDAL_STORE_BASKET).await;
    alice.send(commit(contract)).await;
    let full = tera_protocol::sysmsg::format("SMT_INVEN_FULL", &[]);
    assert_eq!(alice.receive::<S_SYSTEM_MESSAGE>().await.Message, full);
    let basket = alice.receive::<S_MEDAL_STORE_BASKET>().await;
    assert_eq!((basket.Items.len(), basket.TokensOwned), (1, 10));
    assert_eq!(bag(&db), before);

    // One stack goes to the bank while the window is open.
    let store = |id: i64, container: u32| {
        connection
            .execute(
                "UPDATE inventory_items SET container=?2 WHERE db_id=?1",
                (id, container),
            )
            .unwrap();
    };
    alice.send(add(contract, GEAR, 1)).await;
    assert_eq!(alice.receive::<S_MEDAL_STORE_BASKET>().await.Cost, 10);
    store(100, Container::Vault as u32);
    let before = bag(&db);
    alice.send(commit(contract)).await;
    let refusal = alice.receive::<S_SYSTEM_MESSAGE>().await.Message;
    assert!(refusal.contains("@item:98309"), "{refusal}");
    assert_eq!(bag(&db), before);

    // Back in the bag, ten tokens free the two slots that the goods need.
    store(100, Container::Inventory as u32);
    alice.send(commit(contract)).await;
    alice.expect(opcode::S_ACCEPT_CONTRACT).await;
    let after = bag(&db);
    assert_eq!(after[..2], [(GEAR, 1), (GEAR, 1)]);
    assert_eq!(after.len() as u32, slots);
    assert!(after.iter().all(|row| row.0 != XX));

    // Without tokens the window still opens again, and buys nothing.
    alice.send(ask_again(983090)).await;
    let list = alice.receive_next::<S_MEDAL_STORE_SELL_LIST>().await;
    assert_eq!(list.TokensOwned, 0);
    alice.send(add(list.ContractId, GEAR, 1)).await;
    alice.expect(opcode::S_MEDAL_STORE_BASKET).await;
    alice.send(commit(list.ContractId)).await;
    alice.expect(opcode::S_SYSTEM_MESSAGE).await;
    assert_eq!(bag(&db), after);

    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_token_shop_closes_when_the_player_leaves_or_trades_elsewhere() {
    let temp = tempfile::tempdir().unwrap();
    let (db, _, _) = fixture(temp.path(), &[(100, XX, 0, 10)]);
    let rules = temp.path().join("rules.json");
    std::fs::write(
        &rules,
        r#"{"Storefronts": [{
            "Name": "Local Supplies", "ZoneId": 5, "Position": [16260.0, 1253.0, -4410.0],
            "Radius": 900.0, "Offers": [{"ItemId": 299010, "BuyPrice": 10}]
        }]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let start = alice.entry.X;
    let walk = |x: f32| C_PLAYER_LOCATION {
        X: x,
        Y: 1253.0,
        Z: -4410.0,
        DestX: x,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    alice.send(walk(start)).await;

    let contract = open(&mut alice).await;
    alice.send(walk(start + 190.0)).await;
    assert!(until_pong(&mut alice).await.is_empty());
    alice.send(walk(start + 201.0)).await;
    assert_eq!(alice.receive::<S_CANCEL_CONTRACT>().await.Id, contract);
    alice.send(ask_again(983090)).await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    assert!(until_pong(&mut alice).await.is_empty());

    // The client has one shop window: opening one trade ends the other.
    let contract = open(&mut alice).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 9,
            ..Default::default()
        })
        .await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    let ended = alice.receive::<S_CANCEL_CONTRACT>().await;
    assert_eq!((ended.Type, ended.Id), (SHOP, contract));
    let merchant = alice.receive::<S_REQUEST_CONTRACT>().await.Id;
    alice.expect(opcode::S_STORE_SELL_LIST).await;
    alice.expect(opcode::S_STORE_BASKET).await;
    alice.send(use_token(XX, 100)).await;
    let ended = alice.receive::<S_CANCEL_CONTRACT>().await;
    assert_eq!((ended.Type, ended.Id), (9, merchant));
    alice.expect(opcode::S_REQUEST_CONTRACT).await;
    alice.expect(opcode::S_MEDAL_STORE_SELL_LIST).await;

    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_token_shop_sells_nothing_to_the_dead_or_to_players_a_skill_took_away() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[100]}]"#,
    )
    .unwrap();
    let (db, catalog, _) = fixture(temp.path(), &[(100, XX, 0, 10)]);
    let before = bag(&db);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    // No position report follows the skill, so the purchase itself has to notice.
    let contract = open(&mut alice).await;
    alice.send(add(contract, GEAR, 1)).await;
    alice.expect(opcode::S_MEDAL_STORE_BASKET).await;
    alice
        .send(C_START_SKILL {
            SkillId: (1_u64 << 28) | 10100,
            X: alice.entry.X + 250.0,
            Y: alice.entry.Y,
            Z: alice.entry.Z,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_ACTION_STAGE>().await;
    alice.send(commit(contract)).await;
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, contract);
    assert_eq!(bag(&db), before);

    until_pong(&mut alice).await;
    alice.send(use_token(XX, 0)).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice.send(add(contract, GEAR, 1)).await;
    alice.receive_next::<S_MEDAL_STORE_BASKET>().await;
    alice
        .send(C_CHAT {
            Message: "/@killme".into(),
            Channel: 0,
        })
        .await;
    alice.send(commit(contract)).await;
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, contract);
    alice.send(ask_again(983090)).await;
    alice.send(use_token(XX, 0)).await;
    let frames = until_pong(&mut alice).await;
    let opened = |frame: &Vec<u8>| field_u16(frame, 2).unwrap() == opcode::S_REQUEST_CONTRACT;
    assert!(!frames.iter().any(opened));
    assert_eq!(bag(&db), before);

    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn the_free_store_hands_out_no_tokens() {
    let temp = tempfile::tempdir().unwrap();
    let product = |id: u32, name: &str| {
        format!(
            r#"{{"TemplateId":{id},"Name":"{name}","ShopCategory":"Consumables","RawCategory":"magical","Source":"VIPShop","Price":695,"Amount":10}}"#
        )
    };
    std::fs::write(
        temp.path().join("shop_items.json"),
        format!(
            "[{},{}]",
            product(206854, "Legacy Essence"),
            product(299010, "Potion")
        ),
    )
    .unwrap();
    let (db, catalog, _) = fixture(temp.path(), &[]);
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    alice
        .write(frame(opcode::C_SHOW_AWESOMIUMWEB_SHOP, &[]).unwrap())
        .await;
    let contract = alice.receive::<S_REQUEST_CONTRACT>().await.Id;
    let offered: Vec<_> = until_pong(&mut alice)
        .await
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == S_INGAMESHOP_PRODUCT_ITEMID::OPCODE)
        .map(|frame| S_INGAMESHOP_PRODUCT_ITEMID::decode(frame).unwrap().ItemId)
        .collect();
    assert_eq!(offered, ["299010"]);
    for product in [206854, 299010] {
        alice
            .send(C_BUY_INGAMESTORE_TCATPRODUCT {
                ContractId: contract,
                ProductId: product,
                Quantity: 1,
            })
            .await;
    }
    alice
        .send(C_BUY_INGAMESTORE_MONEYPRODUCT {
            ContractId: contract,
            ProductId: "206854".into(),
            Quantity: 99,
            ..Default::default()
        })
        .await;
    until_pong(&mut alice).await;
    assert_eq!(bag(&db), [(299010, 1)]);

    drop(alice);
    server.await.unwrap();
}
