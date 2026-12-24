// SPDX-License-Identifier: AGPL-3.0-only
//! The extra pockets of the bag.

use rusqlite::{Transaction, TransactionBehavior, params};
use tera_protocol::packets::C_CREATE_USER;

use super::{
    Container, ItemSlot, PocketOutcome,
    changes::{add_item, free_slots, put_in_bag, remove_items, remove_up_to, take_plain},
    workshop::earn_pocket,
};
use crate::{BagGrowth, Store};

const FISH: u32 = 10;
const ORE: u32 = 20;
const TICKET: u32 = 30;
const BAG: u32 = Container::Inventory as u32;

/// Character 1 with 40 slots in the bag and `pockets` extra pockets. A stack holds 100. Filter 1
/// wants fish, filter 2 ore.
fn store(pockets: usize) -> Store {
    let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
    assert!(db.create("a", &C_CREATE_USER::default()).unwrap());
    db.connection
        .execute("DELETE FROM inventory_items", [])
        .unwrap();
    db.limit_stacks(|_| 100).unwrap();
    db.sort_into_pockets(|item| match item {
        FISH => 1,
        ORE => 2,
        _ => 0,
    })
    .unwrap();
    change(&mut db, |tx| {
        for pocket in 0..pockets {
            let earned = pocket == 0;
            tx.execute(
                "INSERT INTO bag_pockets(owner,pocket,earned) VALUES (1,?1,?2)",
                params![pocket as u32 + 1, earned],
            )
            .unwrap();
        }
    });
    db
}

fn change<T>(db: &mut Store, run: impl FnOnce(&Transaction<'_>) -> T) -> T {
    let tx = db
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let result = run(&tx);
    tx.commit().unwrap();
    result
}

fn add(db: &mut Store, item: u32, amount: u32) -> bool {
    change(db, |tx| add_item(tx, 1, item, amount).unwrap())
}

/// Everything in the bag as number of the pocket, slot, item and amount.
fn held(db: &Store) -> Vec<(i32, u32, u32, u32)> {
    let items = db.bag_items(1).unwrap();
    let row = |item: &crate::Item| {
        let at = item.position;
        (
            at.container.bag_number().unwrap(),
            at.slot,
            item.template,
            item.amount,
        )
    };
    items.iter().map(row).collect()
}

/// Leaves only `free` slots empty in a container.
fn fill(db: &Store, container: Container, free: u32) {
    for slot in free..db.container_slots(1, container).unwrap() {
        db.connection
            .execute(
                "INSERT INTO inventory_items(character_id,item_id,container,slot) VALUES (1,99,?1,?2)",
                params![container as u32, slot],
            )
            .unwrap();
    }
}

#[test]
fn new_items_go_to_the_pocket_that_wants_them_and_spill_over() {
    let mut db = store(2);
    // Without a filter the bag comes first.
    assert!(add(&mut db, FISH, 30));
    assert_eq!(held(&db), [(0, 0, FISH, 30)]);
    assert!(db.set_pocket_filter(1, 2, 1).unwrap());
    assert!(!db.set_pocket_filter(1, 3, 1).unwrap());
    // The pocket that wants it takes it, though the bag has an open stack.
    assert!(add(&mut db, FISH, 120) && add(&mut db, ORE, 5));
    let sorted = [
        (0, 0, FISH, 30),
        (0, 1, ORE, 5),
        (2, 0, FISH, 100),
        (2, 1, FISH, 20),
    ];
    assert_eq!(held(&db), sorted);
    // When it is full, the open stacks of the others come first and then their free slots.
    fill(&db, Container::SecondPocket, 2);
    fill(&db, Container::Inventory, 2);
    assert!(add(&mut db, FISH, 80 + 70 + 50));
    let fish = |db: &Store| -> Vec<_> {
        let fish = held(db).into_iter().filter(|row| row.2 == FISH);
        fish.map(|row| (row.0, row.1, row.3)).collect()
    };
    assert_eq!(
        fish(&db),
        [(0, 0, 100), (1, 0, 50), (2, 0, 100), (2, 1, 100)]
    );
    // Too much for all of them changes nothing.
    let room = 50 + 15 * 100;
    let before = held(&db);
    assert!(!add(&mut db, FISH, room + 1));
    assert_eq!(held(&db), before);
    assert!(add(&mut db, FISH, room) && !add(&mut db, FISH, 1));
}

#[test]
fn prices_and_quests_are_paid_from_all_pockets_and_nothing_is_lost() {
    let mut db = store(3);
    let put = |db: &Store, container: Container, slot: u32, amount: u32| {
        db.connection
            .execute(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                 VALUES (1,?1,?2,?3,?4)",
                params![ORE, container as u32, slot, amount],
            )
            .unwrap();
    };
    for (index, container) in Container::BAGS.into_iter().enumerate() {
        put(&db, container, 3, 10 + index as u32);
    }
    put(&db, Container::Vault, 0, 500);
    // The bag goes first, and more than there is takes nothing for good.
    assert!(change(&mut db, |tx| remove_items(tx, 1, ORE, 15).unwrap()));
    let left = [(1, 3, ORE, 6), (2, 3, ORE, 12), (3, 3, ORE, 13)];
    assert_eq!(held(&db), left);
    let tx = db.connection.transaction().unwrap();
    assert!(!remove_items(&tx, 1, ORE, 32).unwrap());
    drop(tx);
    assert_eq!(held(&db), left);
    assert_eq!(db.amount_in_bag(1, ORE).unwrap(), 31);
    assert!(change(&mut db, |tx| take_plain(tx, 1, ORE, 7).unwrap()));
    assert_eq!(held(&db), [(2, 3, ORE, 11), (3, 3, ORE, 13)]);
    assert_eq!(
        change(&mut db, |tx| remove_up_to(tx, 1, ORE, 30).unwrap()),
        6
    );
    assert!(held(&db).is_empty());
    assert_eq!(db.items(1, Container::Vault).unwrap()[0].amount, 500);
}

#[test]
fn single_items_find_a_free_slot_in_a_pocket_and_keep_their_instance() {
    let mut db = store(1);
    fill(&db, Container::Inventory, 0);
    db.connection
        .execute(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,enchant)
             VALUES (900,0,77,?1,0,9)",
            [Container::Broker as u32],
        )
        .unwrap();
    let from = (0, Container::Broker);
    let arrival = super::changes::Arrival::Passed;
    let came = change(&mut db, |tx| put_in_bag(tx, 1, 900, from, arrival).unwrap());
    assert_eq!(came, Some(true));
    let item = db.item(1, 900).unwrap().unwrap();
    let first = ItemSlot {
        container: Container::Pocket,
        slot: 0,
    };
    assert_eq!((item.position, item.enchant), (first, 9));
    let free = change(&mut db, |tx| free_slots(tx, 1, 1_000).unwrap());
    assert_eq!(free.len(), 15);
}

#[test]
fn two_pockets_cost_a_ticket_and_the_third_is_earned() {
    let mut db = store(0);
    let prices = [1, 1];
    let tickets = [TICKET + 1, TICKET];
    let buy = |db: &mut Store| db.buy_pocket(1, &tickets, &prices).unwrap();
    assert_eq!(buy(&mut db), PocketOutcome::CannotPay);
    assert!(db.pockets(1).unwrap().is_empty());
    assert!(add(&mut db, TICKET, 5));
    assert_eq!(buy(&mut db), PocketOutcome::Opened(16));
    // The earned one comes between them and does not count as bought.
    assert!(!db.settle_pocket(1, 25462).unwrap());
    let growth = BagGrowth {
        pocket: true,
        ..Default::default()
    };
    let done = db.accomplish_achievement_with_rewards(1, 25462, 100, &[], 0, growth);
    assert_eq!(done.unwrap(), Some(true));
    assert!(!db.settle_pocket(1, 25462).unwrap());
    assert!(!change(&mut db, |tx| earn_pocket(tx, 1).unwrap()));
    assert_eq!(buy(&mut db), PocketOutcome::Opened(16));
    assert_eq!(buy(&mut db), PocketOutcome::Limit);
    assert_eq!(db.pockets(1).unwrap(), [(1, 0), (2, 0), (3, 0)]);
    assert_eq!(db.amount_in_bag(1, TICKET).unwrap(), 3);
}

#[test]
fn a_pocket_of_an_older_database_stays_open_with_its_items() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("old.db");
    let db = Store::open(&path).unwrap();
    assert!(db.create("a", &C_CREATE_USER::default()).unwrap());
    let old = format!(
        "DELETE FROM inventory_items;
         INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
         VALUES (1,{ORE},{BAG},0,1),(1,{ORE},101,4,7);
         INSERT INTO inventory_pockets(owner,filter) VALUES (1,{ORE});"
    );
    db.connection.execute_batch(&old).unwrap();
    drop(db);
    for _ in 0..2 {
        let db = Store::open(&path).unwrap();
        // The number of an item is no filter any more.
        assert_eq!(db.pockets(1).unwrap(), [(1, 0)]);
        assert_eq!(held(&db), [(0, 0, ORE, 1), (1, 4, ORE, 7)]);
    }
}
