// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{Container, ItemCondition, ItemSlot, MoveItem};
use std::path::Path;
use tera_protocol::packets::C_CREATE_USER;

fn store() -> Store {
    let db = Store::open(Path::new(":memory:")).unwrap();
    for (account, name) in [("one", "Alice"), ("two", "Boris")] {
        assert!(
            db.create(
                account,
                &C_CREATE_USER {
                    Name: name.into(),
                    ..Default::default()
                },
            )
            .unwrap()
        );
    }
    db
}

#[test]
fn achievement_rewards_are_stored_with_completion_and_mailed_when_the_bag_is_full() {
    let mut db = store();
    let stock: Vec<_> = (0..db.container_slots(1, Container::Inventory).unwrap())
        .map(|slot| (100 + slot, 1))
        .collect();
    db.exchange(1, &stock, 0).unwrap().unwrap();
    let money = db.money(1).unwrap();
    // The money fits the purse; both items go to parcels instead of being lost.
    assert_eq!(
        db.accomplish_achievement_with_rewards(
            1,
            19,
            100,
            &[(99, 2), (98, 1)],
            40,
            Default::default()
        )
        .unwrap(),
        Some(true)
    );
    assert_eq!(db.money(1).unwrap(), money + 40);
    let mut parcels: Vec<_> = db
        .list_parcels(1)
        .unwrap()
        .into_iter()
        .map(|parcel| (parcel.items[0].item, parcel.items[0].amount, parcel.money))
        .collect();
    parcels.sort_unstable();
    assert_eq!(parcels, [(98, 1, 0), (99, 2, 0)]);
    // A second evaluation neither completes it again nor pays twice.
    assert_eq!(
        db.accomplish_achievement_with_rewards(1, 19, 200, &[(99, 2)], 40, Default::default())
            .unwrap(),
        None
    );
    assert_eq!(db.money(1).unwrap(), money + 40);
    assert_eq!(db.list_parcels(1).unwrap().len(), 2);
    assert_eq!(db.accomplished_achievements(1).unwrap(), [(19, 100)]);
}

/// Amounts of `item` in the bag, in slot order.
fn stacks(db: &Store, item: u32) -> Vec<u32> {
    let bag = db.items(1, Container::Inventory).unwrap();
    bag.iter()
        .filter(|row| row.template == item)
        .map(|row| row.amount)
        .collect()
}

#[test]
fn every_grant_fills_stacks_only_to_their_limit() {
    const GEAR: u32 = 20;
    const POTION: u32 = 10;
    let mut db = store();
    db.limit_stacks(|item| if item == POTION { 10 } else { 1 })
        .unwrap();
    // Loot and GM grants.
    db.grant_loot(1, POTION, 7, 0).unwrap().unwrap();
    db.grant_loot(1, POTION, 8, 0).unwrap().unwrap();
    assert_eq!(stacks(&db, POTION), [10, 5]);
    db.grant_loot(1, GEAR, 3, 0).unwrap().unwrap();
    assert_eq!(stacks(&db, GEAR), [1, 1, 1]);
    // A merchant's basket.
    assert!(db.commit_storefront(1, &[(POTION, 12)], &[], -1).unwrap());
    assert_eq!(stacks(&db, POTION), [10, 10, 7]);
    // Crafting takes its material from several stacks.
    db.exchange(1, &[(POTION, -25), (GEAR, 2)], 0)
        .unwrap()
        .unwrap();
    assert_eq!(stacks(&db, POTION), [2]);
    assert_eq!(stacks(&db, GEAR), [1; 5]);
    // Mail.
    let id = db
        .create_parcel(
            1,
            &crate::NewParcel {
                sender: "GM",
                title: "",
                body: "",
                money: 0,
                item_id: POTION,
                item_amount: 20,
            },
        )
        .unwrap()
        .unwrap();
    let taken = db.claim_parcel(1, id).unwrap();
    assert!(matches!(taken, crate::TakeParcel::Taken { .. }));
    assert_eq!(stacks(&db, POTION), [10, 10, 2]);
    // Quest items.
    let start = crate::QuestStart {
        id: 7,
        step: 1,
        target_count: 1,
    };
    let given = crate::QuestItemChange {
        item: 30,
        amount: 2,
        mode: crate::QuestItemMode::Exact,
    };
    assert!(db.accept_quest_with_items(1, start, &[given]).unwrap());
    assert_eq!(stacks(&db, 30), [1, 1]);
}

#[test]
fn a_grant_that_does_not_fit_leaves_every_stack_as_it_was() {
    let mut db = store();
    db.limit_stacks(|item| if item == 10 { 10 } else { 1 })
        .unwrap();
    let slots = db.container_slots(1, Container::Inventory).unwrap();
    // All slots but two are taken; one more holds nine of ten.
    let stock: Vec<_> = (0..slots - 2).map(|slot| (100 + slot, 1)).collect();
    db.exchange(1, &stock, 0).unwrap().unwrap();
    db.grant_loot(1, 10, 9, 0).unwrap().unwrap();
    assert!(db.grant_loot(1, 10, 12, 0).unwrap().is_none());
    assert_eq!(stacks(&db, 10), [9]);
    // An achievement mails the whole reward instead of splitting it.
    let paid = db
        .accomplish_achievement_with_rewards(1, 19, 100, &[(10, 12)], 0, Default::default())
        .unwrap();
    assert_eq!(paid, Some(false));
    assert_eq!(stacks(&db, 10), [9]);
    assert_eq!(db.list_parcels(1).unwrap()[0].items[0].amount, 10);
    // One copy completes the stack, ten take the last slot.
    db.grant_loot(1, 10, 11, 0).unwrap().unwrap();
    assert_eq!(stacks(&db, 10), [10, 10]);
    assert!(db.grant_loot(1, 10, 1, 0).unwrap().is_none());
}

#[test]
fn rejected_reward_rolls_back_only_its_own_stack_changes() {
    use crate::{QuestEffects, QuestItemChange, QuestStart, QuestTransition};
    let mut db = store();
    for id in 1..=3 {
        db.accept_quest(
            1,
            QuestStart {
                id,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    }
    let change = |item, amount| QuestItemChange {
        item,
        amount,
        mode: crate::QuestItemMode::Exact,
    };
    let next = |items| QuestTransition {
        next_step: 2,
        next_target_count: 1,
        effects: QuestEffects {
            items,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut event = db.quest_event();
    event
        .advance_quest(1, 1, 1, &next(vec![change(10, 2)]))
        .unwrap()
        .unwrap();
    // The second quest grants something before finding it lacks an ingredient.
    let rejected = next(vec![change(11, 1), change(10, -3)]);
    assert!(event.advance_quest(1, 2, 1, &rejected).unwrap().is_none());
    event
        .advance_quest(1, 3, 1, &next(vec![change(10, -1)]))
        .unwrap()
        .unwrap();
    event.commit().unwrap();
    let items = db.items(1, Container::Inventory).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!((items[0].template, items[0].amount), (10, 1));
    let journal = db.quest_journal(1).unwrap();
    assert_eq!(journal.len(), 3);
    for row in journal {
        assert_eq!(row.step, if row.id == 2 { 1 } else { 2 });
    }
}

#[test]
fn discard_rejects_stale_quantities_without_losing_the_stack() {
    let mut db = store();
    db.exchange(1, &[(10, 4)], 0).unwrap().unwrap();
    for amount in [0, 5, u32::MAX] {
        assert!(
            !db.remove_bag_amount(
                1,
                crate::ItemSlot {
                    container: crate::Container::Inventory,
                    slot: 0
                },
                amount
            )
            .unwrap()
        );
    }
    assert!(
        !db.remove_bag_amount(
            2,
            crate::ItemSlot {
                container: crate::Container::Inventory,
                slot: 0
            },
            1
        )
        .unwrap()
    );
    assert!(
        db.remove_bag_amount(
            1,
            crate::ItemSlot {
                container: crate::Container::Inventory,
                slot: 0
            },
            3
        )
        .unwrap()
    );
    assert!(
        !db.remove_bag_amount(
            1,
            crate::ItemSlot {
                container: crate::Container::Inventory,
                slot: 0
            },
            3
        )
        .unwrap()
    );
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
    assert!(
        db.remove_bag_amount(
            1,
            crate::ItemSlot {
                container: crate::Container::Inventory,
                slot: 0
            },
            1
        )
        .unwrap()
    );
    assert!(db.items(1, Container::Inventory).unwrap().is_empty());
}

#[test]
fn recovery_counts_stored_items_but_consumption_only_uses_the_bag() {
    use crate::{MoveItem, QuestRecovery, QuestRestore, QuestStart};
    let mut db = store();
    db.accept_quest(
        1,
        QuestStart {
            id: 7,
            step: 1,
            target_count: 1,
        },
    )
    .unwrap();
    db.exchange(1, &[(42, 2)], 0).unwrap().unwrap();
    db.exchange(2, &[(42, 8)], 0).unwrap().unwrap();
    let item = db.items(1, Container::Inventory).unwrap().pop().unwrap();
    db.move_item(
        1,
        MoveItem {
            from: item.position,
            to: Container::Vault,
            destination: Some(0),
            swap: false,
            expected_id: Some(item.db_id),
        },
    )
    .unwrap()
    .unwrap();
    let recovery = [QuestRecovery {
        quest: 7,
        step: 1,
        item: 42,
        amount: 3,
        bound: false,
    }];
    assert_eq!(
        db.restore_quest_items(1, &recovery).unwrap(),
        QuestRestore::Restored
    );
    assert_eq!(
        db.restore_quest_items(1, &recovery).unwrap(),
        QuestRestore::NothingMissing
    );
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
    assert!(db.exchange(1, &[(42, -2)], 100).unwrap().is_none());
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
    assert_eq!(db.items(1, Container::Vault).unwrap()[0].amount, 2);
    assert_eq!(db.money(1).unwrap(), 100000);
}

#[test]
fn exchange_and_sale_rollback_and_isolate_owners() {
    let mut db = store();
    assert_eq!(db.exchange(1, &[(10, 3)], -100).unwrap(), Some(99900));
    assert_eq!(db.exchange(1, &[(10, -4)], 100).unwrap(), None);
    assert_eq!(db.money(1).unwrap(), 99900);
    assert_eq!(db.exchange(1, &[(20, 1)], -100000).unwrap(), None);
    let items = db.items(1, Container::Inventory).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].amount, 3);
    let id = items[0].db_id;
    let mut sell = |owner, container, item, amount| {
        let stack = SaleStack {
            container,
            db_id: id,
            slot: 0,
            item,
            amount,
        };
        db.commit_storefront(owner, &[], &[stack], 50).unwrap()
    };
    assert!(!sell(2, Container::Inventory, 10, 1));
    assert!(!sell(1, Container::Inventory, 20, 1));
    assert!(!sell(1, Container::Pocket, 10, 1));
    assert!(!sell(1, Container::Inventory, 10, 4));
    assert!(!sell(1, Container::Inventory, 10, 0));
    assert!(sell(1, Container::Inventory, 10, 1));
    assert_eq!(
        (db.money(1).unwrap(), db.money(2).unwrap()),
        (99950, 100000)
    );
    assert_eq!(db.item(1, id).unwrap().unwrap().amount, 2);
}

#[test]
fn storefront_rolls_back_if_purchases_cannot_fit_after_sales() {
    let mut db = store();
    let stock: Vec<_> = (0..db.container_slots(1, Container::Inventory).unwrap())
        .map(|slot| (100 + slot, 2))
        .collect();
    db.exchange(1, &stock, 0).unwrap().unwrap();
    let item = db.items(1, Container::Inventory).unwrap().pop().unwrap();
    let mut sale = SaleStack {
        container: Container::Inventory,
        db_id: item.db_id,
        slot: item.position.slot,
        item: item.template,
        amount: 1,
    };
    assert!(
        !db.commit_storefront(1, &[(900, 1)], std::slice::from_ref(&sale), -100)
            .unwrap()
    );
    assert_eq!(db.money(1).unwrap(), 100_000);
    assert_eq!(db.item(1, item.db_id).unwrap().unwrap().amount, 2);

    sale.amount = 2;
    assert!(db.commit_storefront(1, &[(900, 1)], &[sale], -50).unwrap());
    let inventory = db.items(1, Container::Inventory).unwrap();
    assert_eq!(
        inventory.len() as u32,
        db.container_slots(1, Container::Inventory).unwrap()
    );
    let purchase = inventory.last().unwrap();
    assert_eq!(
        (purchase.position.slot, purchase.template),
        (item.position.slot, 900)
    );
    assert_eq!(db.money(1).unwrap(), 99_950);
}

#[test]
fn work_on_an_item_takes_its_costs_and_changes_it_together() {
    let mut db = store();
    db.exchange(1, &[(10, 1), (20, 2), (30, 1)], 0)
        .unwrap()
        .unwrap();
    let id = db.items(1, Container::Inventory).unwrap()[0].db_id;
    let read = |db: &Store| db.item(1, id).unwrap().unwrap();
    let amounts = |db: &Store| {
        (
            db.money(1).unwrap(),
            db.amount_in_bag(1, 20).unwrap(),
            db.amount_in_bag(1, 30).unwrap(),
        )
    };
    let fresh = read(&db);
    assert_eq!(fresh.condition(), ItemCondition::default());
    let damaged = ItemCondition {
        enchant: 3,
        failure_bonus: 250,
        damaged: true,
    };
    // Someone else's item, a missing material, too little money: nothing changes.
    for (owner, price, materials) in [
        (2, 0, &[][..]),
        (1, 100, &[(30, 1), (20, 3)]),
        (1, 100_001, &[(20, 1)]),
        (1, -1, &[(20, 1)]),
        (1, 100, &[(20, 0)]),
    ] {
        let done = db.work_on_item(owner, &fresh, damaged, price, materials);
        assert!(!done.unwrap(), "{owner} {price} {materials:?}");
        assert_eq!(read(&db).condition(), ItemCondition::default());
        assert_eq!(amounts(&db), (100_000, 2, 1));
    }
    let materials = [(20, 1), (30, 1)];
    assert!(
        db.work_on_item(1, &fresh, damaged, 100, &materials)
            .unwrap()
    );
    assert_eq!(read(&db).condition(), damaged);
    assert_eq!(amounts(&db), (99_900, 1, 0));
    // The same attempt sent twice finds a changed item.
    assert!(!db.work_on_item(1, &fresh, damaged, 0, &[]).unwrap());

    let broken = read(&db);
    let whole = ItemCondition {
        enchant: 3,
        ..Default::default()
    };
    db.connection
        .execute(
            "UPDATE inventory_items SET container=14 WHERE db_id=?1",
            [id],
        )
        .unwrap();
    assert!(!db.work_on_item(1, &broken, whole, 0, &[]).unwrap(), "worn");
    db.connection
        .execute(
            "UPDATE inventory_items SET container=0 WHERE db_id=?1",
            [id],
        )
        .unwrap();
    assert!(db.work_on_item(1, &broken, whole, 0, &[]).unwrap());
    assert_eq!(read(&db).condition(), whole);
}

#[test]
fn failed_attempts_keep_an_item_apart_from_plain_ones() {
    let mut db = store();
    db.exchange(1, &[(10, 1)], 0).unwrap().unwrap();
    let item = db.items(1, Container::Inventory).unwrap().remove(0);
    let tried = ItemCondition {
        failure_bonus: 125,
        ..Default::default()
    };
    assert!(db.work_on_item(1, &item, tried, 0, &[]).unwrap());
    db.exchange(1, &[(10, 1)], 0).unwrap().unwrap();
    let bonuses: Vec<_> = db
        .items(1, Container::Inventory)
        .unwrap()
        .iter()
        .map(|item| (item.amount, item.failure_bonus))
        .collect();
    assert_eq!(bonuses, [(1, 125), (1, 0)]);
    // Nor does a stack moved onto it from the bank join it while it is damaged.
    let moved = |db: &mut Store, stack| {
        let movement = MoveItem {
            from: stack,
            to: Container::Inventory,
            destination: Some(item.position.slot),
            swap: false,
            expected_id: None,
        };
        db.move_quantity(1, movement, 2, 10).unwrap()
    };
    let stack = ItemSlot {
        container: Container::Vault,
        slot: 0,
    };
    db.connection
        .execute_batch(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
             VALUES (1,10,100,0,2);
             UPDATE item_upgrades SET failure_bonus=0,damaged=1;",
        )
        .unwrap();
    assert_eq!(moved(&mut db, stack), crate::MoveOutcome::Rejected);
    db.connection
        .execute_batch("UPDATE item_upgrades SET failure_bonus=125,damaged=0;")
        .unwrap();
    assert_eq!(moved(&mut db, stack), crate::MoveOutcome::Rejected);

    let evolution = ItemEvolution {
        item: 10,
        enchant: 0,
        result: 11,
        result_enchant: 0,
        price: 0,
        materials: &[],
    };
    let tried = db.item(1, item.db_id).unwrap().unwrap();
    let damaged = ItemCondition {
        damaged: true,
        ..tried.condition()
    };
    assert!(db.work_on_item(1, &tried, damaged, 0, &[]).unwrap());
    let evolve = |db: &mut Store| db.evolve_item(1, item.db_id, &evolution).unwrap();
    assert_eq!(evolve(&mut db), EvolveOutcome::BadItem, "damaged");
    let broken = db.item(1, item.db_id).unwrap().unwrap();
    assert!(
        db.work_on_item(1, &broken, tried.condition(), 0, &[])
            .unwrap()
    );
    assert_eq!(evolve(&mut db), EvolveOutcome::Evolved);
    let evolved = db.item(1, item.db_id).unwrap().unwrap();
    assert_eq!((evolved.template, evolved.failure_bonus), (11, 0));
}

#[test]
fn gathering_is_atomic() {
    let mut db = store();
    assert!(!db.harvest(1, 5, 200, 0, 1000, 100).unwrap());
    assert!(db.gathering_cooldowns(1).unwrap().is_empty());
    assert!(db.harvest(1, 5, 200, 2, 1000, 100).unwrap());
    assert!(!db.harvest(1, 5, 200, 2, 1099, 100).unwrap());
    assert!(db.harvest(2, 5, 200, 2, 1099, 100).unwrap());
    assert!(db.harvest(1, 5, 200, 2, 1100, 100).unwrap());
    assert_eq!(db.gathering_cooldowns(1).unwrap(), [(5, 1200)]);
    assert_eq!(db.gathering_cooldowns(2).unwrap(), [(5, 1199)]);
}

#[test]
fn journal_version_moves_on_quest_writes_only() {
    use std::sync::atomic::Ordering;
    let mut db = store();
    let version = db.journal_version();
    let start = version.load(Ordering::Acquire);
    db.activate_crests(1, &[25002]).unwrap();
    assert_eq!(version.load(Ordering::Acquire), start);
    assert!(db.gm_set_quest_step(1, 59901, 1, 0).unwrap());
    assert!(version.load(Ordering::Acquire) > start);
}

#[test]
fn dungeon_clears_count_per_character_and_continent() {
    let mut db = store();
    assert!(db.dungeon_clears(1).unwrap().is_empty());
    assert_eq!(db.record_dungeon_clear(1, 9781, 0).unwrap(), 1);
    assert_eq!(db.record_dungeon_clear(1, 9781, 0).unwrap(), 2);
    assert_eq!(db.record_dungeon_clear(1, 9827, 0).unwrap(), 1);
    assert_eq!(db.record_dungeon_clear(2, 9781, 0).unwrap(), 1);
    let mut clears = db.dungeon_clears(1).unwrap();
    clears.sort_unstable();
    assert_eq!(clears, [(9781, 2), (9827, 1)]);
}

#[test]
fn a_clear_pays_once_per_copy() {
    let mut db = store();
    let terms = |copy| crate::RunTerms {
        continent: 9031,
        copy,
        day: 1,
        ..Default::default()
    };
    let pay = crate::ReputationPay {
        reputation: 610,
        points: 100,
        most: 250,
    };
    let mut gained = Vec::new();
    for copy in [7, 7, 8, 9] {
        assert_eq!(
            db.has_paid_in(1, 9031, copy).unwrap(),
            copy == 7 && !gained.is_empty()
        );
        db.enter_run(1, &terms(copy)).unwrap().unwrap();
        db.pay_run(1, &terms(copy)).unwrap().unwrap();
        assert!(db.has_paid_in(1, 9031, copy).unwrap());
        let (_, paid) = db.clear_dungeon(1, 9031, copy, Some(pay)).unwrap();
        gained.push(paid.map(|paid| (paid.gained, paid.lost)));
    }
    // The second clear of the first copy pays nothing, and no more fits than the most.
    assert_eq!(
        gained,
        [Some((100, 0)), None, Some((100, 0)), Some((50, 50))]
    );
    assert_eq!(db.reputations(1).unwrap(), [(610, 250)]);
}

#[test]
fn a_dungeon_knows_once_where_a_character_came_from() {
    let mut db = store();
    let (inside, home) = ((9087, [1.0, 2.0, 3.0], 4), (5, [6.0, 7.0, 8.0], -9));
    let exit = (7001, [11.0, 12.0, 13.0], 14);
    let stands = |db: &Store| {
        let sql = "SELECT zone_id,x FROM characters WHERE id=1";
        let place = db
            .connection
            .query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)));
        place.unwrap()
    };
    db.enter_dungeon(1, inside, home).unwrap();
    assert_eq!(stands(&db), (9087, 1.0));
    assert_eq!(db.leave_dungeon(1, 9087, Some(exit)).unwrap(), Some(home));
    assert_eq!(stands(&db), (5, 6.0));
    // It is asked once; then only the exit is left.
    assert_eq!(db.leave_dungeon(1, 9087, None).unwrap(), None);
    assert_eq!(stands(&db), (5, 6.0));
    assert_eq!(db.leave_dungeon(1, 9087, Some(exit)).unwrap(), Some(exit));
    assert_eq!(stands(&db), (7001, 11.0));
    // Whoever is somewhere else has left it another way.
    db.enter_dungeon(1, inside, home).unwrap();
    assert_eq!(db.leave_dungeon(1, 7001, None).unwrap(), None);
    assert_eq!(db.leave_dungeon(1, 9087, None).unwrap(), None);
}

#[test]
fn bag_slots_grow_by_eight_to_the_limit_and_failed_payments_change_nothing() {
    use crate::{ExpandOutcome::*, ExpansionCost};
    let mut db = store();
    let bag = Container::Inventory;
    let prices = [15_000, 30_000, 800_000];
    let mut buy = |cost: ExpansionCost<'_>| db.expand_container(1, bag, cost).unwrap();
    assert_eq!(buy(ExpansionCost::Gold(&prices)), Expanded(48));
    assert_eq!(buy(ExpansionCost::Gold(&prices)), Expanded(56));
    assert_eq!(buy(ExpansionCost::Gold(&prices)), CannotPay);
    assert_eq!(buy(ExpansionCost::Gold(&prices[..2])), Limit);
    let tickets = ExpansionCost::Tickets {
        items: &[99202, 99203],
        amounts: &[1; 10],
    };
    assert_eq!(buy(tickets), CannotPay);
    for slots in (64..=120).step_by(8) {
        assert_eq!(buy(ExpansionCost::Free), Expanded(slots));
    }
    assert_eq!(buy(ExpansionCost::Free), Limit);
    assert_eq!(db.gold_expansions(1).unwrap(), 2);
    assert_eq!(db.money(1).unwrap(), 55_000);
    assert_eq!(db.container_slots(2, bag).unwrap(), 40);

    // Every slot of the larger bag can be used, and an extra pocket pays in tickets.
    let stock: Vec<_> = (0..120).map(|slot| (100 + slot, 1)).collect();
    assert!(db.exchange(1, &stock, 0).unwrap().is_some());
    assert!(db.exchange(1, &[(99, 1)], 0).unwrap().is_none());
    db.exchange(2, &[(99205, 12)], 0).unwrap().unwrap();
    let tickets = ExpansionCost::Tickets {
        items: &[99205],
        amounts: &[4, 7, 10],
    };
    let mut buy = || db.expand_container(2, Container::Pocket, tickets).unwrap();
    assert_eq!(
        (buy(), buy(), buy()),
        (Expanded(24), Expanded(32), CannotPay)
    );
    assert_eq!(db.items(2, bag).unwrap()[0].amount, 1);
}

#[test]
fn dismantling_replaces_its_items_at_once_or_changes_nothing() {
    use crate::{DismantleInput, DismantleOutcome::*, DismantleOutput};
    let mut db = store();
    let slots = db.container_slots(1, Container::Inventory).unwrap();
    let stock: Vec<_> = (0..slots).map(|slot| (100 + slot, 3)).collect();
    db.exchange(1, &stock, 0).unwrap().unwrap();
    let bag = |db: &Store| {
        let items = db.items(1, Container::Inventory).unwrap();
        items
            .iter()
            .map(|item| (item.db_id, item.template, item.amount))
            .collect::<Vec<_>>()
    };
    let before = bag(&db);
    let input = |index: usize, amount| DismantleInput {
        db_id: before[index].0,
        item: before[index].1,
        enchant: 0,
        amount,
    };
    // Part of a stack frees no slot, so a new item has no room in a full bag. The first
    // output would have joined its stack and must be taken back as well.
    let outputs = [(139, 5), (900, 2)].map(|(item, amount)| DismantleOutput { item, amount });
    let full = db.dismantle(1, &[input(0, 2)], &outputs).unwrap();
    assert_eq!((full, bag(&db)), (Full, before.clone()));
    // A stack that is smaller, enchanted, another item or somebody else's stops everything.
    let other = |change: fn(&mut DismantleInput)| {
        let mut input = input(1, 1);
        change(&mut input);
        input
    };
    for wrong in [
        other(|input| input.amount = 4),
        other(|input| input.enchant = 1),
        other(|input| input.item = 100),
        other(|input| input.db_id = 9_999),
    ] {
        let changed = db.dismantle(1, &[input(0, 3), wrong], &outputs).unwrap();
        assert_eq!((changed, bag(&db)), (Changed, before.clone()));
    }
    let stolen = db.dismantle(2, &[input(0, 3)], &outputs).unwrap();
    assert_eq!((stolen, bag(&db)), (Changed, before.clone()));

    // The whole stack makes room for the new item in its slot.
    let inputs = [input(0, 3), input(1, 1)];
    assert_eq!(db.dismantle(1, &inputs, &outputs).unwrap(), Dismantled);
    let after = bag(&db);
    assert_eq!(after.len(), before.len());
    assert_eq!((after[0].1, after[0].2), (900, 2));
    assert_eq!(after[1], (before[1].0, 101, 2));
    assert_eq!(after[39], (before[39].0, 139, 8));
}

#[test]
fn dismantling_takes_items_from_the_pocket_but_not_from_the_bank_or_the_body() {
    use crate::{DismantleInput, DismantleOutcome::*, DismantleOutput};
    let mut db = store();
    db.exchange(1, &[(100, 2)], 0).unwrap().unwrap();
    let id = db.items(1, Container::Inventory).unwrap()[0].db_id;
    let input = [DismantleInput {
        db_id: id,
        item: 100,
        enchant: 0,
        amount: 1,
    }];
    for (container, outcome) in [
        (Container::Vault, Changed),
        (Container::Equipment, Changed),
        (Container::Pocket, Dismantled),
    ] {
        let place = "UPDATE inventory_items SET container=?2 WHERE db_id=?1";
        db.connection
            .execute(place, params![id, container as u32])
            .unwrap();
        let output = DismantleOutput {
            item: 900,
            amount: 1,
        };
        assert_eq!(db.dismantle(1, &input, &[output]).unwrap(), outcome);
    }
    // Nor does it take what holds a crystal.
    let crystal = |db: &Store, sql: &str| db.connection.execute(sql, [id]).unwrap();
    crystal(
        &db,
        "INSERT INTO item_crystals(instance,socket,item_id) VALUES (?1,0,20)",
    );
    assert_eq!(db.dismantle(1, &input, &[]).unwrap(), Changed);
    crystal(&db, "DELETE FROM item_crystals WHERE instance=?1");
    assert_eq!(db.items(1, Container::Pocket).unwrap()[0].amount, 1);
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].template, 900);
}

#[test]
fn dismantling_keeps_outputs_within_their_stack_size() {
    use crate::{DismantleInput, DismantleOutcome::*, DismantleOutput};
    let mut db = store();
    let slots = db.container_slots(1, Container::Inventory).unwrap();
    // All but one slot are taken: seven of the item, two inputs and other things.
    let stock: Vec<_> = [(900, 7), (100, 2)]
        .into_iter()
        .chain((2..slots - 1).map(|slot| (1_000 + slot, 1)))
        .collect();
    db.exchange(1, &stock, 0).unwrap().unwrap();
    let amounts = |db: &Store, item| {
        let bag = db.items(1, Container::Inventory).unwrap();
        bag.iter()
            .filter(|held| held.template == item)
            .map(|held| held.amount)
            .collect::<Vec<_>>()
    };
    let id = db.items(1, Container::Inventory).unwrap()[1].db_id;
    let input = |amount| {
        [DismantleInput {
            db_id: id,
            item: 100,
            enchant: 0,
            amount,
        }]
    };
    let output = |item, amount| [DismantleOutput { item, amount }];
    db.limit_stacks(|item| match item {
        900 => 10,
        206_858 => 1,
        _ => u32::MAX,
    })
    .unwrap();
    // Two items that do not stack need two slots, and only one is free.
    let single = output(206_858, 2);
    assert_eq!(db.dismantle(1, &input(1), &single).unwrap(), Full);
    assert_eq!(
        (amounts(&db, 100), amounts(&db, 206_858)),
        (vec![2], vec![])
    );
    // Three of eight top up the old stack, the rest starts a new one.
    let some = output(900, 8);
    assert_eq!(db.dismantle(1, &input(1), &some).unwrap(), Dismantled);
    assert_eq!(amounts(&db, 900), [10, 5]);
    // The last input frees one slot, still one too few; without another item it is enough.
    assert_eq!(db.dismantle(1, &input(1), &single).unwrap(), Full);
    db.exchange(1, &[(1_002, -1)], 0).unwrap().unwrap();
    assert_eq!(db.dismantle(1, &input(1), &single).unwrap(), Dismantled);
    assert_eq!(amounts(&db, 206_858), [1, 1]);
}

#[test]
fn a_journey_takes_the_first_fare_that_can_be_paid_or_nothing() {
    use crate::Fare;
    let mut db = store();
    let money = db.money(1).unwrap();
    db.exchange(1, &[(133, 2)], 0).unwrap().unwrap();
    let town = (7005, [1.0, 2.0, 3.0]);
    let too_much = Fare::Gold(money + 1);
    let scroll = Fare::Item {
        item: 133,
        db_id: None,
    };
    let place = |db: &Store| {
        db.connection
            .query_row("SELECT zone_id,x FROM characters WHERE id=1", [], |row| {
                Ok((row.get::<_, i32>(0)?, row.get::<_, f32>(1)?))
            })
            .unwrap()
    };
    let home = place(&db);
    assert!(!db.depart(1, town, 5, &[too_much, Fare::Pass(134)]).unwrap());
    assert_eq!((place(&db), db.money(1).unwrap()), (home, money));

    // The scroll pays although the money would not, and the money is left alone.
    assert!(
        db.depart(1, town, 5, &[too_much, scroll, Fare::Gold(1)])
            .unwrap()
    );
    assert_eq!(place(&db), (7005, 1.0));
    assert_eq!(db.money(1).unwrap(), money);
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
    // A pass stays, and a journey without fares is free.
    assert!(db.depart(1, town, 5, &[Fare::Pass(133)]).unwrap());
    assert!(db.depart(1, town, 5, &[]).unwrap());
    assert!(db.depart(1, town, 5, &[Fare::Gold(money)]).unwrap());
    assert_eq!(db.money(1).unwrap(), 0);
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
}

#[test]
fn tokens_and_goods_change_hands_together_or_not_at_all() {
    const TOKEN: u32 = 98309;
    let mut db = store();
    db.limit_stacks(|_| 10).unwrap();
    db.exchange(1, &[(TOKEN, 25)], 0).unwrap().unwrap();
    db.exchange(2, &[(TOKEN, 10)], 0).unwrap().unwrap();
    let held = |db: &Store| -> Vec<_> {
        let items = db.items(1, Container::Inventory).unwrap();
        items.iter().map(|row| (row.template, row.amount)).collect()
    };
    let before = held(&db);

    // Too few, although another character has the rest; a free purchase does not exist.
    for cost in [26, 35, u32::MAX, 0] {
        let outcome = db.buy_with_tokens(1, TOKEN, cost, &[(50, 1)]).unwrap();
        assert_eq!(outcome, ShopPurchase::TooLittle);
    }
    // The first item would fit, all of them do not.
    let slots = db.container_slots(1, Container::Inventory).unwrap();
    let goods = [(50, 1), (51, slots * 10)];
    let outcome = db.buy_with_tokens(1, TOKEN, 25, &goods).unwrap();
    assert_eq!(outcome, ShopPurchase::BagFull);
    assert_eq!(held(&db), before);

    // Two purchases that each could pay alone: the second finds too few.
    let buy = |db: &mut Store| db.buy_with_tokens(1, TOKEN, 15, &[(50, 12)]).unwrap();
    assert_eq!(buy(&mut db), ShopPurchase::Bought);
    let after = held(&db);
    assert_eq!(after.iter().map(|row| row.1).sum::<u32>(), 10 + 12);
    assert_eq!(buy(&mut db), ShopPurchase::TooLittle);
    assert_eq!(held(&db), after);
    assert_eq!(db.items(2, Container::Inventory).unwrap()[0].amount, 10);

    // Tokens in the extra pocket pay the rest.
    let pocket = "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                  VALUES (1,98309,101,3,8)";
    db.connection.execute(pocket, []).unwrap();
    assert_eq!(buy(&mut db), ShopPurchase::Bought);
    assert_eq!(held(&db).iter().map(|row| row.1).sum::<u32>(), 12 + 12);
    assert_eq!(db.items(1, Container::Pocket).unwrap()[0].amount, 3);
    assert_eq!(buy(&mut db), ShopPurchase::TooLittle);
    assert_eq!(db.items(1, Container::Pocket).unwrap()[0].amount, 3);
}

#[test]
fn every_way_to_receive_an_item_binds_and_draws_once() {
    const BOUND: u32 = 40;
    const FREE: u32 = 41;
    let mut db = store();
    db.limit_stacks(|item| if item == 10 { 10 } else { 1 })
        .unwrap();
    // One lies in the mailbox from before.
    let parcel = |item_id| crate::NewParcel {
        sender: "Mail",
        title: "",
        body: "",
        money: 0,
        item_id,
        item_amount: 1,
    };
    let letters = [BOUND, FREE].map(|item| db.create_parcel(1, &parcel(item)).unwrap().unwrap());
    db.bind_on_pickup(|item| item == BOUND).unwrap();
    // Each new free item draws the next number.
    let next = std::sync::atomic::AtomicI32::new(1);
    db.roll_options(move |item, _| {
        let draw = || vec![next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)];
        Ok((item == FREE).then(|| crate::NewOptions::Drawn([draw(), draw()])))
    })
    .unwrap();
    let mut bags = 0;
    let mut received = |db: &mut Store, way: &str| {
        bags += 1;
        let bag = db.items(1, Container::Inventory).unwrap();
        let of = |kind| -> Vec<bool> {
            let kind = bag.iter().filter(|item| item.template == kind);
            kind.map(|item| item.soulbound).collect()
        };
        assert_eq!(of(BOUND), vec![true; bags], "{way}");
        assert_eq!(of(FREE), vec![false; bags], "{way}");
        // The letters were written before anything was drawn.
        let mut drawn: Vec<i32> = bag
            .iter()
            .filter(|item| item.template == FREE && !item.state.options[0].is_empty())
            .flat_map(|item| item.state.options.concat())
            .collect();
        drawn.sort_unstable();
        let unmade = usize::from(bags >= 7);
        let expected: Vec<i32> = (1..).take((bags - unmade) * 2).collect();
        assert_eq!(drawn, expected, "{way}");
    };
    db.exchange(1, &[(10, 5), (BOUND, 1), (FREE, 1)], 0)
        .unwrap()
        .unwrap();
    received(&mut db, "a quest reward or the web shop");
    for item in [BOUND, FREE] {
        db.grant_loot(1, item, 1, 0).unwrap().unwrap();
    }
    received(&mut db, "loot");
    let goods = [(BOUND, 1), (FREE, 1)];
    assert!(db.commit_storefront(1, &goods, &[], -5).unwrap());
    received(&mut db, "a merchant");
    let bought = db.buy_with_tokens(1, 10, 1, &goods).unwrap();
    assert_eq!(bought, crate::ShopPurchase::Bought);
    received(&mut db, "a token shop");
    db.set_reputation(1, 609, 5).unwrap();
    let bought = db.buy_with_points(1, 609, 5, &goods).unwrap();
    assert_eq!(bought, crate::ShopPurchase::Bought);
    received(&mut db, "a shop for points");
    for (node, item) in [(1, BOUND), (2, FREE)] {
        assert!(db.harvest(1, node, item, 1, 0, 1).unwrap());
    }
    received(&mut db, "gathering");
    for letter in letters {
        let taken = db.claim_parcel(1, letter).unwrap();
        assert!(matches!(taken, crate::TakeParcel::Taken { .. }));
    }
    received(&mut db, "mail");
    let given = [BOUND, FREE].map(|item| crate::QuestItemChange {
        item,
        amount: 8,
        mode: crate::QuestItemMode::RestoreMissing { bound: false },
    });
    let start = crate::QuestStart {
        id: 1,
        step: 1,
        target_count: 1,
    };
    assert!(db.accept_quest_with_items(1, start, &given).unwrap());
    received(&mut db, "a quest item");
}

#[test]
fn what_a_monster_drops_may_be_identified_where_a_reward_is_not() {
    const SWORD: u32 = 41;
    let mut db = store();
    db.roll_options(|_, dropped| {
        Ok(Some(if dropped {
            crate::NewOptions::Drawn([vec![1], vec![2]])
        } else {
            crate::NewOptions::Unidentified(2)
        }))
    })
    .unwrap();
    db.limit_stacks(|_| 1).unwrap();
    db.grant_drop(1, SWORD, 1, 0).unwrap().unwrap();
    db.grant_loot(1, SWORD, 1, 0).unwrap().unwrap();
    let bag = db.items(1, Container::Inventory).unwrap();
    let made: Vec<_> = bag
        .iter()
        .map(|item| (item.state.options.clone(), item.state.traits.unidentified))
        .collect();
    assert_eq!(made, [([vec![1], vec![2]], 0), ([vec![], vec![]], 2)]);
    assert!(!bag[1].is_plain(), "it must not lose its state on the way");
    // The list of mails and what was taken out tell the grade.
    let parcel = crate::NewParcel {
        sender: "Mail",
        title: "",
        body: "",
        money: 0,
        item_id: SWORD,
        item_amount: 1,
    };
    let letter = db.create_parcel(1, &parcel).unwrap().unwrap();
    let page = db.mail_page(1, crate::Mailbox::Received, 1, false).unwrap();
    assert_eq!(page.parcels[0].items[0].unidentified, 2);
    let taken = db.claim_parcels(1, &[letter]).unwrap().taken;
    assert_eq!(taken[0].items[0].unidentified, 2);
}

#[test]
fn an_item_keeps_what_it_drew_wherever_it_goes() {
    const SWORD: u32 = 41;
    let mut db = store();
    db.limit_stacks(|item| if item == 10 { 10 } else { 1 })
        .unwrap();
    let next = std::sync::atomic::AtomicI32::new(1);
    db.roll_options(move |item, _| {
        let draw = || vec![next.fetch_add(1, std::sync::atomic::Ordering::Relaxed), 7];
        Ok((item == SWORD).then(|| crate::NewOptions::Drawn([draw(), draw()])))
    })
    .unwrap();
    // A system mail draws when it is written, not when it is opened.
    let parcel = crate::NewParcel {
        sender: "Mail",
        title: "",
        body: "",
        money: 0,
        item_id: SWORD,
        item_amount: 1,
    };
    let letter = db.create_parcel(1, &parcel).unwrap().unwrap();
    db.grant_loot(1, SWORD, 1, 0).unwrap().unwrap();
    assert!(matches!(
        db.claim_parcel(1, letter).unwrap(),
        crate::TakeParcel::Taken { .. }
    ));
    let bag = db.items(1, Container::Inventory).unwrap();
    let options: Vec<_> = bag.iter().map(|item| item.state.options.clone()).collect();
    assert_eq!(
        options,
        [[vec![3, 7], vec![4, 7]], [vec![1, 7], vec![2, 7]]]
    );
    // Traded, stored, taken out and worn.
    let sword = &bag[0];
    let offer = crate::TradeOffer {
        owner: 1,
        money: 0,
        items: vec![crate::TradeItem {
            db_id: sword.db_id,
            template: SWORD,
            amount: 1,
            condition: sword.condition(),
            state: sword.state.clone(),
            stackable: false,
        }],
    };
    let nothing = crate::TradeOffer {
        owner: 2,
        money: 0,
        items: Vec::new(),
    };
    let done = db.settle_trade(&[offer, nothing]).unwrap();
    assert_eq!(done, crate::TradeOutcome::Done);
    for (from, to) in [
        (Container::Inventory, Container::Vault),
        (Container::Vault, Container::Inventory),
        (Container::Inventory, Container::Equipment),
    ] {
        let item = db.items(2, from).unwrap().remove(0);
        let movement = MoveItem {
            from: item.position,
            to,
            destination: Some(1),
            swap: true,
            expected_id: None,
        };
        assert!(db.move_item(2, movement).unwrap().is_some());
    }
    let worn = db.items(2, Container::Equipment).unwrap().remove(0);
    assert_eq!(worn.state.options, options[0]);
    // An item that cannot be drawn is not made at all.
    db.roll_options(|_, _| Err(std::io::Error::other("no randomness")))
        .unwrap();
    assert!(db.grant_loot(1, SWORD, 1, 0).is_err());
    assert_eq!(db.items(1, Container::Inventory).unwrap().len(), 1);
}
