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
        db.accomplish_achievement_with_rewards(1, 19, 100, &[(99, 2), (98, 1)], 40, false)
            .unwrap(),
        Some(true)
    );
    assert_eq!(db.money(1).unwrap(), money + 40);
    let mut parcels: Vec<_> = db
        .list_parcels(1)
        .unwrap()
        .into_iter()
        .map(|parcel| (parcel.item_id, parcel.item_amount, parcel.money))
        .collect();
    parcels.sort_unstable();
    assert_eq!(parcels, [(98, 1, 0), (99, 2, 0)]);
    // A second evaluation neither completes it again nor pays twice.
    assert_eq!(
        db.accomplish_achievement_with_rewards(1, 19, 200, &[(99, 2)], 40, false)
            .unwrap(),
        None
    );
    assert_eq!(db.money(1).unwrap(), money + 40);
    assert_eq!(db.list_parcels(1).unwrap().len(), 2);
    assert_eq!(db.accomplished_achievements(1).unwrap(), [(19, 100)]);
}

#[test]
fn parcel_claim_rolls_back_until_space_is_available_and_pays_once() {
    let mut db = store();
    let stock: Vec<_> = (0..db.container_slots(1, Container::Inventory).unwrap())
        .map(|slot| (100 + slot, 1))
        .collect();
    db.exchange(1, &stock, 0).unwrap().unwrap();
    let id = db
        .create_parcel(
            1,
            &crate::NewParcel {
                sender: "GM",
                title: "Gift",
                body: "Attached",
                money: 25,
                item_id: 99,
                item_amount: 2,
            },
        )
        .unwrap();
    let balance = db.money(1).unwrap();
    assert!(!db.claim_parcel(2, id).unwrap());
    assert!(!db.claim_parcel(1, id).unwrap());
    let parcel = db.get_parcel(1, id).unwrap().unwrap();
    assert_eq!(
        (
            parcel.money,
            parcel.item_id,
            parcel.item_amount,
            parcel.claimed
        ),
        (25, 99, 2, false)
    );
    assert_eq!(db.money(1).unwrap(), balance);
    db.exchange(1, &[(100, -1)], 0).unwrap().unwrap();
    assert!(db.claim_parcel(1, id).unwrap());
    assert!(!db.claim_parcel(1, id).unwrap());
    assert_eq!(db.money(1).unwrap(), balance + 25);
    assert!(db.list_parcels(1).unwrap()[0].claimed);
    assert_eq!(
        db.items(1, Container::Inventory)
            .unwrap()
            .iter()
            .find(|i| i.template == 99)
            .unwrap()
            .amount,
        2
    );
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
        assert!(!db.remove_inventory_amount(1, 0, amount).unwrap());
    }
    assert!(!db.remove_inventory_amount(2, 0, 1).unwrap());
    assert!(db.remove_inventory_amount(1, 0, 3).unwrap());
    assert!(!db.remove_inventory_amount(1, 0, 3).unwrap());
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
    assert!(db.remove_inventory_amount(1, 0, 1).unwrap());
    assert!(db.items(1, Container::Inventory).unwrap().is_empty());
}

#[test]
fn recovery_counts_stored_items_but_consumption_only_uses_the_bag() {
    use crate::{MoveItem, QuestRecovery, QuestStart};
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
    }];
    assert!(db.restore_quest_items(1, &recovery).unwrap());
    assert!(!db.restore_quest_items(1, &recovery).unwrap());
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
    assert_eq!(db.sell_inventory(2, id, 10, 1, 50).unwrap(), None);
    assert_eq!(db.sell_inventory(1, id, 20, 1, 50).unwrap(), None);
    assert_eq!(db.sell_inventory(1, id, 10, 1, 50).unwrap(), Some(99950));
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
    assert_eq!(moved(&mut db, stack), None);
    db.connection
        .execute_batch("UPDATE item_upgrades SET failure_bonus=125,damaged=0;")
        .unwrap();
    assert_eq!(moved(&mut db, stack), None);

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
fn companion_registration_and_gathering_are_atomic() {
    let mut db = store();
    assert!(!db.register_companion(1, 100, None).unwrap());
    assert!(db.companions(1).unwrap().is_empty());
    assert!(db.exchange(1, &[(100, 2)], 0).unwrap().is_some());
    assert!(db.register_companion(1, 100, None).unwrap());
    assert!(!db.register_companion(1, 100, None).unwrap());
    assert_eq!(db.companions(1).unwrap(), [100]);
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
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
    db.set_crest(1, 25002, true).unwrap();
    assert_eq!(version.load(Ordering::Acquire), start);
    assert!(db.gm_set_quest_step(1, 59901, 1, 0).unwrap());
    assert!(version.load(Ordering::Acquire) > start);
}

#[test]
fn dungeon_clears_count_per_character_and_continent() {
    let db = store();
    assert!(db.dungeon_clears(1).unwrap().is_empty());
    assert_eq!(db.record_dungeon_clear(1, 9781).unwrap(), 1);
    assert_eq!(db.record_dungeon_clear(1, 9781).unwrap(), 2);
    assert_eq!(db.record_dungeon_clear(1, 9827).unwrap(), 1);
    assert_eq!(db.record_dungeon_clear(2, 9781).unwrap(), 1);
    let mut clears = db.dungeon_clears(1).unwrap();
    clears.sort_unstable();
    assert_eq!(clears, [(9781, 2), (9827, 1)]);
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
