// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// `C_REQUEST_CONTRACT` type that opens the native TERA Store.
const TERA_STORE_CONTRACT: i32 = 63;

#[tokio::test]
async fn crests_parcels_web_shop_and_unstuck_persist_and_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let parcel_id = db
        .lock()
        .create_parcel(
            1,
            &tera_database::NewParcel {
                sender: "GM",
                title: "Welcome",
                body: "Starter gift",
                money: 500,
                item_id: 777,
                item_amount: 2,
            },
        )
        .unwrap()
        .unwrap();
    // Start in the Stepstone instance, whose town lies in another zone.
    assert!(
        db.lock()
            .save_location(1, 9827, [100.0, 200.0, 300.0], 0)
            .unwrap()
    );

    let (address, server) = host_test_world(db, Arc::default(), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // 1. Glyphs / Crests: apply, replace list, disapply all.
    client
        .send(C_CREST_APPLY {
            Id: 25001,
            Enable: true,
        })
        .await;
    let applied = client.receive::<S_CREST_APPLY>().await;
    assert_eq!((applied.Id, applied.Enable), (25001, true));
    let info = client.receive::<S_CREST_INFO>().await;
    assert_eq!(info.Crests.len(), 1);
    assert_eq!(info.Crests[0].Id, 25001);

    client
        .send(C_CREST_APPLY_LIST {
            Glyphs: vec![CrestApplyEntry { Id: 25002 }, CrestApplyEntry { Id: 25003 }],
            UseResetItem: false,
        })
        .await;
    let replaced = client.receive::<S_CREST_INFO>().await;
    assert_eq!(
        replaced.Crests.iter().map(|c| c.Id).collect::<Vec<_>>(),
        [25002, 25003]
    );

    // 2. Native Mail / Parcel UI: list, open, claim money + item, delete.
    client.send(C_LIST_PARCEL::default()).await;
    let list = client.receive::<S_LIST_PARCEL>().await;
    assert_eq!(list.TotalCount, 1);
    assert_eq!(
        (list.Messages[0].Id, list.Messages[0].Money),
        (parcel_id, 500)
    );

    client.send(C_SHOW_PARCEL_MESSAGE { Id: parcel_id }).await;
    let msg = client.receive::<S_SHOW_PARCEL_MESSAGE>().await;
    assert_eq!(
        (msg.Id, msg.Title.as_str(), msg.Items[0].Id),
        (parcel_id, "Welcome", 777)
    );

    client
        .send(C_RECV_PARCEL {
            Id: parcel_id,
            ..Default::default()
        })
        .await;
    let recvd = client.receive::<S_RECV_PARCEL>().await;
    assert!(recvd.Success && recvd.Id == parcel_id);
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!((bag.Items[0].Id, bag.Items[0].Amount), (777, 2));
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;

    client
        .send(C_DELETE_PARCEL {
            Ids: vec![ParcelIdEntry { Id: parcel_id }],
        })
        .await;
    let deleted = client.receive::<S_DELETE_PARCEL>().await;
    assert_eq!(deleted.Ids.len(), 1);
    assert_eq!(deleted.Ids[0].Id, parcel_id);

    // 3. Native TERA Store (contract 63, categories, 3D-preview item IDs, detail, purchase, close).
    client
        .write(frame(opcode::C_SHOW_AWESOMIUMWEB_SHOP, &[]).unwrap())
        .await;
    let contract = client.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, TERA_STORE_CONTRACT);
    client.expect(opcode::S_INGAMESHOP_CATEGORY_BEGIN).await;
    let mut categories = Vec::new();
    loop {
        let frame = client.read().await;
        match tera_protocol::field_u16(&frame, 2).unwrap() {
            opcode::S_INGAMESHOP_CATEGORY_DATA => {
                categories.push(S_INGAMESHOP_CATEGORY_DATA::decode(&frame).unwrap());
            }
            opcode::S_INGAMESHOP_CATEGORY_END => break,
            other => panic!("unexpected opcode {other} in category stream"),
        }
    }
    assert!(categories.iter().any(|c| c.Name == "Costumes"));
    assert!(categories.iter().any(|c| c.Name == "Weapon Skins"));
    assert!(categories.iter().any(|c| c.Name == "Mounts"));
    client.expect(opcode::S_INGAMESHOP_PRODUCT_BEGIN).await;
    let mut products = Vec::new();
    let mut item_ids = Vec::new();
    loop {
        let frame = client.read().await;
        match tera_protocol::field_u16(&frame, 2).unwrap() {
            opcode::S_INGAMESHOP_PRODUCT_DATA => {
                products.push(S_INGAMESHOP_PRODUCT_DATA::decode(&frame).unwrap());
            }
            opcode::S_INGAMESHOP_PRODUCT_ITEMID => {
                item_ids.push(S_INGAMESHOP_PRODUCT_ITEMID::decode(&frame).unwrap());
            }
            opcode::S_INGAMESHOP_PRODUCT_TAG => {}
            opcode::S_INGAMESHOP_PRODUCT_END => break,
            other => panic!("unexpected opcode {other} in product stream"),
        }
    }
    assert!(!products.is_empty());
    assert_eq!(products.len(), item_ids.len());
    let first = &products[0];
    assert!(first.StartTime < first.EndTime);
    let first_item_id: i32 = item_ids[0].ItemId.parse().unwrap();
    assert_eq!(first.Name, first_item_id.to_string());
    assert_eq!(first.Description, first_item_id.to_string());
    client
        .send(C_REQUEST_INGAMESTORE_PRODUCT_DETAIL {
            ProductId: first.ProductId.clone(),
        })
        .await;
    let detail = client
        .receive::<S_REQUEST_INGAMESTORE_PRODUCT_DETAIL>()
        .await;
    assert!(detail.Success && !detail.DetailText.is_empty());

    client
        .send(C_BUY_INGAMESTORE_TCATPRODUCT {
            ContractId: contract.Id,
            ProductId: first_item_id,
            Quantity: 1,
        })
        .await;
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (first_item_id, 1));
    client.receive_next::<S_INVEN_CHANGEDSLOT>().await;

    client
        .send(C_CANCEL_CONTRACT {
            Type: TERA_STORE_CONTRACT,
            Id: contract.Id,
        })
        .await;
    let closed = client.receive::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (TERA_STORE_CONTRACT, contract.Id));

    client.unstuck().await;
    let topo = client.receive::<S_LOAD_TOPO>().await;
    assert_eq!(topo.Zone, 5);

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    assert!(
        store
            .items(1, tera_database::Container::Inventory)
            .unwrap()
            .iter()
            .any(|item| item.template == first_item_id as u32)
    );
    assert_eq!(store.active_crests(1).unwrap(), [25002, 25003]);
    assert!(store.list_parcels(1).unwrap().is_empty());
    assert_eq!(store.money(1).unwrap(), 100_500);
    // The journey stored the village zone with its coordinates.
    let zone: i32 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row("SELECT zone_id FROM characters WHERE id=1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(zone, 5);
}

#[tokio::test]
async fn achievements_count_events_check_states_and_pay_rewards() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.path().join("achievements.json"),
        r#"[
            {"Id":52,"Classes":"common","Active":true,"Points":10,
             "Conditions":[{"Id":0,"Template":4002,"Param":2,"Value":2}]},
            {"Id":1,"Classes":"common","Active":true,"Points":10,"Money":100,
             "RewardItems":[{"ItemId":500,"Amount":1}],
             "Conditions":[{"Id":0,"Count":true,"Template":1001,"Value":1}]},
            {"Id":1997,"Classes":"common","Active":true,"Points":50,
             "Conditions":[{"Id":0,"Template":4023,"Param":52},{"Id":1,"Template":4023,"Param":1}]},
            {"Id":3,"Classes":"common","Active":false,
             "Conditions":[{"Id":0,"Template":4002,"Param":1}]},
            {"Id":5,"Classes":"common","Active":true,"Points":10,
             "Conditions":[{"Id":0,"Count":true,"Template":1074,"Param":429017,"Value":2}]},
            {"Id":6,"Classes":"common","Active":true,"Points":10,"Title":77,
             "Conditions":[{"Id":0,"Template":4032,"Param":429017,"Value":429017}]}
        ]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let money_before = db.lock().money(1).unwrap();
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // World entry pushes the list; the inactive achievement is not offered.
    assert_eq!(
        (
            client.achievements.Possible,
            client.achievements.Accomplished
        ),
        (5, 0)
    );

    let ids = |list: &S_LOAD_ACHIEVEMENT_LIST| {
        let mut ids: Vec<_> = list.Achievements.iter().map(|entry| entry.Id).collect();
        ids.sort_unstable();
        ids
    };
    client
        .send(C_CHAT {
            Message: "/@level 2".into(),
            Channel: 0,
        })
        .await;
    let list = client.receive_next::<S_LOAD_ACHIEVEMENT_LIST>().await;
    assert_eq!(ids(&list), [52]);

    // A death counts once the character revives; it pays the reward and completes the
    // achievement that needs both.
    client
        .send(C_CHAT {
            Message: "/@killme".into(),
            Channel: 0,
        })
        .await;
    client.receive_next::<S_SHOW_DEAD_UI>().await;
    client.send(C_REVIVE_NOW::default()).await;
    let list = client.receive_next::<S_LOAD_ACHIEVEMENT_LIST>().await;
    assert_eq!(ids(&list), [1, 52, 1997]);
    assert_eq!((list.Accomplished, list.LaurelPoints), (3, 70));
    client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;

    // An abnormality counts per abnormality ID: the check needs it once, the counter twice.
    let gm = |line: &str| C_CHAT {
        Message: line.into(),
        Channel: 0,
    };
    client.send(gm("/@abnormality 429017 1000")).await;
    let progress = client.receive_next::<S_UPDATE_ACHIEVEMENT_PROGRESS>().await;
    let counted = &progress.Achievements[0];
    assert_eq!(
        (
            counted.Id,
            counted.Requirements[0].Type,
            counted.Requirements[0].Value
        ),
        (5, 1, 1)
    );
    let popup = client.receive_next::<S_ACCOMPLISH_ACHIEVEMENT>().await;
    assert_eq!(
        popup
            .Achievements
            .iter()
            .map(|entry| (entry.Id, entry.New))
            .collect::<Vec<_>>(),
        [(6, true)]
    );
    let list = client.receive_next::<S_LOAD_ACHIEVEMENT_LIST>().await;
    assert_eq!(ids(&list), [1, 6, 52, 1997]);

    // Achievement 6 unlocked title 77.
    client.send(C_APPLY_TITLE { Title: 77 }).await;
    let applied = client.receive_next::<S_APPLY_TITLE>().await;
    assert_eq!(applied.Title, 77);
    // It cannot be refreshed, so it has to end first.
    client.send(gm("/@abnormality_off 429017")).await;
    client.send(gm("/@abnormality 429017 1000")).await;
    let list = client.receive_next::<S_LOAD_ACHIEVEMENT_LIST>().await;
    assert_eq!(ids(&list), [1, 5, 6, 52, 1997]);

    drop(client);
    server.await.unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.money(1).unwrap(), money_before + 100);
    assert!(
        store
            .items(1, tera_database::Container::Inventory)
            .unwrap()
            .iter()
            .any(|item| item.template == 500)
    );
    assert_eq!(store.achievement_events(1).unwrap()[&(1001, 0)], 1);
    assert_eq!(store.title(1).unwrap(), 77);
}

#[tokio::test]
async fn a_parcel_reaches_the_other_character_with_the_attached_items() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
             VALUES (1,777,0,0,5),(1,888,0,1,1);",
        )
        .unwrap();
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{},"untradable":[888]}"#,
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let stacks = |db: &Database| {
        let items = db.lock().items(1, tera_database::Container::Inventory);
        items
            .unwrap()
            .into_iter()
            .map(|item| (item.db_id as u64, item.template, item.amount))
            .collect::<Vec<_>>()
    };
    let (plain, bound) = (stacks(&db)[0].0, stacks(&db)[1].0);

    alice
        .send(C_REQUEST_CONTRACT {
            Type: 8,
            ..Default::default()
        })
        .await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 8);
    let attach = |stack: u64, item: u32, amount: u32| C_SET_SEND_PARCEL_ITEM {
        ContractId: contract.Id,
        DbId: stack,
        ItemId: item,
        Amount: amount,
    };
    let letter = |to: &str| C_SEND_PARCEL {
        Recipient: to.into(),
        Title: "Supplies".into(),
        Body: "For the road".into(),
        ContractId: contract.Id,
    };
    let message = |name: &str| tera_protocol::sysmsg::format(name, &[]);

    // An item that cannot be passed on is refused when attached.
    alice.send(attach(bound, 888, 1)).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_CANNOT_PARCEL_THISITEM"));
    // So is more than the stack holds, and nothing leaves the bag.
    alice.send(attach(plain, 777, 6)).await;
    alice.send(letter("Boris")).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_CANNOT_PARCEL_THISITEM"));
    alice.send(attach(plain, 777, 2)).await;
    for (to, answer) in [
        ("Nobody", "SMT_CANNOT_SENDPARCEL_NO_RECEIVER"),
        ("Alice", "SMT_CANNOT_SENDPARCEL_MYSELF"),
    ] {
        alice.send(letter(to)).await;
        let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
        assert_eq!(refused.Message, message(answer));
    }
    assert_eq!(stacks(&db), [(plain, 777, 5), (bound, 888, 1)]);

    alice.send(letter("boris")).await;
    let sent = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(sent.Message, message("SMT_SENDPARCEL_SUCCESS"));
    let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (8, contract.Id));
    assert_eq!(stacks(&db), [(plain, 777, 3), (bound, 888, 1)]);

    let waiting = boris.receive_next::<S_PARCEL_READ_RECV_STATUS>().await;
    assert_eq!((waiting.Unread, waiting.ReadUnclaimed), (1, 0));
    let parcel = db.lock().list_parcels(2).unwrap().remove(0);
    assert_eq!(
        (parcel.sender.as_str(), parcel.title.as_str()),
        ("Alice", "Supplies")
    );
    assert_eq!((parcel.item_id, parcel.item_amount), (777, 2));
    // The contract ended with the parcel, so a repeated send does nothing.
    alice.send(letter("Boris")).await;
    alice.send(C_LIST_PARCEL::default()).await;
    alice.receive_next::<S_LIST_PARCEL>().await;
    assert_eq!(db.lock().list_parcels(2).unwrap().len(), 1);
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn bound_gear_evolves_for_its_price_and_materials() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(
        "INSERT INTO inventory_items(character_id,item_id,container,slot,amount,soulbound)
         VALUES (1,19698,0,0,1,0),(1,98523,0,1,2,0);
         UPDATE characters SET money = 15000 WHERE id = 1;",
    )
    .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let bag = |db: &Database| {
        let items = db.lock().items(1, tera_database::Container::Inventory);
        items
            .unwrap()
            .into_iter()
            .map(|item| (item.template, item.amount))
            .collect::<Vec<_>>()
    };
    let gear = db
        .lock()
        .items(1, tera_database::Container::Inventory)
        .unwrap()[0]
        .db_id as u64;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 89,
            ..Default::default()
        })
        .await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 89);
    let register = C_REGISTER_EVOLUTION_ITEM {
        ContractId: contract.Id,
        DbId: gear,
        ItemId: 19698,
    };
    let request = |item: i32| C_REQUEST_EVOLUTION {
        ContractId: contract.Id,
        DbId: gear,
        ItemId: item,
    };
    let message = |name: &str| tera_protocol::sysmsg::format(name, &[]);

    // This evolution takes only gear bound to its owner.
    alice.send(register.clone()).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_INVALID_ENCHANT_ITEM"));
    sql.execute_batch("UPDATE inventory_items SET soulbound = 1 WHERE item_id = 19698")
        .unwrap();
    alice.send(register).await;
    let shown = alice.receive_next::<S_REGISTER_EVOLUTION_ITEM>().await;
    assert_eq!((shown.ResultItemId, shown.Price), (19699, 10_000));
    assert_eq!(
        (shown.Materials[0].Id, shown.Materials[0].Amount),
        (98523, 1)
    );
    alice
        .send(C_UNREGISTER_EVOLUTION_ITEM {
            ContractId: contract.Id,
            DbId: gear,
            ItemId: 19698,
        })
        .await;
    let removed = alice.receive_next::<S_UNREGISTER_EVOLUTION_ITEM>().await;
    assert_eq!((removed.DbId, removed.ItemId), (gear, 19698));

    // Damaged gear must be repaired first.
    sql.execute_batch(
        "INSERT INTO item_upgrades (instance,damaged)
         SELECT db_id,1 FROM inventory_items WHERE item_id = 19698",
    )
    .unwrap();
    alice.send(request(19698)).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_DAMAGE_CANT_UPGRADE"));
    sql.execute_batch("DELETE FROM item_upgrades").unwrap();

    alice.send(request(19698)).await;
    let result = alice.receive_next::<S_RESULT_EVOLUTION>().await;
    assert_eq!((result.Result, result.ResultItemId), (1, 19699));
    alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!(bag(&db), [(19699, 1), (98523, 1)]);
    assert_eq!(db.lock().money(1).unwrap(), 5_000);

    // The next step costs more than is left: nothing changes.
    alice.send(request(19699)).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_NOT_ENOUGH_MONEY"));
    assert_eq!(bag(&db), [(19699, 1), (98523, 1)]);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn inventory_slots_are_bought_with_gold_or_tickets_and_earned_by_level() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    file(
        "inventory_expansion.json",
        r#"[{"Id":1,"Container":0,"Tickets":false,"Cost":15000},
            {"Id":2,"Container":0,"Tickets":false,"Cost":30000},
            {"Id":3,"Container":0,"Tickets":true,"Cost":1},
            {"Id":4,"Container":0,"Tickets":true,"Cost":1},
            {"Id":5,"Container":0,"Tickets":true,"Cost":1},
            {"Id":6,"Container":0,"Tickets":true,"Cost":1}]"#,
    );
    file(
        "item_use.json",
        r#"[{"TemplateId":99202,"Category":"service","CombatItemType":"INC_INVEN_SLOT"}]"#,
    );
    file(
        "achievements.json",
        r#"[{"Id":56,"Classes":"common","Active":true,"ExtraSlots":true,
             "Conditions":[{"Id":0,"Template":4002,"Param":2,"Value":2}]}]"#,
    );
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(
        "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
         VALUES (1,99202,0,0,1);
         UPDATE characters SET money = 20000 WHERE id = 1;",
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // Reaching the level of the achievement adds eight slots to the forty of a new bag.
    alice
        .send(C_CHAT {
            Message: "/@level 2".into(),
            Channel: 0,
        })
        .await;
    alice.receive_next::<S_ACCOMPLISH_ACHIEVEMENT>().await;
    assert_eq!(alice.receive_next::<S_ITEMLIST>().await.Size, 48);

    // One confirmed contract: its messages, then the bag when it grew.
    async fn confirm(client: &mut TestClient, cost: i32) -> i32 {
        client
            .send(C_REQUEST_CONTRACT {
                Type: 37,
                ..Default::default()
            })
            .await;
        // Without this reply the client never asks for a second contract.
        let reply = client.receive_next::<S_REPLY_REQUEST_CONTRACT>().await;
        assert_eq!(reply.Type, 37);
        let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
        assert_eq!(contract.Type, 37);
        client
            .send(C_EXPAND_INVEN_POCKET {
                ContractId: contract.Id,
                Pocket: 0,
                CostType: cost,
            })
            .await;
        contract.Id
    }
    let message = |name: &str, values: &[(&str, &str)]| tera_protocol::sysmsg::format(name, values);
    let (tickets, gold) = (0, 1);

    let contract = confirm(&mut alice, gold).await;
    let done = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    let grown = message("SMT_INVEN_EXTENSION_SUCCESS", &[("SlotCount", "56")]);
    assert_eq!(done.Message, grown);
    let bought = alice.receive_next::<S_INVEN_USERDATA>().await;
    assert_eq!(bought.BoughtInventoryExpansions, 1);
    let bag = alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!((bag.Size, bag.Money), (56, 5_000));
    let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (37, contract));

    // The second money step costs more than is left; a ticket still works.
    confirm(&mut alice, gold).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_INVEN_NOT_ENOUGH_MONEY", &[]));
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    confirm(&mut alice, tickets).await;
    let bag = alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!((bag.Size, bag.Money, bag.Items.len()), (64, 5_000, 0));
    confirm(&mut alice, tickets).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    let unpaid = message("SMT_INVEN_EXTENSION_FAILED_MONEY", &[]);
    assert_eq!(refused.Message, unpaid);
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    // A closed contract buys nothing.
    alice
        .send(C_EXPAND_INVEN_POCKET {
            ContractId: contract,
            Pocket: 0,
            CostType: gold,
        })
        .await;
    drop(alice);
    server.await.unwrap();
    let slots = db
        .lock()
        .container_slots(1, tera_database::Container::Inventory);
    assert_eq!(slots.unwrap(), 64);
}
