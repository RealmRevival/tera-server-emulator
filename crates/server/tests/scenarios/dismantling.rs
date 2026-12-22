// SPDX-License-Identifier: AGPL-3.0-only
//! Dismantling through the contract window (type 90).

use super::*;
use tera_database::Container;

const CONTRACT: i32 = 90;
const PROGRESS_MOTION: u32 = 37;
const SUCCESS_MOTION: u32 = 20;
/// Stacks and gives two of [`SCRAP`] each.
const CLOTH: i32 = 700;
/// Gives its random output only, two to four of [`SHARD`].
const BLADE: i32 = 701;
/// Its row has no outputs at its enchant.
const ENCHANTED: i32 = 702;
const LOCKED: i32 = 703;
/// Has no dismantling row at all.
const PLAIN: i32 = 704;
/// Gives one of [`TOKEN`], of which a character may own ten.
const COIN: i32 = 705;
const SCRAP: u32 = 800;
const TOKEN: u32 = 801;
const SHARD: u32 = 98675;

fn rules(directory: &Path) -> Arc<RuntimeCatalog> {
    let file = |name: &str, text: &str| std::fs::write(directory.join(name), text).unwrap();
    file(
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},
            "decompositions":{"700":900,"701":98677,"702":900,"703":900,"704":901,"705":902},
            "indestructible":[703],"max_stacks":{"700":100,"800":100,"801":10,"98675":100},"stack_limits":{"801":1}}"#,
    );
    file(
        "decompositions.json",
        r#"[{"Id":900,"Fixed":[{"Enchant":0,"ItemId":800,"Amount":2}]},
            {"Id":902,"Fixed":[{"Enchant":0,"ItemId":801,"Amount":1}]},
            {"Id":98677,"Fixed":[]}]"#,
    );
    Arc::new(RuntimeCatalog::from_cache(directory).unwrap())
}

/// The bag in slot order: instance, item and amount.
fn bag(db: &Database) -> Vec<(u64, u32, u32)> {
    let items = db.lock().items(1, Container::Inventory).unwrap();
    items
        .into_iter()
        .map(|item| (item.db_id as u64, item.template, item.amount))
        .collect()
}

fn message(name: &str) -> String {
    tera_protocol::sysmsg::format(name, &[])
}

async fn open(client: &mut TestClient, kind: i32) -> i32 {
    client
        .send(C_REQUEST_CONTRACT {
            Type: kind,
            ..Default::default()
        })
        .await;
    let reply = client.receive_next::<S_REPLY_REQUEST_CONTRACT>().await;
    assert_eq!(reply.Type, kind);
    let contract = client.receive::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, kind);
    contract.Id
}

/// Asks for `items` and returns what the server put in the window.
async fn add(client: &mut TestClient, id: i32, items: &[(u64, i32, i32)]) -> Vec<(u64, i32)> {
    client.send(request(id, items)).await;
    added(client).await
}

fn request(id: i32, items: &[(u64, i32, i32)]) -> C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT {
    C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT {
        Items: items
            .iter()
            .map(|&(db_id, item, amount)| DismantleItem {
                DbId: db_id,
                ItemId: item,
                Amount: amount,
            })
            .collect(),
        ContractId: id,
    }
}

async fn added(client: &mut TestClient) -> Vec<(u64, i32)> {
    let reply = client
        .receive::<S_RP_ADD_ITEM_TO_DECOMPOSITION_CONTRACT>()
        .await;
    reply
        .Items
        .iter()
        .map(|item| (item.DbId, item.Amount))
        .collect()
}

async fn refused(client: &mut TestClient, reason: &str) {
    let refusal = client.receive::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refusal.Message, message(reason));
}

#[tokio::test]
async fn listed_items_are_checked_and_dismantled_together() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(
        "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant)
         VALUES (1,1,700,0,0,5,0),(2,1,701,0,1,1,0),(3,1,702,0,2,1,1),(4,1,703,0,3,1,0),
                (5,1,704,0,4,1,0),(6,1,701,14,1,1,0),(7,2,700,0,0,5,0);",
    )
    .unwrap();
    let (address, server) = host_test_world(db.clone(), rules(temp.path()), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let id = open(&mut alice, CONTRACT).await;
    let start = bag(&db);

    // One request with several items: only the good one enters the window.
    let mixed = [
        (1, CLOTH, 2),
        (3, ENCHANTED, 1),
        (4, LOCKED, 1),
        (5, PLAIN, 1),
        (7, CLOTH, 1),
        (99, CLOTH, 1),
        (2, CLOTH, 1),
    ];
    alice.send(request(id, &mixed)).await;
    refused(&mut alice, "SMT_YOU_CANT_DECOMPOSE_THIS_ITEM").await;
    assert_eq!(added(&mut alice).await, [(1, 2)]);
    alice.send(request(id, &[(6, BLADE, 1)])).await;
    refused(&mut alice, "SMT_YOU_CANT_DECOMPOSE_ITEM_ON_PAPERDOLL").await;
    assert_eq!(added(&mut alice).await, []);
    // Listed twice, or more than the stack holds.
    for item in [(1, CLOTH, 1), (2, BLADE, 2)] {
        alice.send(request(id, &[item])).await;
        refused(&mut alice, "SMT_YOU_CANT_DECOMPOSE_THIS_ITEM").await;
        assert_eq!(added(&mut alice).await, []);
    }

    // The reply to an update carries what is added to the amount, not the sum.
    let more = |amount| C_RQ_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT {
        ContractId: id,
        DbId: 1,
        ItemId: CLOTH,
        Amount: amount,
    };
    alice.send(more(1)).await;
    let updated = alice
        .receive::<S_RP_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT>()
        .await;
    assert_eq!(
        (updated.Success, updated.DbId, updated.Amount),
        (true, 1, 1)
    );
    alice.send(more(3)).await;
    refused(&mut alice, "SMT_YOU_CANT_DECOMPOSE_THIS_ITEM").await;
    let updated = alice
        .receive::<S_RP_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT>()
        .await;
    assert!(!updated.Success);

    assert_eq!(add(&mut alice, id, &[(2, BLADE, 1)]).await, [(2, 1)]);
    for present in [true, false] {
        alice
            .send(C_RQ_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT {
                ContractId: id,
                DbId: 2,
                ItemId: BLADE,
            })
            .await;
        let removed = alice
            .receive::<S_RP_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT>()
            .await;
        assert_eq!((removed.Success, removed.DbId), (present, 2));
    }
    assert_eq!(add(&mut alice, id, &[(2, BLADE, 1)]).await, [(2, 1)]);
    assert_eq!(bag(&db), start, "listing takes nothing");

    alice
        .send(C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION { ContractId: id })
        .await;
    let motion = alice.receive::<S_SOCIAL>().await;
    assert_eq!(motion.Animation, PROGRESS_MOTION);
    let started = alice
        .receive::<S_RP_START_SOCIAL_ON_PROGRESS_DECOMPOSITION>()
        .await;
    assert!(started.Success);
    let seen = boris.receive_next::<S_SOCIAL>().await;
    assert_eq!(
        (seen.Target, seen.Animation),
        (player_game_id(1), PROGRESS_MOTION)
    );

    alice
        .send(C_RQ_COMMIT_DECOMPOSITION_CONTRACT { ContractId: id })
        .await;
    for item in [SCRAP, SHARD] {
        let gained = alice.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
        assert_eq!(gained.Item as u32, item);
    }
    let done = alice
        .receive_next::<S_RP_COMMIT_DECOMPOSITION_CONTRACT>()
        .await;
    let gone: Vec<_> = done.Items.iter().map(|item| item.DbId).collect();
    assert_eq!((done.Success, gone), (true, vec![1, 2]));
    let motion = alice.receive::<S_SOCIAL>().await;
    assert_eq!(motion.Animation, SUCCESS_MOTION);
    let after = bag(&db);
    assert_eq!(after[0], (1, CLOTH as u32, 2));
    assert_eq!((after[1].1, after[1].2), (SCRAP, 6));
    let amounts: Vec<_> = after.iter().filter(|item| item.1 == SHARD).collect();
    assert!(matches!(amounts[..], [&(_, _, 2..=4)]));
    assert!(after.iter().all(|item| item.0 != 2));

    // The window stays open with an empty list, which cannot be committed.
    alice
        .send(C_RQ_COMMIT_DECOMPOSITION_CONTRACT { ContractId: id })
        .await;
    refused(&mut alice, "SMT_YOU_CANT_DECOMPOSE_THIS_ITEM").await;
    let nothing = alice.receive::<S_RP_COMMIT_DECOMPOSITION_CONTRACT>().await;
    assert!(!nothing.Success);
    assert_eq!(bag(&db), after);
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn a_changed_item_or_a_full_bag_ends_the_contract_and_keeps_every_item() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(
        "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
         VALUES (1,1,700,0,0,5),(2,1,701,0,1,1);",
    )
    .unwrap();
    let (address, server) = host_test_world(db.clone(), rules(temp.path()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    async fn fails(client: &mut TestClient, id: i32, reason: &str) {
        client
            .send(C_RQ_COMMIT_DECOMPOSITION_CONTRACT { ContractId: id })
            .await;
        refused(client, reason).await;
        let failed = client.receive::<S_RP_COMMIT_DECOMPOSITION_CONTRACT>().await;
        assert!(!failed.Success);
        let closed = client.receive::<S_CANCEL_CONTRACT>().await;
        assert_eq!((closed.Type, closed.Id), (CONTRACT, id));
    }

    // The stack shrinks after it was listed: the sound item beside it stays as well.
    let first = open(&mut alice, CONTRACT).await;
    let items = [(1, CLOTH, 3), (2, BLADE, 1)];
    assert_eq!(add(&mut alice, first, &items).await, [(1, 3), (2, 1)]);
    sql.execute_batch("UPDATE inventory_items SET amount = 2 WHERE db_id = 1")
        .unwrap();
    let stale = bag(&db);
    fails(&mut alice, first, "SMT_YOU_CANT_DECOMPOSE_THIS_ITEM").await;
    assert_eq!(bag(&db), stale);

    // Half a stack frees no slot of a full bag.
    for slot in 2..40 {
        sql.execute(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
             VALUES (1,?1,0,?2,1)",
            [1_000 + slot, slot],
        )
        .unwrap();
    }
    let second = open(&mut alice, CONTRACT).await;
    assert_eq!(add(&mut alice, second, &[(1, CLOTH, 1)]).await, [(1, 1)]);
    // The first contract is over; its requests get no answer.
    alice
        .send(C_RQ_COMMIT_DECOMPOSITION_CONTRACT { ContractId: first })
        .await;
    let full = bag(&db);
    fails(&mut alice, second, "SMT_INVEN_FULL").await;
    assert_eq!(bag(&db), full);

    // The whole stack makes its own room.
    let third = open(&mut alice, CONTRACT).await;
    assert_eq!(add(&mut alice, third, &[(1, CLOTH, 2)]).await, [(1, 2)]);
    alice
        .send(C_RQ_COMMIT_DECOMPOSITION_CONTRACT { ContractId: third })
        .await;
    let done = alice
        .receive_next::<S_RP_COMMIT_DECOMPOSITION_CONTRACT>()
        .await;
    assert!(done.Success);
    let after = bag(&db);
    assert_eq!((after[0].1, after[0].2, after.len()), (SCRAP, 4, 40));
    assert_eq!(after[1..], full[1..]);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn limits_and_a_cancelled_window_leave_the_way_open_for_other_contracts() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    for slot in 0..21 {
        sql.execute(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (?1,1,701,0,?2,1)",
            [slot + 1, slot],
        )
        .unwrap();
    }
    sql.execute_batch(
        "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
         VALUES (30,1,705,0,30,1),(31,1,705,0,31,1),(32,1,801,0,32,9);",
    )
    .unwrap();
    let (address, server) = host_test_world(db.clone(), rules(temp.path()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let start = bag(&db);

    // Nine tokens are owned and ten allowed, so the second coin would be one too many.
    let id = open(&mut alice, CONTRACT).await;
    alice
        .send(request(id, &[(30, COIN, 1), (31, COIN, 1)]))
        .await;
    let limited = alice.receive::<S_SYSTEM_MESSAGE>().await;
    let name = format!("@item:{TOKEN}");
    let expected =
        tera_protocol::sysmsg::format("SMT_ITEM_CANT_POSSESS_MORE", &[("ItemName", &name)]);
    assert_eq!(limited.Message, expected);
    refused(&mut alice, "SMT_CANNOT_HAVE_MORE_ITEMS").await;
    refused(&mut alice, "SMT_GENERAL_CANT_REG_ITEM_LIMIT").await;
    assert_eq!(added(&mut alice).await, [(30, 1)]);

    let cancel = |id| C_CANCEL_CONTRACT {
        Type: CONTRACT,
        Id: id,
    };
    alice.send(cancel(id)).await;
    let closed = alice.receive::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (CONTRACT, id));
    // A cancelled contract neither takes items nor cancels again.
    alice.send(request(id, &[(1, BLADE, 1)])).await;
    alice.send(cancel(id)).await;
    alice
        .send(C_RQ_COMMIT_DECOMPOSITION_CONTRACT { ContractId: id })
        .await;

    // Twenty items fill the window.
    let id = open(&mut alice, CONTRACT).await;
    let blades: Vec<_> = (1..=21).map(|db_id| (db_id, BLADE, 1)).collect();
    alice.send(request(id, &blades)).await;
    refused(&mut alice, "SMT_GENERAL_CANT_REG_ITEM_LIMIT").await;
    assert_eq!(added(&mut alice).await.len(), 20);
    alice.send(cancel(id)).await;
    alice.receive::<S_CANCEL_CONTRACT>().await;
    assert_eq!(bag(&db), start);

    // Another window opens afterwards; a dead player gets none for dismantling.
    open(&mut alice, 89).await;
    alice
        .send(C_CHAT {
            Message: "/@killme2".into(),
            Channel: 0,
        })
        .await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: CONTRACT,
            ..Default::default()
        })
        .await;
    let reply = alice.receive_next::<S_REPLY_REQUEST_CONTRACT>().await;
    assert_eq!(reply.Type, CONTRACT);
    refused(&mut alice, "SMT_CANNOT_CONTINUE_CONTRACT").await;
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn death_ends_the_contract_before_anything_is_dismantled() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch(
        "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
         VALUES (1,1,700,0,0,5);",
    )
    .unwrap();
    let (address, server) = host_test_world(db.clone(), rules(temp.path()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let start = bag(&db);
    let id = open(&mut alice, CONTRACT).await;
    assert_eq!(add(&mut alice, id, &[(1, CLOTH, 5)]).await, [(1, 5)]);
    let command = |line: &str| C_CHAT {
        Message: line.into(),
        Channel: 0,
    };
    alice.send(command("/@killme2")).await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (CONTRACT, id));

    // Neither the progress bar nor the commit finds the contract, not even after a revival.
    let start_bar = || C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION { ContractId: id };
    let commit = || C_RQ_COMMIT_DECOMPOSITION_CONTRACT { ContractId: id };
    alice.send(start_bar()).await;
    alice.send(commit()).await;
    alice.send(command("/@resurrection")).await;
    loop {
        let code = field_u16(&alice.read().await, 2).unwrap();
        assert_ne!(code, S_RP_START_SOCIAL_ON_PROGRESS_DECOMPOSITION::OPCODE);
        assert_ne!(code, S_RP_COMMIT_DECOMPOSITION_CONTRACT::OPCODE);
        if code == S_CREATURE_LIFE::OPCODE {
            break;
        }
    }
    alice.send(commit()).await;
    let next = open(&mut alice, CONTRACT).await;
    assert_ne!(next, id);
    assert_eq!(bag(&db), start);
    drop(alice);
    server.await.unwrap();
}
