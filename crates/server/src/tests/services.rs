// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

async fn select_first(
    db: &persistence::Database,
    players: online::Players,
) -> std::io::Result<Option<world::Visit>> {
    world::Visit::select(
        db.clone(),
        players,
        party::Parties::default(),
        Arc::default(),
        Arc::default(),
        "first".into(),
        &frame(opcode::C_SELECT_USER, &1i32.to_le_bytes()).unwrap(),
    )
    .await
}

#[tokio::test]
async fn travel_clears_old_interactions_before_topology_acknowledgement() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let catalog = rules(
        &dir,
        r#"{"GatheringNodes":[{
        "Id":4,"TemplateId":90,"Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},
        "Reward":{"ItemId":500,"Amount":2},"PrepareMs":350,"RespawnMs":1800
    }]}"#,
    );
    let mut visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    visit.gathering = gathering::Gathering::load(db.clone(), &catalog, 1, 5)
        .await
        .unwrap();
    let frames = visit
        .gathering
        .spawn_ready(tokio::time::Instant::now())
        .unwrap();
    let node = S_SPAWN_COLLECTION::decode(&frames[0]).unwrap();
    let pick = C_COLLECTION_PICKSTART {
        GameId: node.GameId,
    }
    .encode()
    .unwrap();
    let started = gathering::dispatch(&mut visit, opcode::C_COLLECTION_PICKSTART, &pick).unwrap();
    assert_eq!(started.len(), 1);
    assert!(visit.gathering.deadline().is_some());
    visit.enchant_contract = Some((11, 42));
    visit.companion_tick = Some(tokio::time::Instant::now());
    let owner = visit.game_id();
    let first = visit.dialogs.read_document(owner, 1, 2).unwrap();
    let page = S_DIALOG::decode(&first[0]).unwrap();
    // A document page has no speaker, uses the item dialog type (#29), and provides an explicit
    // close button with `AutoClose` so clicking it closes the window and sends `C_DIALOG`.
    assert_eq!(
        (
            page.GameId,
            page.Type,
            page.Key1,
            page.TextId,
            page.AutoClose
        ),
        (0, 4, 1, 2, true)
    );
    assert_eq!(page.Buttons.len(), 1);
    assert_eq!((page.Buttons[0].Index, page.Buttons[0].Type), (1, 1));
    let id = page.Id;
    visit.teleport_to(5, [16260.0, 1253.0, -4410.0], 0).unwrap();
    assert!(visit.gathering.deadline().is_none());
    assert!(visit.enchant_contract.is_none());
    assert!(visit.companion_tick.is_none());
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    let second = visit.dialogs.read_document(owner, 1, 2).unwrap();
    assert_eq!(second.len(), 1, "no stale document close after reentry");
    assert_ne!(S_DIALOG::decode(&second[0]).unwrap().Id, id);
}

#[tokio::test]
async fn failed_character_setup_releases_only_its_own_reservation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let db = test_store(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(
        "CREATE TRIGGER reject_starter BEFORE INSERT ON inventory_items
        BEGIN SELECT RAISE(ABORT, 'starter insertion failed'); END;",
    )
    .unwrap();
    assert!(select_first(&db, Default::default()).await.is_err());
    sql.execute_batch("DROP TRIGGER reject_starter").unwrap();
    let visit = select_first(&db, Default::default())
        .await
        .unwrap()
        .unwrap();
    assert!(!visit.entered());
    assert!(
        select_first(&db, Default::default())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        select_first(&db, Default::default())
            .await
            .unwrap()
            .is_none()
    );
    // An unacknowledged initial selection has no live world snapshot to save.
    db.lock().save_vitals(1, 21, 12).unwrap();
    drop(visit);
    let selected = db.lock().select("first", 1).unwrap().unwrap();
    assert_eq!((selected.character.Hp, selected.character.Mp), (21, 12));
    db.lock().release(1);
}

#[tokio::test]
async fn disconnect_during_transfer_preserves_live_pools_and_destination() {
    verify_departure(false).await;
    verify_departure(true).await;
}

async fn verify_departure(during_script: bool) {
    let db = test_store(Path::new(":memory:"));
    let players = online::Players::default();
    let mut visit = select_first(&db, players.clone()).await.unwrap().unwrap();
    visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    {
        let mut online = players.lock();
        let player = online.players.get_mut(&1).unwrap();
        player.hp = 41;
        player.mp = 17;
    }
    let destination = [111.0, 222.0, 333.0];
    db.lock().save_location(1, 13, destination, 45).unwrap();
    if during_script {
        visit
            .work_objects
            .schedule_departure(1, 13, destination, 45);
        assert!(visit.entered());
    } else {
        visit.teleport_to(13, destination, 45).unwrap();
        assert!(!visit.entered());
    }
    drop(visit);
    assert!(!players.lock().players.contains_key(&1));
    let mut store = db.lock();
    let selected = store.select("first", 1).unwrap().unwrap();
    assert_eq!((selected.character.Hp, selected.character.Mp), (41, 17));
    assert_eq!(
        (selected.zone, selected.xyz, selected.heading),
        (13, destination, 45)
    );
    store.release(1);
}

#[tokio::test]
async fn crests_parcels_web_shop_and_unstuck_persist_and_roundtrip() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let parcel_id = db
        .lock()
        .create_parcel(1, "GM", "Welcome", "Starter gift", 500, 777, 2)
        .unwrap();
    // Start outside the village zone so the village teleport changes zones.
    assert!(
        db.lock()
            .save_location(1, 13, [100.0, 200.0, 300.0], 0)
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
    assert_eq!(contract.Type, crate::ingame_store::CONTRACT_TYPE);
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
            Type: crate::ingame_store::CONTRACT_TYPE,
            Id: contract.Id,
            ..Default::default()
        })
        .await;
    let closed = client.receive::<S_CANCEL_CONTRACT>().await;
    assert_eq!(
        (closed.Type, closed.Id),
        (crate::ingame_store::CONTRACT_TYPE, contract.Id)
    );

    client.send(C_TELEPORT_TO_VILLAGE::default()).await;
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
    // The village teleport stored the village zone with its coordinates.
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
            Message: "!level 2".into(),
            Channel: 0,
        })
        .await;
    let list = client.receive_next::<S_LOAD_ACHIEVEMENT_LIST>().await;
    assert_eq!(ids(&list), [52]);

    // A death counts once the character revives; it pays the reward and completes the
    // achievement that needs both.
    client
        .send(C_CHAT {
            Message: "!killme".into(),
            Channel: 0,
        })
        .await;
    client.receive_next::<S_SHOW_REVIVE_UI>().await;
    client.send(C_REVIVE_NOW::default()).await;
    let list = client.receive_next::<S_LOAD_ACHIEVEMENT_LIST>().await;
    assert_eq!(ids(&list), [1, 52, 1997]);
    assert_eq!((list.Accomplished, list.LaurelPoints), (3, 70));

    // An abnormality counts per abnormality ID: the check needs it once, the counter twice.
    let gm = |line: &str| C_CHAT {
        Message: line.into(),
        Channel: 0,
    };
    client.send(gm("!abnormality 429017 1000")).await;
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
    client.send(gm("!abnormality 429017 1000")).await;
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
