// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::{CharacterProgression, Container};
use tera_protocol::packets::C_CREATE_USER;

const TODAY: RequestPeriod = RequestPeriod { day: 10, week: 2 };
const HUNT: i32 = 800030;
const LETTER: NewParcel<'_> = NewParcel {
    sender: "Vanguard",
    title: "Pay",
    body: "No room",
    money: 0,
    item_id: 0,
    item_amount: 0,
};

fn store() -> Store {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    for name in ["Alice", "Bob"] {
        let character = C_CREATE_USER {
            Name: name.into(),
            ..Default::default()
        };
        assert!(store.create(name, &character).unwrap());
    }
    store
}

fn hold(store: &mut Store, owner: i32, period: RequestPeriod, step: i32) {
    let start = QuestStart {
        id: HUNT,
        step,
        target_count: 1,
    };
    assert!(store.assign_requests(owner, period, &[], &[start]).unwrap());
}

fn report(items: &[(u32, u32)]) -> RequestReport<'_> {
    RequestReport {
        quest: HUNT,
        step: 2,
        count: Some(RequestCount::Field),
        effects: QuestEffects {
            progression: Some(CharacterProgression {
                level: 20,
                exp: 5,
                hp: 100,
                mp: 100,
                money: 60_000,
            }),
            ..Default::default()
        },
        items,
        reputation: &[ReputationPay {
            reputation: 609,
            points: 40,
            most: 100,
        }],
        letter: LETTER,
    }
}

fn copies(store: &Store, owner: i32, item: u32) -> u32 {
    let items = store.items(owner, Container::Inventory).unwrap();
    let copies = items.iter().filter(|held| held.template == item);
    copies.map(|held| held.amount).sum()
}

#[test]
fn a_ready_request_pays_and_counts_once() {
    let mut store = store();
    hold(&mut store, 1, TODAY, 1);
    let pay = [(98309, 1)];
    let mut early = || store.report_request(1, TODAY, &report(&pay)).unwrap();
    assert_eq!(early(), None, "the hunt is not done");
    let finished = crate::QuestTransition {
        next_step: 2,
        next_target_count: 1,
        ..Default::default()
    };
    store.advance_quest(1, HUNT, 1, &finished).unwrap().unwrap();
    assert_eq!(store.report_request(2, TODAY, &report(&pay)).unwrap(), None);

    let paid = store.report_request(1, TODAY, &report(&pay)).unwrap();
    let paid = paid.unwrap();
    assert_eq!(paid.items.bag, pay);
    assert_eq!(
        (paid.reputation[0].gained, paid.reputation[0].points),
        (40, 40)
    );
    assert_eq!(store.report_request(1, TODAY, &report(&pay)).unwrap(), None);
    assert_eq!(copies(&store, 1, 98309), 1);
    assert_eq!(store.money(1).unwrap(), 60_000);
    assert_eq!(store.reputations(1).unwrap(), [(609, 40)]);
    assert!(store.quest_journal(1).unwrap().is_empty());
    let state = store.request_state(1, TODAY).unwrap();
    assert_eq!((state.today(), state.fields, state.week), (1, 1, 1));
    assert!(state.reported.contains(&HUNT) && !state.new_day);
    let other = store.request_state(2, TODAY).unwrap();
    assert_eq!((other.today(), other.reported.len()), (0, 0));
}

/// The report takes ten shells, over several stacks, and what is left of them when some are gone.
/// More than it asks for stay.
#[test]
fn a_report_takes_what_is_left_of_the_gathered_items() {
    const SHELL: u32 = 46_734;
    for (stacks, left) in [
        (&[10][..], 0),
        (&[4, 6], 0),
        (&[3], 0),
        (&[], 0),
        (&[8, 7], 5),
    ] {
        let mut store = store();
        store.limit_stacks(|_| 10).unwrap();
        hold(&mut store, 1, TODAY, 2);
        for (slot, amount) in (1..).zip(stacks) {
            store
                .connection
                .execute(
                    "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                     VALUES (1,?1,0,?2,?3)",
                    (SHELL, slot, amount),
                )
                .unwrap();
        }
        let mut asked = report(&[]);
        asked.effects.items = vec![crate::QuestItemChange {
            item: SHELL,
            amount: -10,
            mode: crate::QuestItemMode::DiscardOwned,
        }];
        let paid = store.report_request(1, TODAY, &asked).unwrap();
        assert!(paid.is_some(), "{stacks:?}");
        assert_eq!(copies(&store, 1, SHELL), left, "{stacks:?}");
        // The second of two reports takes and pays nothing.
        store.set_reputation(1, 609, 0).unwrap();
        assert_eq!(store.report_request(1, TODAY, &asked).unwrap(), None);
        assert_eq!(copies(&store, 1, SHELL), left, "{stacks:?}");
        assert_eq!(store.reputations(1).unwrap(), [(609, 0)]);
    }
}

#[test]
fn a_refused_reward_leaves_the_request() {
    let mut store = store();
    hold(&mut store, 1, TODAY, 2);
    // No item 0 exists, so neither the bag nor a mail takes it.
    assert_eq!(
        store.report_request(1, TODAY, &report(&[(0, 1)])).unwrap(),
        None
    );
    assert_eq!(store.quest_journal(1).unwrap().len(), 1);
    assert_eq!(store.request_state(1, TODAY).unwrap().today(), 0);
    assert_ne!(store.money(1).unwrap(), 60_000);
    assert!(store.reputations(1).unwrap().is_empty());
}

#[test]
fn items_without_room_come_by_mail_and_points_stop_at_the_cap() {
    let mut store = store();
    store.limit_stacks(|_| 10).unwrap();
    // Every free slot of the bag gets a full stack.
    let mut filler = 500;
    while store.grant_loot(1, filler, 10, 0).unwrap().is_some() {
        filler += 1;
    }
    hold(&mut store, 1, TODAY, 2);
    store.set_reputation(1, 609, 90).unwrap();
    let pay = [(98309, 55), (98310, 1)];
    let paid = store.report_request(1, TODAY, &report(&pay)).unwrap();
    let paid = paid.unwrap();
    assert_eq!((paid.items.bag.len(), paid.items.mailed.len()), (0, 2));
    let points = paid.reputation[0];
    assert_eq!((points.gained, points.lost, points.points), (10, 30, 100));
    // 55 copies are six stacks and the seventh item starts in the second mail too.
    let mails = store.list_parcels(1).unwrap();
    assert_eq!(mails.len(), 2);
    let mailed: u32 = mails
        .iter()
        .flat_map(|mail| &mail.items)
        .map(|item| item.amount)
        .sum();
    assert_eq!(mailed, 56);
    assert!(mails.iter().all(|mail| mail.title == "Pay"));
}

#[test]
fn a_new_day_and_a_new_week_start_over_and_a_clock_that_goes_back_pays_nothing_again() {
    let mut store = store();
    hold(&mut store, 1, TODAY, 2);
    store
        .report_request(1, TODAY, &report(&[]))
        .unwrap()
        .unwrap();
    let bonus = |store: &mut Store, period| {
        store
            .pay_weekly_bonus(1, period, 1, &[(366, 1)], &LETTER)
            .unwrap()
    };
    let other = RequestPeriod { day: 9, week: 1 };
    let state = store.request_state(1, other).unwrap();
    assert_eq!((state.today(), state.week, state.new_day), (1, 1, false));

    let tomorrow = RequestPeriod { day: 11, week: 2 };
    let state = store.request_state(1, tomorrow).unwrap();
    assert_eq!((state.today(), state.week, state.new_day), (0, 1, true));
    assert!(state.reported.is_empty());
    assert!(bonus(&mut store, tomorrow).is_some());
    assert!(bonus(&mut store, tomorrow).is_none(), "once a week");
    let earlier = RequestPeriod { day: 10, week: 2 };
    assert!(bonus(&mut store, earlier).is_none());
    assert_eq!(copies(&store, 1, 366), 1);

    let next_week = RequestPeriod { day: 17, week: 3 };
    let state = store.request_state(1, next_week).unwrap();
    assert_eq!((state.week, state.bonus_paid), (0, false));
    assert!(bonus(&mut store, next_week).is_none(), "nothing reported");
}

#[test]
fn a_clock_that_had_run_ahead_leaves_no_day_or_week_that_never_ends() {
    let mut store = store();
    let far = RequestPeriod { day: 400, week: 57 };
    hold(&mut store, 1, far, 2);
    store.report_request(1, far, &report(&[])).unwrap().unwrap();
    let state = store.request_state(1, TODAY).unwrap();
    assert!(state.ahead && !state.new_day);
    // The clock is right again: the counts stay, the day and the week are those of today.
    assert!(store.assign_requests(1, TODAY, &[], &[]).unwrap());
    let state = store.request_state(1, TODAY).unwrap();
    assert!(!state.ahead && !state.new_day);
    assert_eq!((state.today(), state.week), (1, 1));
    assert!(state.reported.contains(&HUNT));
    // So the next ones begin like any others.
    let tomorrow = RequestPeriod { day: 11, week: 3 };
    let state = store.request_state(1, tomorrow).unwrap();
    assert_eq!((state.today(), state.week, state.new_day), (0, 0, true));
    assert!(state.reported.is_empty());
}

#[test]
fn reports_beyond_the_limit_do_not_count() {
    let mut store = store();
    hold(&mut store, 1, TODAY, 2);
    let uncounted = RequestReport {
        count: None,
        ..report(&[])
    };
    store.report_request(1, TODAY, &uncounted).unwrap().unwrap();
    let state = store.request_state(1, TODAY).unwrap();
    assert_eq!((state.today(), state.week), (0, 0));
    assert!(state.reported.contains(&HUNT));
}

#[test]
fn the_tracker_shows_only_held_requests() {
    let mut store = store();
    store.track_request(1, HUNT, true).unwrap();
    assert!(store.request_state(1, TODAY).unwrap().tracked.is_empty());
    hold(&mut store, 1, TODAY, 1);
    store.track_request(1, HUNT, true).unwrap();
    assert!(
        store
            .request_state(1, TODAY)
            .unwrap()
            .tracked
            .contains(&HUNT)
    );
    assert!(store.assign_requests(1, TODAY, &[HUNT], &[]).unwrap());
    assert!(store.request_state(1, TODAY).unwrap().tracked.is_empty());
    assert!(store.quest_journal(1).unwrap().is_empty());
}

#[test]
fn points_and_goods_change_hands_together_or_not_at_all() {
    let mut store = store();
    store.limit_stacks(|_| 10).unwrap();
    store.set_reputation(1, 609, 1_000).unwrap();
    store.set_reputation(1, 616, 5_000).unwrap();
    store.set_reputation(2, 609, 5_000).unwrap();
    let held = |store: &Store| -> u32 {
        let items = store.items(1, crate::Container::Inventory).unwrap();
        let bought = items.iter().filter(|item| item.template == 50);
        bought.map(|item| item.amount).sum()
    };
    // Too few, although another reputation and another character have the rest. A free purchase
    // does not exist, and neither does one with a reputation nobody has.
    for (reputation, cost) in [(609, 1_001), (609, u32::MAX), (609, 0), (617, 1)] {
        let outcome = store.buy_with_points(1, reputation, cost, &[(50, 1)]);
        assert_eq!(outcome.unwrap(), crate::ShopPurchase::TooLittle);
    }
    // The first item would fit, all of them do not.
    let slots = store
        .container_slots(1, crate::Container::Inventory)
        .unwrap();
    let goods = [(50, 1), (51, slots * 10)];
    let outcome = store.buy_with_points(1, 609, 400, &goods).unwrap();
    assert_eq!(outcome, crate::ShopPurchase::BagFull);
    assert_eq!(held(&store), 0);
    assert_eq!(store.reputations(1).unwrap(), [(609, 1_000), (616, 5_000)]);
    // Two purchases that each could pay alone: the second finds too few.
    let outcomes = [(); 2].map(|()| store.buy_with_points(1, 609, 600, &[(50, 3)]).unwrap());
    assert_eq!(
        outcomes,
        [crate::ShopPurchase::Bought, crate::ShopPurchase::TooLittle]
    );
    assert_eq!(held(&store), 3);
    assert_eq!(store.reputations(1).unwrap(), [(609, 400), (616, 5_000)]);
    assert_eq!(store.reputations(2).unwrap(), [(609, 5_000)]);
}
