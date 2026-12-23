// SPDX-License-Identifier: AGPL-3.0-only
//! Combining items outside of quests (contract 33).

use super::{merchant::ping_past, *};
use tera_database::Container;

const CONTRACT: i32 = 33;
/// Turns 20 of [`FEEDSTOCK`] into one [`IMPROVED`].
const ARCANE: u32 = 700;
const FEEDSTOCK: u32 = 701;
const IMPROVED: u32 = 702;
/// Ten of them make one [`ESSENCE`]: the one that is used and nine more.
const FRAGMENT: u32 = 703;
const ESSENCE: u32 = 704;
/// Never works, and leaves two of [`SCRAP`].
const BAD_LUCK: u32 = 705;
const SCRAP: u32 = 706;
/// A quest wants it used.
const QUEST_STONE: u32 = 707;
/// A box that also has a recipe.
const CRATE: u32 = 708;
/// Stays when it makes one [`SCRAP`] of a [`FEEDSTOCK`].
const RECIPE: u32 = 709;
/// The recipe of the client for popped cobseed, which works at one place only.
const COBSEED_RECIPE: u32 = 71403;

type Rows<'a> = &'a [(i64, u32, u32, u32)];

/// Alice with `rows` in the bag, as instance, item, slot and amount.
async fn world(
    temp: &Path,
    rows: Rows<'_>,
    connections: usize,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let path = temp.join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    for &(id, item, slot, amount) in rows {
        sql.execute(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (?1,1,?2,0,?3,?4)",
            rusqlite::params![id, item, slot, amount],
        )
        .unwrap();
    }
    let file = |name: &str, text: &str| std::fs::write(temp.join(name), text).unwrap();
    let mix = |start: u32, chance: f64, materials: &str, result: u32, failure: &str| {
        format!(
            r#""{start}":{{"duration_ms":2000,"social":37,"chance":{chance},
                "materials":{materials},"result":[{result},1]{failure}}}"#
        )
    };
    let mixes = [
        mix(ARCANE, 1.0, "[[701,20]]", IMPROVED, ""),
        mix(FRAGMENT, 1.0, "[[703,9]]", ESSENCE, ""),
        mix(
            BAD_LUCK,
            1e-12,
            "[[701,1]]",
            IMPROVED,
            r#","failure":[706,2]"#,
        ),
        mix(QUEST_STONE, 1.0, "[[701,1]]", IMPROVED, ""),
        mix(CRATE, 1.0, "[[701,1]]", IMPROVED, ""),
        mix(RECIPE, 1.0, "[[701,1]]", SCRAP, r#","uses_start":false"#),
        mix(COBSEED_RECIPE, 1.0, "[[701,1]]", SCRAP, ""),
        // The material has a recipe of its own.
        mix(FEEDSTOCK, 1.0, "[[706,50]]", IMPROVED, ""),
    ];
    file(
        "item_metadata.json",
        &format!(
            r#"{{"equipment":{{}},"categories":{{}},"cooldowns":{{}},
                "max_stacks":{{"700":10,"701":100,"703":100,"706":10}},"mixes":{{{}}}}}"#,
            mixes.join(",")
        ),
    );
    file(
        "boxes.json",
        r#"[{"Id":708,"Kind":"Window","Fixed":[[[0,0,0],[[706,1]]]]}]"#,
    );
    file(
        "quests.json",
        r#"[{"QuestId":825201,"IsMission":false,"Title":"","Tasks":[{"Id":1,"Kind":6,
            "Objectives":[{"ItemId":707,"RequiredCount":1}]}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, connections).await;
    (db, address, server)
}

fn used(item: u32) -> C_USE_ITEM {
    C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item as i32 as _,
        ..Default::default()
    }
}

async fn begin(client: &mut TestClient, request: impl Packet) -> i32 {
    client.send(request).await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, CONTRACT);
    contract.Id
}

async fn told(client: &mut TestClient, message: &str) {
    let text = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(text, tera_protocol::sysmsg::format(message, &[]));
}

fn bag(db: &Database) -> Vec<(u32, u32)> {
    let items = db.lock().items(1, Container::Inventory).unwrap();
    items
        .iter()
        .map(|item| (item.template, item.amount))
        .collect()
}

#[tokio::test]
async fn materials_turn_into_the_result_once_the_time_is_up() {
    let temp = tempfile::tempdir().unwrap();
    let rows = [
        (100, ARCANE, 0, 2),
        (101, FEEDSTOCK, 1, 25),
        (102, FRAGMENT, 2, 10),
    ];
    let (db, address, server) = world(temp.path(), &rows, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let before = bag(&db);

    // Asked for at once, twice, and under a wrong number: it comes once, at the end of the time.
    let started = tokio::time::Instant::now();
    let id = begin(&mut alice, used(ARCANE)).await;
    for asked in [id + 1, id, id] {
        alice.send(C_MERGE_ITEM_EXECUTE { ContractId: asked }).await;
    }
    ping_past(&mut alice).await;
    assert_eq!(bag(&db), before);
    let result = alice.receive_next::<S_MERGE_ITEM_EXECUTE_RESULT>().await;
    assert_eq!((result.ContractId, result.Success), (id, true));
    assert!(started.elapsed() >= Duration::from_millis(1_990));
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, id);
    let popup = alice.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (IMPROVED as _, 1));
    told(&mut alice, "SMT_ITEM_MIX_SUCCESS").await;
    let after = vec![(ARCANE, 1), (FEEDSTOCK, 5), (FRAGMENT, 10), (IMPROVED, 1)];
    assert_eq!(bag(&db), after);
    // Five are not enough for another.
    alice.send(used(ARCANE)).await;
    told(&mut alice, "SMT_ITEM_MIX_NEED_METERIAL").await;

    // Ten fragments, the nine of the recipe and the one that is used, need no other item. The player breaks off, and begins again.
    let id = begin(&mut alice, used(FRAGMENT)).await;
    alice
        .send(C_CANCEL_CONTRACT {
            Type: CONTRACT,
            Id: id,
        })
        .await;
    let result = alice.receive_next::<S_MERGE_ITEM_EXECUTE_RESULT>().await;
    assert!(!result.Success);
    alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    ping_past(&mut alice).await;
    assert_eq!(bag(&db), after);
    let id = begin(&mut alice, used(FRAGMENT)).await;
    tokio::time::sleep(Duration::from_millis(2_000)).await;
    alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    told(&mut alice, "SMT_ITEM_MIX_SUCCESS").await;
    let left = [(ARCANE, 1), (FEEDSTOCK, 5), (IMPROVED, 1), (ESSENCE, 1)];
    let mut held = bag(&db);
    held.sort_unstable();
    assert_eq!(held, left);

    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn nothing_is_lost_or_told_when_it_cannot_be_done() {
    let temp = tempfile::tempdir().unwrap();
    // The bag is full.
    let mut rows = vec![
        (100, BAD_LUCK, 0, 1),
        (101, FEEDSTOCK, 1, 20),
        (102, QUEST_STONE, 2, 1),
        (103, ARCANE, 3, 1),
        (104, CRATE, 4, 1),
        (105, COBSEED_RECIPE, 5, 1),
    ];
    let slots = Store::open(Path::new(":memory:")).unwrap();
    let slots = slots.container_slots(1, Container::Inventory).unwrap();
    rows.extend((6..slots).map(|slot| (100 + i64::from(slot), 299_001, slot, 1)));
    let (db, address, server) = world(temp.path(), &rows, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let before = bag(&db);

    alice.send(used(QUEST_STONE)).await;
    told(&mut alice, "SMT_CANT_ITEMMIX_NOW_QUEST_TASK").await;

    // At the wrong place, by either way.
    alice.send(used(COBSEED_RECIPE)).await;
    told(&mut alice, "SMT_CANT_USE_ITEM_MISS_AREA").await;
    let onto = |slot| C_MERGE_ITEM {
        FirstSlot: 1,
        SecondSlot: slot,
        ..Default::default()
    };
    alice.send(onto(5)).await;
    told(&mut alice, "SMT_CANT_USE_ITEM_MISS_AREA").await;
    // An item on one that does not take it starts nothing, in either order.
    for (first, second) in [(3, 0), (0, 3)] {
        alice
            .send(C_MERGE_ITEM {
                FirstSlot: first,
                SecondSlot: second,
                ..Default::default()
            })
            .await;
    }
    ping_past(&mut alice).await;
    // The box opens as a box, and combines when a material is dropped on it.
    alice.send(used(CRATE)).await;
    let window = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_ne!(window.Type, CONTRACT);
    alice
        .send(C_CANCEL_CONTRACT {
            Type: window.Type,
            Id: window.Id,
        })
        .await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    let id = begin(&mut alice, onto(4)).await;
    alice
        .send(C_CANCEL_CONTRACT {
            Type: CONTRACT,
            Id: id,
        })
        .await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;

    // The material is dropped on the item. Combining it takes a mail with the material on.
    let dropped = C_MERGE_ITEM {
        FirstSlot: 1,
        SecondSlot: 3,
        ..Default::default()
    };
    let id = begin(&mut alice, dropped).await;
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
            ItemId: FEEDSTOCK as i32 as _,
            Amount: 1,
        })
        .await;
    assert!(alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await.Success);
    alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    let result = alice.receive_next::<S_MERGE_ITEM_EXECUTE_RESULT>().await;
    assert!(!result.Success);
    told(&mut alice, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    alice.send(C_CANCEL_CONTRACT { Type: 8, Id: mail }).await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!(bag(&db), before);

    // A failure takes the materials and leaves its own item.
    let id = begin(&mut alice, used(BAD_LUCK)).await;
    alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    let result = alice.receive_next::<S_MERGE_ITEM_EXECUTE_RESULT>().await;
    assert!(!result.Success);
    told(&mut alice, "SMT_ITEM_MIX_FAILED").await;
    let after = bag(&db);
    assert!(after.contains(&(SCRAP, 2)) && after.contains(&(FEEDSTOCK, 19)));
    assert!(
        !after
            .iter()
            .any(|held| [BAD_LUCK, IMPROVED].contains(&held.0))
    );
    drop(alice);
    server.await.unwrap();
}

/// Asks for the end of recipe `id`, which must fail with `message`.
async fn fails(client: &mut TestClient, id: i32, message: &str) {
    client.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    let result = client.receive_next::<S_MERGE_ITEM_EXECUTE_RESULT>().await;
    assert_eq!((result.ContractId, result.Success), (id, false));
    told(client, message).await;
}

#[tokio::test]
async fn a_recipe_stays_and_is_used_again() {
    let temp = tempfile::tempdir().unwrap();
    let rows = [(100, RECIPE, 0, 1), (101, FEEDSTOCK, 1, 2)];
    let (db, address, server) = world(temp.path(), &rows, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    for left in [
        vec![(RECIPE, 1), (FEEDSTOCK, 1), (SCRAP, 1)],
        vec![(RECIPE, 1), (SCRAP, 2)],
    ] {
        let id = begin(&mut alice, used(RECIPE)).await;
        alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
        told(&mut alice, "SMT_ITEM_MIX_SUCCESS").await;
        let mut held = bag(&db);
        held.sort_unstable_by_key(|&(item, _)| (item != RECIPE, item));
        assert_eq!(held, left);
    }
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn whatever_happens_while_the_bar_runs_nothing_is_lost() {
    let temp = tempfile::tempdir().unwrap();
    let rows = [(100, ARCANE, 0, 1), (101, FEEDSTOCK, 1, 20)];
    let (db, address, server) = world(temp.path(), &rows, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let before = bag(&db);
    let gm = |line: &str| C_CHAT {
        Message: line.into(),
        Channel: 0,
    };

    // A trade opens, with the material in it.
    let id = begin(&mut alice, used(ARCANE)).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: 3,
            ..Default::default()
        })
        .await;
    let trade = boris.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    boris.send(C_ACCEPT_CONTRACT { Type: 3, Id: trade }).await;
    alice.receive_next::<S_TRADE_BOX>().await;
    alice
        .send(C_ADD_TRADE_BAG {
            Requester: player_game_id(1),
            Target: player_game_id(2),
            Contract: trade,
            Slot: 1,
            Amount: 1,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_TRADE_BOX>().await;
    fails(&mut alice, id, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    alice.send(C_CANCEL_CONTRACT { Type: 3, Id: trade }).await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;

    // The player dies.
    let id = begin(&mut alice, used(ARCANE)).await;
    alice.send(gm("/@killme2")).await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    fails(&mut alice, id, "SMT_CANT_ITEMMIX_NOW_QUEST_TASK").await;
    alice.send(gm("/@resurrection")).await;
    alice.receive_next::<S_CREATURE_LIFE>().await;
    assert_eq!(bag(&db), before);

    // The start item goes to the bank and comes back.
    let id = begin(&mut alice, used(ARCANE)).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 26,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_VIEW_WARE_EX>().await;
    alice
        .send(C_PUT_WARE_ITEM {
            ItemId: ARCANE,
            DbId: 100,
            Amount: 1,
            ToSlot: 0,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_VIEW_WARE_EX>().await;
    fails(&mut alice, id, "SMT_ITEM_MIX_NEED_METERIAL").await;
    assert_eq!(bag(&db), [(FEEDSTOCK, 20)]);
    alice
        .send(C_GET_WARE_ITEM {
            FromSlot: 0,
            DbId: 100,
            Amount: 1,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_VIEW_WARE_EX>().await;
    assert_eq!(bag(&db), before);

    // The player leaves for another map: the recipe ends there and then.
    let id = begin(&mut alice, used(ARCANE)).await;
    alice.send(gm("/@teleport 7031 22657 3464 5859")).await;
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, 7031);
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    alice.receive_next::<S_SPAWN_ME>().await;
    alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    tokio::time::sleep(Duration::from_millis(2_100)).await;
    ping_past(&mut alice).await;
    assert_eq!(bag(&db), before);

    // And logs out.
    let id = begin(&mut alice, used(ARCANE)).await;
    alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    ping_past(&mut alice).await;
    drop(alice);
    tokio::time::sleep(Duration::from_millis(2_300)).await;
    let alice = TestClient::connect(address, "first", 1).await;
    assert_eq!(bag(&db), before);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn combining_all_pays_and_draws_for_each() {
    let temp = tempfile::tempdir().unwrap();
    let mut rows = vec![
        (100, ARCANE, 0, 4),
        (101, FEEDSTOCK, 1, 65),
        (102, FRAGMENT, 2, 100),
        (103, BAD_LUCK, 3, 1),
        (104, BAD_LUCK, 4, 1),
        (105, BAD_LUCK, 5, 1),
    ];
    let slots = Store::open(Path::new(":memory:")).unwrap();
    let slots = slots.container_slots(1, Container::Inventory).unwrap();
    // Three slots are free, and results of the feedstock do not stack.
    rows.extend((6..slots - 3).map(|slot| (100 + i64::from(slot), 299_001, slot, 1)));
    let (db, address, server) = world(temp.path(), &rows, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let all = |item: u32, times: i32| C_USE_ITEM {
        Amount: times,
        ..used(item)
    };
    let held = |db: &Database, item: u32| db.lock().amount_in_bag(1, item).unwrap();
    let before = bag(&db);

    // More than there is material for, also so much that it could not be counted.
    for times in [4, i32::MAX] {
        alice.send(all(ARCANE, times)).await;
        told(&mut alice, "SMT_ITEM_MIX_NEED_METERIAL").await;
    }
    // Ten essences find no room, and a cut costs nothing.
    let id = begin(&mut alice, all(FRAGMENT, 10)).await;
    fails(&mut alice, id, "SMT_INVEN_FULL").await;
    let id = begin(&mut alice, all(ARCANE, 3)).await;
    alice
        .send(C_CANCEL_CONTRACT {
            Type: CONTRACT,
            Id: id,
        })
        .await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!(bag(&db), before);

    // Three times in one bar.
    let id = begin(&mut alice, all(ARCANE, 3)).await;
    alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    let popup = alice.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (IMPROVED as _, 3));
    told(&mut alice, "SMT_ITEM_MIX_SUCCESS").await;
    assert_eq!((held(&db, ARCANE), held(&db, FEEDSTOCK)), (1, 5));
    assert_eq!(held(&db, IMPROVED), 3);

    // Each failure leaves its own items; the start items come from several stacks. Their three
    // slots are enough for every split of results and failures, though not for three of each.
    let id = begin(&mut alice, all(BAD_LUCK, 3)).await;
    fails(&mut alice, id, "SMT_ITEM_MIX_FAILED").await;
    assert_eq!((held(&db, BAD_LUCK), held(&db, FEEDSTOCK)), (0, 2));
    assert_eq!((held(&db, SCRAP), held(&db, IMPROVED)), (6, 3));

    db.lock()
        .exchange(1, &[(299_001, -10)], 0)
        .unwrap()
        .unwrap();
    let id = begin(&mut alice, all(FRAGMENT, 10)).await;
    alice.send(C_MERGE_ITEM_EXECUTE { ContractId: id }).await;
    told(&mut alice, "SMT_ITEM_MIX_SUCCESS").await;
    assert_eq!((held(&db, FRAGMENT), held(&db, ESSENCE)), (0, 10));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn what_somebody_worked_on_is_no_material() {
    let temp = tempfile::tempdir().unwrap();
    let rows = [
        (100, ARCANE, 0, 1),
        (101, FEEDSTOCK, 1, 1),
        (102, FEEDSTOCK, 2, 19),
    ];
    let (db, address, server) = world(temp.path(), &rows, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let plain = db.lock().item(1, 101).unwrap().unwrap().state;
    let etched = tera_database::ItemState {
        etching: Some(tera_database::Etching {
            item: 20801,
            ends_at: None,
        }),
        ..plain.clone()
    };
    let optioned = tera_database::ItemState {
        options: [vec![5], Vec::new()],
        ..plain.clone()
    };
    let set = |state| assert!(db.lock().set_item_state(1, 101, state).unwrap());
    for state in [&etched, &optioned] {
        set(state);
        alice.send(used(ARCANE)).await;
        told(&mut alice, "SMT_ITEM_MIX_NEED_METERIAL").await;
    }
    // Etched while the bar runs.
    set(&plain);
    let id = begin(&mut alice, used(ARCANE)).await;
    set(&etched);
    fails(&mut alice, id, "SMT_ITEM_MIX_NEED_METERIAL").await;
    assert_eq!(db.lock().item(1, 101).unwrap().unwrap().state, etched);
    drop(alice);
    server.await.unwrap();
}
