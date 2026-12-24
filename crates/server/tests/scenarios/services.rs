// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// `C_REQUEST_CONTRACT` type that opens the native TERA Store.
const TERA_STORE_CONTRACT: i32 = 63;

#[tokio::test]
async fn parcels_web_shop_and_unstuck_persist_and_roundtrip() {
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

    // 1. Native Mail / Parcel UI: list, open, claim money + item, delete.
    assert_eq!((client.mail.Unread, client.mail.ReadUnclaimed), (1, 0));
    client
        .send(C_REQUEST_CONTRACT {
            Type: 8,
            ..Default::default()
        })
        .await;
    let mailbox = client.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    client.send(C_LIST_PARCEL::default()).await;
    let list = client.receive::<S_LIST_PARCEL_EX>().await;
    assert_eq!((list.Total, list.Pages), (1, 1));
    let entry = &list.Parcels[0];
    assert_eq!(
        (entry.Id, entry.Title.as_str(), entry.Money),
        (parcel_id, "Welcome", 500)
    );
    assert_eq!((entry.Items[0].Item, entry.Items[0].Amount), (777, 2));

    client.send(C_SHOW_PARCEL_MESSAGE { Id: parcel_id }).await;
    let msg = client.receive::<S_SHOW_PARCEL_MESSAGE>().await;
    assert_eq!((msg.Id, msg.Body.as_str()), (parcel_id, "Starter gift"));
    let counters = client.receive::<S_PARCEL_READ_RECV_STATUS>().await;
    assert_eq!((counters.Unread, counters.ReadUnclaimed), (0, 1));

    client
        .send(C_RECV_PARCEL {
            ContractId: mailbox,
            Id: parcel_id,
        })
        .await;
    let recvd = client.receive::<S_RECV_PARCEL>().await;
    assert!(recvd.Success && recvd.Id == parcel_id);
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!((bag.Items[0].Id, bag.Items[0].Amount), (777, 2));
    client.receive_next::<S_PARCEL_READ_RECV_STATUS>().await;

    client
        .send(C_DELETE_PARCEL {
            Ids: vec![ParcelIdEntry { Id: parcel_id }],
            ContractId: mailbox,
            SentBox: false,
        })
        .await;
    assert!(client.receive::<S_DELETE_PARCEL>().await.Success);
    client.receive_next::<S_PARCEL_READ_RECV_STATUS>().await;

    // 2. Native TERA Store (contract 63, categories, 3D-preview item IDs, detail, purchase, close).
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
    put(
        &temp,
        "achievements.json",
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
    );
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
    let again = register.clone();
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

    // Unidentified gear must be identified first.
    sql.execute_batch(
        "INSERT INTO item_traits (instance,unidentified)
         SELECT db_id,1 FROM inventory_items WHERE item_id = 19698",
    )
    .unwrap();
    alice.send(again).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_CANT_ENCHANT_UNIDENTIFY_ITEM"));
    alice.send(request(19698)).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_CANT_ENCHANT_UNIDENTIFY_ITEM"));
    assert_eq!(bag(&db)[0], (19698, 1));
    sql.execute_batch("DELETE FROM item_traits").unwrap();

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
    let file = |name: &str, text: &str| put(&temp, name, text);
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

#[tokio::test]
async fn a_trainer_without_a_title_teaches_and_a_title_alone_does_not() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("gameplay.json"),
        r#"{"Npcs":[
            {"Npc":{"HuntingZoneId":63,"TemplateId":1093},"Name":"Trainer",
             "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
             "Spawns":[{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}]},
            {"Npc":{"HuntingZoneId":231,"TemplateId":1026},"Name":"Skilled Explorer",
             "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
             "Spawns":[{"ZoneId":5,"X":16250.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let (mut taught, mut windows) = (Vec::new(), Vec::new());
    let people = [
        client.receive_next::<S_SPAWN_NPC>().await,
        client.receive_next::<S_SPAWN_NPC>().await,
    ];
    for npc in people {
        let contact = C_NPC_CONTACT { GameId: npc.GameId };
        client.send(contact).await;
        let answers = client.frames_so_far().await;
        let menus = answers.iter().filter_map(|frame| {
            let opcode = tera_protocol::field_u16(frame, 2).unwrap();
            (opcode == opcode::S_DIALOG).then(|| S_DIALOG::decode(frame).unwrap())
        });
        for menu in menus {
            let mut entries = menu.Buttons.iter();
            let Some(entry) = entries.find(|entry| entry.Text == "Tactics & Skills") else {
                continue;
            };
            taught.push(npc.TemplateId);
            let answer = C_DIALOG {
                Id: menu.Id,
                Index: entry.Index,
                ..Default::default()
            };
            client.send(answer).await;
            windows.push(client.receive_next::<S_REQUEST_CONTRACT>().await);
        }
    }
    assert_eq!(taught, [1093]);

    // The client opens the window by the contract and asks for the skills with its number.
    let window = &windows[0];
    assert_eq!(window.Type, 27);
    assert!(
        window.Id > 0,
        "the client asks for nothing without a number"
    );
    let ask = frame(opcode::C_SKILL_LEARN_LIST, &window.Id.to_le_bytes()).unwrap();
    client.write(ask).await;
    client.receive_next::<S_SKILL_LEARN_LIST>().await;

    // A cancellation of another window leaves this one open; walking away closes it, once.
    let cancel = |id| C_CANCEL_CONTRACT { Type: 27, Id: id };
    client.send(cancel(window.Id - 1)).await;
    let is_closed =
        |frame: &Vec<u8>| tera_protocol::field_u16(frame, 2).unwrap() == opcode::S_CANCEL_CONTRACT;
    assert!(!client.frames_so_far().await.iter().any(is_closed));
    client
        .send(C_PLAYER_LOCATION {
            X: 16_790.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16_790.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    let closed = client.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (27, window.Id));
    client.send(cancel(window.Id)).await;
    assert!(!client.frames_so_far().await.iter().any(is_closed));
    drop(client);
    server.await.unwrap();
}

/// What the client keeps on the server comes back at the next login, and garbage in the database
/// keeps nobody out.
#[tokio::test]
async fn windows_chat_tabs_and_buff_settings_outlast_a_logout() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let catalog = Arc::new(RuntimeCatalog::default());
    let (address, server) = host_test_world(db, catalog, None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // A new account hears that there is nothing, and has its usual tabs.
    alice.send(C_REQUEST_CLIENT_UI_SETTING::default()).await;
    let windows = alice.receive_next::<S_REPLY_CLIENT_UI_SETTING>().await;
    assert!(windows.Windows.is_empty());
    alice
        .send(C_REQUEST_CLIENT_CHAT_OPTION_SETTING::default())
        .await;
    let chat = alice
        .receive_next::<S_REPLY_CLIENT_CHAT_OPTION_SETTING>()
        .await;
    assert!(chat.Success && chat.Tabs.is_empty());

    alice
        .send(C_SAVE_CLIENT_UI_SETTING {
            Windows: vec![SavedWindowEntry {
                Name: "Chat2".into(),
                Moved: true,
                X: 0.5,
                Y: 0.25,
            }],
            AccountId: 0,
        })
        .await;
    assert!(
        alice
            .receive_next::<S_SAVE_CLIENT_UI_SETTING>()
            .await
            .Success
    );
    let tab = ChatTabEntry {
        Channels: vec![ChatTabChannelEntry { Channel: 1 }],
        Name: "Party".into(),
        Id: 4,
        ..Default::default()
    };
    alice
        .send(C_SAVE_CLIENT_CHAT_OPTION_SETTING {
            Tabs: vec![tab.clone()],
            ..Default::default()
        })
        .await;
    assert!(
        alice
            .receive_next::<S_SAVE_CLIENT_CHAT_OPTION_SETTING>()
            .await
            .Success
    );
    alice
        .send(C_SAVE_CUSTOM_ABNORMALITY_INDICATOR_OPTION {
            Data: vec![1, 2, 3],
            Part: 1,
            ..Default::default()
        })
        .await;
    alice
        .send(C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION { Part: 1 })
        .await;
    alice
        .receive_next::<S_RESPONSE_CUSTOM_ABNORMALITY_INDICATOR_OPTION>()
        .await;
    drop(alice);
    tokio::time::sleep(Duration::from_millis(300)).await;

    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(C_REQUEST_CLIENT_UI_SETTING::default()).await;
    let windows = alice
        .receive_next::<S_REPLY_CLIENT_UI_SETTING>()
        .await
        .Windows;
    assert_eq!(
        (windows[0].Name.as_str(), windows[0].X, windows[0].Y),
        ("Chat2", 0.5, 0.25)
    );
    alice
        .send(C_REQUEST_CLIENT_CHAT_OPTION_SETTING::default())
        .await;
    let chat = alice
        .receive_next::<S_REPLY_CLIENT_CHAT_OPTION_SETTING>()
        .await;
    assert_eq!(chat.Tabs, [tab]);
    alice
        .send(C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION { Part: 1 })
        .await;
    let buffs = alice
        .receive_next::<S_RESPONSE_CUSTOM_ABNORMALITY_INDICATOR_OPTION>()
        .await;
    assert_eq!(buffs.Data, [1, 2, 3]);
    drop(alice);
    tokio::time::sleep(Duration::from_millis(300)).await;

    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "UPDATE account_client_options SET data=x'FFFFFFFFFFFFFFFFFFFF';
             UPDATE character_client_options SET data=x'00';",
        )
        .unwrap();
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(C_REQUEST_CLIENT_UI_SETTING::default()).await;
    alice
        .send(C_REQUEST_CLIENT_CHAT_OPTION_SETTING::default())
        .await;
    alice
        .send(C_REQUEST_CUSTOM_ABNORMALITY_INDICATOR_OPTION { Part: 1 })
        .await;
    let windows = alice.receive_next::<S_REPLY_CLIENT_UI_SETTING>().await;
    let chat = alice
        .receive_next::<S_REPLY_CLIENT_CHAT_OPTION_SETTING>()
        .await;
    let buffs = alice
        .receive_next::<S_RESPONSE_CUSTOM_ABNORMALITY_INDICATOR_OPTION>()
        .await;
    assert!(windows.Windows.is_empty() && buffs.Data.is_empty());
    assert!(chat.Success && chat.Tabs.is_empty());
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn buttons_of_missing_systems_say_so() {
    let (address, server) = start_test_world(None).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let unavailable = tera_protocol::sysmsg::format("SMT_CANNOT_USE_SERVICE", &[]);
    let told = |frames: Vec<Vec<u8>>| {
        let messages = frames
            .iter()
            .filter(|frame| field_u16(frame, 2).unwrap() == S_SYSTEM_MESSAGE::OPCODE)
            .map(|frame| S_SYSTEM_MESSAGE::decode(frame).unwrap().Message);
        messages.filter(|message| *message == unavailable).count()
    };
    // What the client sends by itself gets no message, and one click gets one.
    alice.write(frame(opcode::C_CHECK_RTT, &[]).unwrap()).await;
    assert_eq!(told(alice.frames_so_far().await), 0);
    for request in [
        opcode::C_REQUEST_PVE_RANKING,
        opcode::C_REQUEST_USER_PVE_RANKING,
        opcode::C_REQUEST_PVP_RANKING,
    ] {
        alice.write(frame(request, &[]).unwrap()).await;
    }
    assert_eq!(told(alice.frames_so_far().await), 1);
    assert_eq!(told(boris.frames_so_far().await), 0);

    // Contracts of missing systems: the client may ask for the next one, the player is told, and
    // nothing else happens. Whoever answers one deletes its row in `services/unavailable.tsv`.
    let missing = tera_assets::unavailable();
    let missing = Vec::from_iter(missing.iter().filter_map(|row| row.contract));
    for &kind in &missing {
        boris
            .send(C_REQUEST_CONTRACT {
                Name: "Alice".into(),
                Type: kind,
                ..Default::default()
            })
            .await;
        let answer = boris.receive_next::<S_REPLY_REQUEST_CONTRACT>().await;
        assert_eq!(answer.Type, kind);
        for frame in boris.frames_so_far().await {
            let code = field_u16(&frame, 2).unwrap();
            assert_ne!(code, S_REQUEST_CONTRACT::OPCODE, "{kind}");
            assert_ne!(code, S_BEGIN_THROUGH_ARBITER_CONTRACT::OPCODE, "{kind}");
            if code == S_SYSTEM_MESSAGE::OPCODE {
                let message = S_SYSTEM_MESSAGE::decode(&frame).unwrap().Message;
                assert_eq!(message, unavailable, "{kind}");
            }
        }
    }
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    boris
        .send(C_REQUEST_CONTRACT {
            Type: missing[0],
            ..Default::default()
        })
        .await;
    assert_eq!(told(boris.frames_so_far().await), 1);
    drop((alice, boris));
    server.await.unwrap();
}
