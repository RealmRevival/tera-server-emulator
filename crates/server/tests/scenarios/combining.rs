// SPDX-License-Identifier: AGPL-3.0-only
//! Combining items outside of quests (contract 33).

use super::{merchant::ping_past, *};
use tera_database::Container;

const CONTRACT: i32 = 33;
/// Turns 20 of [`FEEDSTOCK`] into one [`IMPROVED`].
const ARCANE: u32 = 700;
const FEEDSTOCK: u32 = 701;
const IMPROVED: u32 = 702;
/// Nine of them make one [`ESSENCE`].
const FRAGMENT: u32 = 703;
const ESSENCE: u32 = 704;
/// Never works, and leaves two of [`SCRAP`].
const BAD_LUCK: u32 = 705;
const SCRAP: u32 = 706;
/// A quest wants it used.
const QUEST_STONE: u32 = 707;

type Rows<'a> = &'a [(i64, u32, u32, u32)];

/// Alice with `rows` in the bag, as instance, item, slot and amount.
async fn world(
    temp: &Path,
    rows: Rows<'_>,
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
        "quests.json",
        r#"[{"QuestId":825201,"IsMission":false,"Title":"","Tasks":[{"Id":1,"Kind":6,
            "Objectives":[{"ItemId":707,"RequiredCount":1}]}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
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
    let (db, address, server) = world(temp.path(), &rows).await;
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
    assert!(started.elapsed() >= Duration::from_millis(1_900));
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, id);
    let popup = alice.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (IMPROVED as _, 1));
    told(&mut alice, "SMT_ITEM_MIX_SUCCESS").await;
    let after = vec![(ARCANE, 1), (FEEDSTOCK, 5), (FRAGMENT, 10), (IMPROVED, 1)];
    assert_eq!(bag(&db), after);
    // Five are not enough for another.
    alice.send(used(ARCANE)).await;
    told(&mut alice, "SMT_ITEM_MIX_NEED_METERIAL").await;

    // Fragments need no other item. The player breaks off, and begins again.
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
    let left = [
        (ARCANE, 1),
        (FEEDSTOCK, 5),
        (IMPROVED, 1),
        (FRAGMENT, 1),
        (ESSENCE, 1),
    ];
    let mut held = bag(&db);
    held.sort_unstable();
    assert_eq!(held, left);

    // Who logs out meanwhile keeps everything.
    drop(alice);
    server.await.unwrap();
    assert_eq!(bag(&db).len(), left.len());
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
    ];
    let slots = Store::open(Path::new(":memory:")).unwrap();
    let slots = slots.container_slots(1, Container::Inventory).unwrap();
    rows.extend((4..slots).map(|slot| (100 + i64::from(slot), 299_001, slot, 1)));
    let (db, address, server) = world(temp.path(), &rows).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let before = bag(&db);

    alice.send(used(QUEST_STONE)).await;
    told(&mut alice, "SMT_CANT_ITEMMIX_NOW_QUEST_TASK").await;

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
