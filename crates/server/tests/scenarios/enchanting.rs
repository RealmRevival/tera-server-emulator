// SPDX-License-Identifier: AGPL-3.0-only
//! Enchanting (contract 88) and repair (contract 95) with the curated chances and costs.
use super::*;
use tera_protocol::sysmsg;

/// Weapons of rows with a certain, a costly, an unknown and a partly known enchant, one
/// without a row, and a ring.
const ITEMS: &str = r#"{"equipment":{},"cooldowns":{},
    "categories":{"299011":"dual","299012":"dual","299013":"dual","299014":"dual","299015":"dual","299016":"ring","299017":"dual"},
    "enchant_rows":{"299011":10100,"299012":1117,"299013":1125,"299014":1103,"299016":10100,"299017":11207},
    "enchant_limits":{"10100":12,"1117":15,"1125":9,"1103":15,"11207":0},
    "repair_rows":{"299012":1117}}"#;

fn catalog(temp: &tempfile::TempDir) -> Arc<RuntimeCatalog> {
    put(temp, "item_metadata.json", ITEMS);
    Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap())
}

async fn open(client: &mut TestClient, kind: i32) -> S_REQUEST_CONTRACT {
    client
        .send(C_REQUEST_CONTRACT {
            Type: kind,
            ..Default::default()
        })
        .await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, kind);
    contract
}

async fn register(client: &mut TestClient, contract: i32, db_id: u64, item: i32) {
    client
        .send(C_REGISTER_ENCHANT_ITEM {
            ContractId: contract,
            DbId: db_id,
            ItemId: item,
        })
        .await;
}

async fn attempt(client: &mut TestClient, contract: i32, db_id: u64, item: i32) {
    client
        .send(C_REQUEST_ENCHANT {
            ContractId: contract,
            DbId: db_id,
            ItemId: item,
        })
        .await;
}

/// Takes the weapon `db_id` off, enchants it by one level and wears it again; returns the stats
/// with it. Its row must make the attempt certain.
pub(super) async fn enchant_worn_weapon(
    client: &mut TestClient,
    db_id: u64,
    item: u32,
) -> S_PLAYER_STAT_UPDATE {
    let contract = open(client, 88).await;
    client
        .send(C_UNEQUIP_ITEM {
            GameId: contract.SenderId,
            ProfileSlot: 1,
            InvenSlot: u32::MAX,
            ..Default::default()
        })
        .await;
    client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    register(client, contract.Id, db_id, item as i32).await;
    attempt(client, contract.Id, db_id, item as i32).await;
    let result = client.receive_next::<S_RESULT_ENCHANT>().await;
    assert_eq!(result.Result, 1);
    client
        .send(C_USE_ITEM {
            OwnerId: contract.SenderId,
            ItemId: item,
            DbId: db_id,
            ..Default::default()
        })
        .await;
    client.receive_next::<S_PLAYER_STAT_UPDATE>().await
}

#[tokio::test]
async fn enchanting_refuses_unfit_items_and_takes_its_costs() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (100,1,299011,0,0,1,0),(101,1,299011,14,1,1,0),(102,1,299016,0,1,1,0),(103,1,299011,0,2,1,12),
                    (104,1,299011,0,3,1,3),(105,1,299013,0,4,1,0),(106,1,299014,0,5,1,10),(107,1,299015,0,6,1,0),
                    (108,1,299011,0,7,1,4),(109,1,299012,0,8,1,0),(110,1,94101,0,9,12,0),
                    (111,1,89768,0,10,4,0),(112,1,299017,0,11,1,0),(113,1,21353,0,12,2,0),(200,2,299011,0,0,1,0);
             INSERT INTO item_upgrades (instance,damaged) VALUES (104,1);",
        )
        .unwrap();
    let (address, server) = host_test_world(db.clone(), catalog(&temp), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let id = open(&mut alice, 88).await.Id;
    for (db_id, item, refusal) in [
        (200, 299011, "SMT_INVALID_ENCHANT_ITEM"),
        (100, 299012, "SMT_INVALID_ENCHANT_ITEM"),
        (102, 299016, "SMT_INVALID_ENCHANT_ITEM"),
        (101, 299011, "SMT_CANT_ENCHANTER_EQUIPPED_ITEM"),
        (103, 299011, "SMT_CANT_ENCHANT_BECAUSE_ENCAHNT_LIMIT"),
        // Without a source for the costs, or without a row at all.
        (105, 299013, "SMT_INVALID_MATERIAL_ENCHANT"),
        (106, 299014, "SMT_INVALID_MATERIAL_ENCHANT"),
        (107, 299015, "SMT_INVALID_MATERIAL_ENCHANT"),
        // A row that allows no level, although it has a certain first step.
        (112, 299017, "SMT_INVALID_MATERIAL_ENCHANT"),
    ] {
        register(&mut alice, id, db_id, item).await;
        assert_eq!(heard(&mut alice).await, text(refusal), "item {db_id}");
    }

    register(&mut alice, id, 100, 299011).await;
    let shown = alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
    assert_eq!(
        (shown.ContractId, shown.DbId, shown.ItemId),
        (id, 100, 299011)
    );
    assert_eq!((shown.Enchant, shown.EnchantMax), (0, 12));
    assert_eq!(
        (shown.Materials[0].Id, shown.Materials[0].Amount),
        (94101, 4)
    );
    let chances: Vec<_> = shown
        .Chances
        .iter()
        .map(|entry| (entry.Type, entry.Chance))
        .collect();
    assert_eq!(chances, [(0, 1.0), (2, 0.0), (6, 1.0)]);
    register(&mut alice, id, 100, 299011).await;
    assert_eq!(heard(&mut alice).await, text("SMT_INVALID_ENCHANT_ITEM"));

    // The start only shows the motion; the request is the attempt.
    alice.send(C_START_ENCHANT { ContractId: id }).await;
    assert_eq!(alice.receive_next::<S_SOCIAL>().await.Animation, 37);
    assert_eq!(boris.receive_next::<S_SOCIAL>().await.Animation, 37);
    attempt(&mut alice, id, 100, 299011).await;
    assert_eq!(
        heard(&mut alice).await,
        sysmsg::format(
            "SMT_ENCHANT_SUCCEED",
            &[("ItemName", "@item:299011?dbid:100?enchantCount:1")]
        )
    );
    assert_eq!(alice.receive_next::<S_SOCIAL>().await.Animation, 20);
    let result = alice.receive_next::<S_RESULT_ENCHANT>().await;
    assert_eq!((result.Result, result.DbId, result.Enchant), (1, 100, 1));
    let next = alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
    assert_eq!((next.DbId, next.Enchant), (100, 1));

    // A second item takes the place of the first. It is damaged, so its attempt fails and ends
    // the contract.
    register(&mut alice, id, 104, 299011).await;
    let left = alice.receive_next::<S_UNREGISTER_ENCHANT_ITEM>().await;
    assert_eq!((left.DbId, left.ItemId), (100, 299011));
    let shown = alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
    assert!(shown.DbId == 104 && shown.Damaged);
    attempt(&mut alice, id, 104, 299011).await;
    assert_eq!(heard(&mut alice).await, text("SMT_DAMAGE_CANT_ENCHANT"));
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, id);

    // So do a missing material, missing money, and an item put on in between.
    let need = sysmsg::format(
        "SMT_CANT_ENCHANT_NEED_SCROLL",
        &[("ItemName", "@item:94101"), ("Amount", "24")],
    );
    for (db_id, item, refusal) in [
        (108, 299011, need),
        (109, 299012, text("SMT_NOT_ENOUGH_MONEY")),
        (100, 299011, text("SMT_CANT_ENCHANTER_EQUIPPED_ITEM")),
    ] {
        let contract = open(&mut alice, 88).await;
        register(&mut alice, contract.Id, db_id, item).await;
        alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
        if db_id == 100 {
            alice
                .send(C_USE_ITEM {
                    OwnerId: contract.SenderId,
                    ItemId: 299011,
                    DbId: 100,
                    ..Default::default()
                })
                .await;
        }
        attempt(&mut alice, contract.Id, db_id, item).await;
        assert_eq!(heard(&mut alice).await, refusal);
        let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
        assert_eq!((closed.Type, closed.Id), (88, contract.Id));
        attempt(&mut alice, contract.Id, db_id, item).await;
        ping(&mut alice).await;
    }

    // An item taken out of the window cannot be enchanted.
    let id = open(&mut alice, 88).await.Id;
    register(&mut alice, id, 101, 299011).await;
    let shown = alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
    assert_eq!(shown.DbId, 101, "the other weapon came off");
    alice
        .send(C_UNREGISTER_ENCHANT_ITEM {
            ContractId: id,
            DbId: 101,
            ItemId: 299011,
        })
        .await;
    let left = alice.receive_next::<S_UNREGISTER_ENCHANT_ITEM>().await;
    assert_eq!((left.ContractId, left.DbId), (id, 101));
    attempt(&mut alice, id, 101, 299011).await;
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, id);

    drop(alice);
    drop(boris);
    server.await.unwrap();
    let store = db.lock();
    let level = |id| store.item(1, id).unwrap().unwrap().enchant;
    assert_eq!([100, 101, 104, 108, 109].map(level), [1, 0, 3, 4, 0]);
    assert_eq!(store.amount_in_bag(1, 94101).unwrap(), 8);
    assert_eq!(store.amount_in_bag(1, 89768).unwrap(), 4);
    assert_eq!(store.money(1).unwrap(), 100_000);
}

#[tokio::test]
async fn failed_attempts_cost_levels_and_damage_items_until_a_repair() {
    const WEAPON: i64 = 100;
    const PRICE: i64 = 20_000_000;
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    let sql = rusqlite::Connection::open(&database).unwrap();
    sql.execute_batch(
        "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount,enchant)
         VALUES (100,1,299012,0,0,1,13),(101,1,299012,0,1,1,13),(102,1,89769,0,2,1000000,0),
                (103,1,89770,0,3,1000000,0),(104,1,98502,0,4,100,0);
         UPDATE characters SET money=1000000000000 WHERE id=1;",
    )
    .unwrap();
    let (address, server) = host_test_world(db.clone(), catalog(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let id = open(&mut alice, 88).await.Id;
    register(&mut alice, id, 100, 299012).await;
    let shown = alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
    assert!(shown.HideChance && shown.Chances.is_empty());
    assert_eq!((shown.LevelLossChance, shown.DamageChance), (0.15, 0.3));
    assert_eq!(shown.Price, PRICE);
    let groups: Vec<_> = shown.Materials.iter().map(|entry| entry.Group).collect();
    assert_eq!(groups, [0, 1], "no alternatives");

    // Real draws: repeat the attempt from +13 until each kind of failure was seen, damage last.
    let mut seen = std::collections::BTreeSet::new();
    let mut attempts = 0;
    let broken = loop {
        attempts += 1;
        assert!(attempts < 2_000, "seen only {seen:?}");
        attempt(&mut alice, id, 100, 299012).await;
        let result = alice.receive_next::<S_RESULT_ENCHANT>().await;
        let next = alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
        let item = db.lock().item(1, WEAPON).unwrap().unwrap();
        let expected = match result.Result {
            1 => (14, 0, false),
            2 => (13, 100, false),
            3 => (12, 100, false),
            4 => (13, 100, true),
            5 => (12, 100, true),
            other => panic!("result {other}"),
        };
        assert_eq!((item.enchant, item.failure_bonus, item.damaged), expected);
        assert_eq!((result.Enchant, next.Enchant), (item.enchant, item.enchant));
        assert_eq!(next.Damaged, item.damaged);
        seen.insert(result.Result);
        if item.damaged && [1, 2, 3, 4, 5].iter().all(|kind| seen.contains(kind)) {
            break item;
        }
        sql.execute_batch(
            "UPDATE inventory_items SET enchant=13 WHERE db_id=100; DELETE FROM item_upgrades;",
        )
        .unwrap();
    };
    // Every attempt had its price, whatever came of it.
    let money = 1_000_000_000_000 - attempts * PRICE;
    assert_eq!(db.lock().money(1).unwrap(), money);
    assert_eq!(
        db.lock().amount_in_bag(1, 89769).unwrap(),
        1_000_000 - attempts as u64 * 18
    );

    attempt(&mut alice, id, 100, 299012).await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!(db.lock().money(1).unwrap(), money);

    let id = open(&mut alice, 95).await.Id;
    let register = |db_id| C_REGISTER_REPAIR_ITEM {
        ContractId: id,
        DbId: db_id,
        ItemId: 299012,
    };
    alice.send(register(101)).await;
    assert_eq!(
        heard(&mut alice).await,
        text("SMT_INVALID_ENCHANT_ITEM"),
        "not damaged"
    );
    alice.send(register(100)).await;
    let shown = alice.receive_next::<S_REGISTER_REPAIR_ITEM>().await;
    assert_eq!((shown.DbId, shown.Enchant), (100, broken.enchant));
    assert_eq!((shown.Price, shown.Materials[0].Id), (2_000_000, 98502));
    let needed = shown.Materials[0].Amount;
    assert_eq!(needed, if broken.enchant == 13 { 20 } else { 15 });
    alice.send(C_START_REPAIR_ITEM { ContractId: id }).await;
    let request = C_REQUEST_REPAIR_ITEM {
        ContractId: id,
        DbId: 100,
        ItemId: 299012,
    };
    alice.send(request.clone()).await;
    alice.expect(opcode::S_INVEN_USERDATA).await;
    let bag = alice.receive::<S_ITEMLIST>().await;
    assert!(!bag.Items[0].Damaged);
    assert_eq!(
        heard(&mut alice).await,
        sysmsg::format(
            "SMT_REPAIR_SUCCESS",
            &[("ItemName", "@item:299012?dbid:100")]
        )
    );
    let result = alice.receive_next::<S_RESULT_REPAIR_ITEM>().await;
    assert!(result.Success && result.DbId == 100);
    let left = alice.receive_next::<S_UNREGISTER_REPAIR_ITEM>().await;
    assert!(left.DbId == 100 && left.CanEnchant && !left.CanEvolve);
    // A repeated request finds no item in the window.
    alice.send(request).await;
    ping(&mut alice).await;

    drop(alice);
    server.await.unwrap();
    let store = db.lock();
    let item = store.item(1, WEAPON).unwrap().unwrap();
    assert_eq!(
        (item.enchant, item.failure_bonus, item.damaged),
        (broken.enchant, broken.failure_bonus, false)
    );
    assert_eq!(store.money(1).unwrap(), money - 2_000_000);
    let left = 100 - u64::from(needed);
    assert_eq!(store.amount_in_bag(1, 98502).unwrap(), left);
}

#[tokio::test]
async fn windows_close_on_request_and_on_death_and_need_a_standing_player() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (100,1,299011,0,0,1,0),(101,1,94101,0,1,12,0),(102,1,299012,0,2,1,12),
                    (103,1,98502,0,3,100,0);
             INSERT INTO item_upgrades (instance,damaged) VALUES (102,1);
             UPDATE characters SET money=1000000000 WHERE id=1;",
        )
        .unwrap();
    let (address, server) = host_test_world(db.clone(), catalog(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let repair = |id| C_REQUEST_REPAIR_ITEM {
        ContractId: id,
        DbId: 102,
        ItemId: 299012,
    };
    for kind in [88, 95] {
        // A running player is refused; one who has stopped is not.
        move_to(&mut alice, 16260.0).await;
        alice
            .send(C_REQUEST_CONTRACT {
                Type: kind,
                ..Default::default()
            })
            .await;
        assert_eq!(
            heard(&mut alice).await,
            text("SMT_CANNOT_CONTINUE_CONTRACT")
        );
        alice
            .send(C_PLAYER_LOCATION {
                X: 16260.0,
                Y: 1253.0,
                Z: -4410.0,
                DestX: 16260.0,
                DestY: 1253.0,
                DestZ: -4410.0,
                MoveType: 7,
                ..Default::default()
            })
            .await;
        let id = open(&mut alice, kind).await.Id;
        if kind == 88 {
            register(&mut alice, id, 100, 299011).await;
            alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
        } else {
            alice
                .send(C_REGISTER_REPAIR_ITEM {
                    ContractId: id,
                    DbId: 102,
                    ItemId: 299012,
                })
                .await;
            alice.receive_next::<S_REGISTER_REPAIR_ITEM>().await;
        }
        // Another contract's number closes nothing.
        for (number, closes) in [(id + 1, false), (id, true)] {
            alice
                .send(C_CANCEL_CONTRACT {
                    Type: kind,
                    Id: number,
                })
                .await;
            if closes {
                let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
                assert_eq!((closed.Type, closed.Id), (kind, id));
            } else {
                ping(&mut alice).await;
            }
        }
        if kind == 88 {
            attempt(&mut alice, id, 100, 299011).await;
        } else {
            alice.send(repair(id)).await;
        }
        ping(&mut alice).await;
    }

    // Death closes both windows, and none opens for the dead.
    let enchant_id = open(&mut alice, 88).await.Id;
    let repair_id = open(&mut alice, 95).await.Id;
    alice
        .send(C_CHAT {
            Channel: 0,
            Message: "/@killme".into(),
        })
        .await;
    let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (88, enchant_id));
    let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (95, repair_id));
    for kind in [88, 95] {
        alice
            .send(C_REQUEST_CONTRACT {
                Type: kind,
                ..Default::default()
            })
            .await;
        assert_eq!(
            heard(&mut alice).await,
            text("SMT_CANNOT_CONTINUE_CONTRACT")
        );
    }
    drop(alice);
    server.await.unwrap();
    let store = db.lock();
    assert_eq!(store.item(1, 100).unwrap().unwrap().enchant, 0);
    assert!(store.item(1, 102).unwrap().unwrap().damaged);
    assert_eq!(store.amount_in_bag(1, 94101).unwrap(), 12);
    assert_eq!(store.amount_in_bag(1, 98502).unwrap(), 100);
}

#[tokio::test]
async fn leaving_during_an_attempt_neither_undoes_nor_repeats_it() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = empty_inventory_fixture(&database);
    rusqlite::Connection::open(&database)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,299011,0,0,1),(101,1,94101,0,1,12);",
        )
        .unwrap();
    let (address, server) = host_test_world(db.clone(), catalog(&temp), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let id = open(&mut alice, 88).await.Id;
    register(&mut alice, id, 100, 299011).await;
    alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
    attempt(&mut alice, id, 100, 299011).await;
    drop(alice);
    server.await.unwrap();
    let store = db.lock();
    let level = store.item(1, 100).unwrap().unwrap().enchant;
    let left = store.amount_in_bag(1, 94101).unwrap();
    assert!(
        [(0, 12), (1, 8)].contains(&(level, left)),
        "+{level} {left}"
    );
}

/// Gear of rank 21 and up is news for everybody from +11 on, that of rank 19 and 20 for the map,
/// and lesser gear or a lower level for nobody.
#[tokio::test]
async fn others_hear_of_high_enchants() {
    // Boris beside Alice, and on another map.
    high_enchants_heard("", [0, 1, 1, 0]).await;
    high_enchants_heard(
        "UPDATE characters SET zone_id=7005 WHERE id=2",
        [0, 1, 0, 0],
    )
    .await;
}

/// How often Boris hears of the four enchants.
async fn high_enchants_heard(place: &str, expected: [usize; 4]) {
    const AMOUNT: u32 = 1_000_000;
    let world = Setup::new()
        .file(
            "item_metadata.json",
            r#"{"equipment":{},"cooldowns":{},"ranks":{"299011":22,"299012":19,"299013":18},
                "categories":{"299011":"dual","299012":"dual","299013":"dual"},
                "enchant_rows":{"299011":10100,"299012":10100,"299013":10100},
                "enchant_limits":{"10100":12}}"#,
        )
        .bag(
            1,
            &[
                (100, 299011, 0, 1),
                (101, 299012, 1, 1),
                (102, 299013, 2, 1),
                (110, 94101, 9, AMOUNT),
                (111, 21351, 10, AMOUNT),
            ],
        )
        .sql("UPDATE characters SET money=1000000000 WHERE id=1")
        .sql(place)
        .host(2)
        .await;
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    let news = message_id("SMT_MAX_ENCHANT_SUCCEED");
    let mut heard_of = async |boris: &mut TestClient, db_id: u64, item: i32, from: i32| {
        let set = format!("UPDATE inventory_items SET enchant={from} WHERE db_id={db_id}");
        world.sql.execute_batch(&set).unwrap();
        boris.frames_so_far().await;
        let id = open(&mut alice, 88).await.Id;
        register(&mut alice, id, db_id, item).await;
        loop {
            attempt(&mut alice, id, db_id, item).await;
            let result = alice.receive_next::<S_RESULT_ENCHANT>().await;
            if result.Result == 1 {
                break;
            }
        }
        let frames = boris.frames_so_far().await;
        let lines = all::<S_SYSTEM_MESSAGE>(&frames);
        let lines: Vec<_> = lines
            .iter()
            .filter(|it| it.Message.starts_with(&news))
            .collect();
        assert!(lines.iter().all(|it| it.Message.contains("Alice")));
        lines.len()
    };
    let enchants = [
        (100, 299011, 9),
        (100, 299011, 10),
        (101, 299012, 10),
        (102, 299013, 10),
    ];
    for ((db_id, item, from), times) in enchants.into_iter().zip(expected) {
        let heard = heard_of(&mut boris, db_id, item, from).await;
        assert_eq!(heard, times, "{item} from +{from}");
    }
    drop((alice, boris));
    world.end().await;
}
