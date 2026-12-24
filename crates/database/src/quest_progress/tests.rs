// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::Container;
use std::path::Path;
use tera_protocol::packets::C_CREATE_USER;

fn start(id: i32, step: i32, target_count: i32) -> QuestStart {
    QuestStart {
        id,
        step,
        target_count,
    }
}

fn item(id: u32, amount: i32) -> QuestItemChange {
    QuestItemChange {
        item: id,
        amount,
        mode: QuestItemMode::Exact,
    }
}

#[test]
fn recovery_checks_active_step_owner_and_missing_quantity() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    db.create(
        "first",
        &C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let recovery = [QuestRecovery {
        quest: 100,
        step: 1,
        item: 12,
        amount: 2,
        bound: false,
    }];
    assert_eq!(
        db.restore_quest_items(1, &recovery).unwrap(),
        QuestRestore::NothingMissing
    );
    db.accept_quest(1, start(100, 1, 1)).unwrap();
    assert_eq!(
        db.restore_quest_items(2, &recovery).unwrap(),
        QuestRestore::NothingMissing
    );
    db.exchange(1, &[(12, 1)], 0).unwrap().unwrap();
    assert_eq!(
        db.restore_quest_items(1, &recovery).unwrap(),
        QuestRestore::Restored
    );
    assert_eq!(
        db.restore_quest_items(1, &recovery).unwrap(),
        QuestRestore::NothingMissing
    );
    assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 2);
    db.exchange(1, &[(12, -2)], 0).unwrap().unwrap();
    db.advance_quest(
        1,
        100,
        1,
        &QuestTransition {
            next_step: 2,
            next_target_count: 1,
            complete: false,
            effects: QuestEffects::default(),
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        db.restore_quest_items(1, &recovery).unwrap(),
        QuestRestore::NothingMissing
    );
    assert!(db.items(1, Container::Inventory).unwrap().is_empty());
}

#[test]
fn recovery_finds_items_in_every_container_and_adds_all_or_none() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    let hero = C_CREATE_USER {
        Name: "Alice".into(),
        ..Default::default()
    };
    db.create("first", &hero).unwrap();
    db.accept_quest(1, start(100, 1, 1)).unwrap();
    let want = |item| QuestRecovery {
        quest: 100,
        step: 1,
        item,
        amount: 1,
        bound: false,
    };
    for container in [
        Container::Inventory,
        Container::Pocket,
        Container::Vault,
        Container::Equipment,
    ] {
        db.exchange(1, &[(12, 1)], 0).unwrap().unwrap();
        let place = "UPDATE inventory_items SET container=?1";
        db.connection.execute(place, [container as u32]).unwrap();
        assert_eq!(
            db.restore_quest_items(1, &[want(12)]).unwrap(),
            QuestRestore::NothingMissing
        );
        db.connection
            .execute("DELETE FROM inventory_items", [])
            .unwrap();
    }
    // One free slot is not enough for two different items.
    let slots = db.container_slots(1, Container::Inventory).unwrap();
    let stock: Vec<_> = (1..slots).map(|slot| (100 + slot, 1)).collect();
    db.exchange(1, &stock, 0).unwrap().unwrap();
    assert_eq!(
        db.restore_quest_items(1, &[want(12), want(13)]).unwrap(),
        QuestRestore::BagFull
    );
    let bag = db.items(1, Container::Inventory).unwrap();
    assert_eq!(bag.len(), stock.len());
}

#[test]
fn bound_recovery_copies_keep_to_their_own_stack() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    let hero = C_CREATE_USER {
        Name: "Alice".into(),
        ..Default::default()
    };
    db.create("first", &hero).unwrap();
    db.accept_quest(1, start(100, 1, 1)).unwrap();
    db.exchange(1, &[(12, 1)], 0).unwrap().unwrap();
    for amount in [2, 3] {
        let recovery = QuestRecovery {
            quest: 100,
            step: 1,
            item: 12,
            amount,
            bound: true,
        };
        db.restore_quest_items(1, &[recovery]).unwrap();
    }
    db.exchange(1, &[(12, 4)], 0).unwrap().unwrap();
    let bag = db.items(1, Container::Inventory).unwrap();
    let stacks: Vec<_> = bag.iter().map(|row| (row.amount, row.soulbound)).collect();
    assert_eq!(stacks, [(5, false), (2, true)]);
}

#[test]
fn repeat_turn_in_restarts_progress_and_enforces_the_saved_limit() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    assert!(
        db.create(
            "first",
            &C_CREATE_USER {
                Name: "Alice".into(),
                ..Default::default()
            }
        )
        .unwrap()
    );
    let restart = start(100, 1, 1);
    assert!(db.accept_quest(1, restart).unwrap());
    let effects = QuestEffects {
        items: vec![item(20, 1)],
        ..Default::default()
    };
    for last in [false, true] {
        assert!(
            !db.repeat_quest_at_step(1, 100, 0, &effects, restart, 2)
                .unwrap()
        );
        let ready = db
            .record_objectives(1, 100, 1, &[(0, 1)], &QuestTransition::default())
            .unwrap()
            .unwrap();
        assert_eq!(ready.step, 0);
        assert!(
            db.repeat_quest_at_step(1, 100, 0, &effects, restart, 2)
                .unwrap()
        );
        let saved = &db.quest_journal(1).unwrap()[0];
        assert_eq!((saved.step, saved.completed), (i32::from(!last), last));
    }
    assert!(
        !db.repeat_quest_at_step(1, 100, 0, &effects, restart, 2)
            .unwrap()
    );
}

#[test]
fn progression_rewards_and_follow_ups_are_transactional() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    assert!(
        db.create(
            "first",
            &C_CREATE_USER {
                Name: "Alice".into(),
                ..Default::default()
            },
        )
        .unwrap()
    );
    assert!(db.accept_quest(1, start(100, 1, 2)).unwrap());
    assert!(!db.accept_quest(1, start(100, 1, 2)).unwrap());
    assert!(!db.accept_quest(2, start(100, 1, 2)).unwrap());
    let mut transition = QuestTransition {
        next_step: 2,
        next_target_count: 0,
        complete: false,
        effects: QuestEffects {
            items: vec![item(10, -1), item(20, 1)],
            ..Default::default()
        },
    };
    let progress = db
        .record_objectives(1, 100, 1, &[(0, 2)], &transition)
        .unwrap()
        .unwrap();
    assert_eq!((progress.step, progress.progress), (1, 1));
    assert!(
        db.record_objectives(2, 100, 1, &[(0, 2)], &transition)
            .unwrap()
            .is_none()
    );
    assert!(
        db.record_objectives(1, 100, 1, &[(0, 2)], &transition)
            .unwrap()
            .is_none()
    );
    let mut counts = [0];
    db.quest_objectives(1, 100, 1, &mut counts).unwrap();
    assert_eq!(counts, [1]);
    assert!(db.exchange(1, &[(10, 1)], 0).unwrap().is_some());
    let advanced = db
        .record_objectives(1, 100, 1, &[(0, 2)], &transition)
        .unwrap()
        .unwrap();
    assert_eq!((advanced.step, advanced.progress), (2, 0));
    assert!(
        db.record_objectives(1, 100, 1, &[(0, 2)], &transition)
            .unwrap()
            .is_none()
    );
    transition = QuestTransition::default();
    assert_eq!(
        db.advance_quest(1, 100, 2, &transition)
            .unwrap()
            .unwrap()
            .step,
        0
    );
    let mut effects = QuestEffects {
        items: vec![item(30, -1)],
        progression: Some(CharacterProgression {
            level: 2,
            exp: 500,
            hp: 3000,
            mp: 1000,
            money: 100500,
        }),
        ..Default::default()
    };
    assert!(
        !db.complete_quest(1, 100, &effects, &[start(101, 1, 1)])
            .unwrap()
    );
    assert_eq!(db.money(1).unwrap(), 100000);
    assert!(db.quest_completion_times(1).unwrap().is_empty());
    effects.items = vec![item(30, 2)];
    assert!(
        db.complete_quest(1, 100, &effects, &[start(101, 1, 1)])
            .unwrap()
    );
    assert!(!db.complete_quest(1, 100, &effects, &[]).unwrap());
    assert_eq!(db.money(1).unwrap(), 100500);
    let journal = db.quest_journal(1).unwrap();
    assert!(journal[0].completed);
    assert_eq!((journal[1].id, journal[1].step), (101, 1));
    assert_eq!(db.quest_completion_times(1).unwrap().len(), 1);
}

#[test]
fn terminal_delivery_requires_every_item_and_the_current_step() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    assert!(
        db.create(
            "first",
            &C_CREATE_USER {
                Name: "Alice".into(),
                ..Default::default()
            }
        )
        .unwrap()
    );
    assert!(db.accept_quest(1, start(100, 6, 3)).unwrap());
    assert!(db.exchange(1, &[(10, 2)], 0).unwrap().is_some());
    let effects = QuestEffects {
        items: vec![item(10, -2), item(20, -1), item(30, 1)],
        ..Default::default()
    };
    assert!(!db.complete_quest_at_step(1, 100, 6, &effects, &[]).unwrap());
    assert_eq!(db.quest_journal(1).unwrap()[0].step, 6);
    let items = db.items(1, crate::Container::Inventory).unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| (item.template, item.amount))
            .collect::<Vec<_>>(),
        [(10, 2)]
    );
    assert!(db.exchange(1, &[(20, 1)], 0).unwrap().is_some());
    assert!(!db.complete_quest_at_step(1, 100, 5, &effects, &[]).unwrap());
    assert!(db.complete_quest_at_step(1, 100, 6, &effects, &[]).unwrap());
    assert!(!db.complete_quest_at_step(1, 100, 6, &effects, &[]).unwrap());
    let items = db.items(1, crate::Container::Inventory).unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| (item.template, item.amount))
            .collect::<Vec<_>>(),
        [(30, 1)]
    );
    assert!(db.quest_journal(1).unwrap()[0].completed);
    assert_eq!(db.quest_completion_times(1).unwrap().len(), 1);
}

#[test]
fn completion_cleanup_discards_only_what_the_bag_still_holds() {
    let mut db = Store::open(Path::new(":memory:")).unwrap();
    db.create(
        "first",
        &C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        },
    )
    .unwrap();
    db.accept_quest(1, start(100, 3, 1)).unwrap();
    db.exchange(1, &[(40, 1)], 0).unwrap().unwrap();
    let discard = |item, amount| QuestItemChange {
        item,
        amount,
        mode: QuestItemMode::DiscardOwned,
    };
    // The letter (item 50) is already gone and item 40 holds one copy of the two listed: the
    // visit still advances, removing what is there (#46).
    let transition = QuestTransition {
        next_step: 4,
        next_target_count: 1,
        complete: false,
        effects: QuestEffects {
            items: vec![discard(50, -1), discard(40, -2)],
            ..Default::default()
        },
    };
    db.advance_quest(1, 100, 3, &transition).unwrap().unwrap();
    assert_eq!(db.quest_journal(1).unwrap()[0].step, 4);
    assert!(db.items(1, Container::Inventory).unwrap().is_empty());
}
