// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::Container;
use tera_protocol::packets::C_CREATE_USER;

const RULES: CoinRules = CoinRules {
    most: 1_400,
    growth: 3,
    every_s: 180,
};
const TERMS: RunTerms = RunTerms {
    continent: 9087,
    copy: 0,
    day: 10,
    daily_limit: 0,
    coins: 40,
    on_entry: false,
    keep_s: 300,
    most_s: 10_800,
};
/// What a request asks for, and what clears the dungeon.
const ASKED: RunKill = RunKill {
    hunting_zone: 487,
    template: 101,
    most: 1,
};
const LAST: RunKill = RunKill {
    template: 3006,
    ..ASKED
};

fn store() -> Store {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    store.grow_coins(|_| RULES).unwrap();
    for name in ["Alice", "Boris"] {
        let character = C_CREATE_USER {
            Name: name.into(),
            ..Default::default()
        };
        assert!(store.create("account", &character).unwrap());
    }
    store
}

fn purse_of(amount: i32, since: i64, now: i64) -> Purse {
    Purse {
        amount,
        since,
        rules: RULES,
        now,
    }
}

/// `(amount, seconds until more grow)` at `now`.
fn after(amount: i32, since: i64, now: i64) -> (i32, Option<i64>) {
    let coins = purse_of(amount, since, now).grown().coins();
    (coins.amount, coins.grows_in)
}

#[test]
fn three_coins_grow_in_three_minutes_up_to_the_maximum() {
    assert_eq!(after(0, 1_000, 1_179), (0, Some(1)));
    assert_eq!(after(0, 1_000, 1_180), (3, Some(180)));
    // What is left of an interval counts for the next.
    assert_eq!(after(0, 1_000, 1_000 + 2 * 180 + 100), (6, Some(80)));
    // An empty purse is full after 467 intervals, a little less than a day.
    assert_eq!(after(0, 0, 466 * 180), (1_398, Some(180)));
    assert_eq!(after(0, 0, 467 * 180), (1_400, None));
    assert_eq!(after(1_399, 0, i64::MAX / 4), (1_400, None));
    // A gift above the maximum stays and does not grow.
    assert_eq!(after(1_900, 0, 1_000_000), (1_900, None));
    // A clock that is behind takes nothing away.
    assert_eq!(after(500, 1_000, 900), (500, Some(180)));
}

#[test]
fn the_wait_for_more_begins_when_a_full_purse_is_touched() {
    let full = purse_of(1_400, 0, 100_000).grown();
    let spent = full.with(-40);
    assert_eq!((spent.amount, spent.coins().grows_in), (1_360, Some(180)));
    assert_eq!(purse_of(10, 5, 5).with(-100).amount, 0);
}

const DAY: i64 = 86_400;
const SEEN: i64 = 1_800_000_000;

/// A server that begins at [`SEEN`] with Alice's purse empty.
fn begun() -> Store {
    let mut store = store();
    let sql = "UPDATE characters SET last_logout_time=?1";
    store.connection.execute(sql, [SEEN]).unwrap();
    store.start_clock_at(SEEN).unwrap();
    store.add_coins(1, -MOST).unwrap();
    store
}

const MOST: i32 = RULES.most;

fn held(store: &Store) -> i32 {
    store.coins(1).unwrap().amount
}

#[test]
fn coins_grow_through_a_night_without_the_server() {
    let store = begun();
    store.start_clock_at(SEEN + 8 * 3_600).unwrap();
    // 160 times three.
    assert_eq!(held(&store), 480);
    store.start_clock_at(SEEN + DAY).unwrap();
    assert_eq!(held(&store), MOST);
}

#[test]
fn a_week_without_the_server_counts_once_it_is_confirmed() {
    let store = begun();
    store.start_clock_at(SEEN + 7 * DAY).unwrap();
    assert_eq!(held(&store), 0, "the clock may be wrong");
    // Too soon to prove anything.
    store.start_clock_at(SEEN + 7 * DAY + 3_600).unwrap();
    assert_eq!(held(&store), 0);
    store.start_clock_at(SEEN + 8 * DAY).unwrap();
    assert_eq!(held(&store), MOST);
}

#[test]
fn a_clock_that_ran_ahead_and_is_corrected_neither_takes_nor_stops_anything() {
    let mut store = begun();
    // Wrong by a year for a whole day, so it is believed. A purse holds no more than it holds.
    for computer in [SEEN + 365 * DAY, SEEN + 366 * DAY] {
        store.start_clock_at(computer).unwrap();
    }
    assert_eq!(held(&store), MOST);
    store.add_coins(1, -1_000).unwrap();
    let today = |time: i64| time.div_euclid(DAY);
    let terms = |time| RunTerms {
        day: today(time),
        daily_limit: 1,
        on_entry: true,
        coins: 0,
        ..TERMS
    };
    let entry = terms(SEEN + 366 * DAY);
    assert!(enters(&mut store, 1, &entry, None).unwrap().paid());
    store.record_dungeon_clear(1, TERMS.continent, 0).unwrap();
    store.leave_run(1).unwrap();

    let right = SEEN + 2 * DAY;
    store.trust_clock_at(right).unwrap();
    assert_eq!(held(&store), 400);
    assert_eq!(store.coins(1).unwrap().grows_in, Some(180));
    // The entry of the day is not given back, and the next day is like any other.
    let refused = store.enter_run(1, &terms(right), None).unwrap();
    assert_eq!(refused, Err(RunBar::NoEntries));
    store.start_clock_at(right + 3_600).unwrap();
    assert_eq!(held(&store), 460);
    store.start_clock_at(right + DAY).unwrap();
    assert!(
        store
            .enter_run(1, &terms(right + DAY), None)
            .unwrap()
            .is_ok()
    );
    assert_eq!(held(&store), MOST);
}

#[test]
fn a_clock_behind_the_last_run_changes_nothing() {
    let mut store = begun();
    store.add_coins(1, 400).unwrap();
    for computer in [SEEN - 300 * DAY, 0] {
        store.start_clock_at(computer).unwrap();
        assert_eq!(held(&store), 400);
    }
    store.start_clock_at(SEEN + 3_600).unwrap();
    assert_eq!(held(&store), 460);
}

#[test]
fn a_new_level_fills_the_purse_and_takes_no_gift() {
    let mut store = store();
    assert_eq!(store.coins(1).unwrap().amount, 1_400, "a new character");
    let level_up = |store: &mut Store| {
        let mut progression = store.progression(1).unwrap().unwrap();
        progression.level += 1;
        assert!(store.save_progression(1, progression).unwrap());
    };
    store.add_coins(1, -1_000).unwrap();
    // Experience alone fills nothing.
    let progression = store.progression(1).unwrap().unwrap();
    assert!(store.save_progression(1, progression).unwrap());
    assert_eq!(store.coins(1).unwrap().amount, 400);
    level_up(&mut store);
    assert_eq!(store.coins(1).unwrap().amount, 1_400);
    store.add_coins(1, 500).unwrap();
    level_up(&mut store);
    assert_eq!(store.coins(1).unwrap().amount, 1_900);
    assert_eq!(store.coins(2).unwrap().amount, 1_400, "each has its own");
}

#[test]
fn an_item_is_used_up_only_when_its_coins_have_a_place() {
    let mut store = store();
    let items = |store: &Store| {
        let bag = store.items(1, Container::Inventory).unwrap();
        bag.iter().map(|item| item.amount).sum::<u32>()
    };
    store.grant_loot(1, 160_867, 2, 0).unwrap().unwrap();
    let used = store.use_coin_item(1, 160_867, None, 400).unwrap();
    assert_eq!((used, items(&store)), (CoinItem::Full, 2));
    store.add_coins(1, -10).unwrap();
    let CoinItem::Used(coins) = store.use_coin_item(1, 160_867, None, 400).unwrap() else {
        panic!();
    };
    // Above the maximum with one item, but not with a second.
    assert_eq!(
        (coins.amount, coins.grows_in, items(&store)),
        (1_790, None, 1)
    );
    let used = store.use_coin_item(1, 160_867, None, 400).unwrap();
    assert_eq!((used, items(&store)), (CoinItem::Full, 1));
    let none = store.use_coin_item(2, 160_867, None, 400).unwrap();
    assert_eq!(none, CoinItem::Full);
    store.add_coins(2, -1_400).unwrap();
    let none = store.use_coin_item(2, 160_867, None, 400).unwrap();
    assert_eq!(
        (none, store.coins(2).unwrap().amount),
        (CoinItem::NotHeld, 0)
    );
}

/// The run `owner` is on after entering.
fn enters(
    store: &mut Store,
    owner: i32,
    terms: &RunTerms,
    again: Option<bool>,
) -> std::result::Result<Run, RunBar> {
    let entered = store.enter_run(owner, terms, again).unwrap();
    entered.map(|step| step.run)
}

/// The coins it takes to go on: `None` when nothing is due.
fn pays(store: &mut Store, terms: &RunTerms, kill: Option<RunKill>) -> Option<i32> {
    let before = store.coins(1).unwrap().amount;
    let step = store.pay_run(1, terms, kill).unwrap().unwrap();
    assert!(step.run.paid());
    step.paid.map(|coins| before - coins.amount)
}

/// Lets `seconds` of the server's time pass for every run.
fn later(store: &Store, seconds: i64) {
    let sql = "UPDATE character_dungeon_runs SET left_at=left_at-?1,paid_at=paid_at-?1";
    store.connection.execute(sql, [seconds]).unwrap();
}

#[test]
fn a_run_is_paid_once_when_it_begins_to_fight() {
    let mut store = store();
    let entered = enters(&mut store, 1, &TERMS, None).unwrap();
    assert_eq!(entered, Run::default());
    assert!(store.dungeon_entries(1, 10).unwrap().is_empty());
    // Two fights at once.
    assert_eq!(pays(&mut store, &TERMS, None), Some(40));
    assert_eq!(pays(&mut store, &TERMS, None), None);
    assert_eq!(store.dungeon_entries(1, 10).unwrap(), [(9087, 1)]);
    // Back after a relog, and after a way outside.
    assert!(enters(&mut store, 1, &TERMS, None).unwrap().paid());
    store.leave_run(1).unwrap();
    assert!(enters(&mut store, 1, &TERMS, None).unwrap().paid());
    assert_eq!(pays(&mut store, &TERMS, None), None);
    assert_eq!(store.coins(1).unwrap().amount, 1_360);
    // Another character pays for itself.
    assert!(!enters(&mut store, 2, &TERMS, None).unwrap().paid());
    assert_eq!(store.coins(2).unwrap().amount, 1_400);
}

#[test]
fn what_a_request_asks_for_counts_once_in_a_run_though_it_clears_nothing() {
    let mut store = store();
    enters(&mut store, 1, &TERMS, None).unwrap();
    assert_eq!(pays(&mut store, &TERMS, Some(ASKED)), Some(40));
    // Its neighbour belongs to the same run.
    assert_eq!(pays(&mut store, &TERMS, Some(LAST)), None);
    assert_eq!(pays(&mut store, &TERMS, Some(ASKED)), Some(40));
    // Neither a relog nor a way outside forgets it.
    enters(&mut store, 1, &TERMS, None).unwrap();
    store.leave_run(1).unwrap();
    assert!(enters(&mut store, 1, &TERMS, None).unwrap().paid());
    assert_eq!(pays(&mut store, &TERMS, Some(ASKED)), Some(40));
    assert_eq!(pays(&mut store, &TERMS, Some(LAST)), None);
    let twice = RunKill {
        template: 5,
        most: 2,
        ..ASKED
    };
    let paid = [(); 3].map(|()| pays(&mut store, &TERMS, Some(twice)));
    assert_eq!(paid, [None, None, Some(40)]);
    // Without coins it does not count, and changes nothing.
    store.add_coins(1, -1_400).unwrap();
    let kill = store.pay_run(1, &TERMS, Some(twice)).unwrap();
    assert!(kill.is_ok(), "the second of this run");
    for _ in 0..2 {
        let refused = store.pay_run(1, &TERMS, Some(twice)).unwrap();
        assert_eq!(refused, Err(RunBar::LacksCoins));
    }
}

#[test]
fn a_run_ends_outside_and_after_three_hours_in_any_case() {
    let mut store = store();
    enters(&mut store, 1, &TERMS, None).unwrap();
    pays(&mut store, &TERMS, None);
    store.leave_run(1).unwrap();
    later(&store, 299);
    assert!(enters(&mut store, 1, &TERMS, None).unwrap().paid());
    store.leave_run(1).unwrap();
    later(&store, 302);
    assert!(!enters(&mut store, 1, &TERMS, None).unwrap().paid());

    // Whoever comes back every few minutes, or logs out inside for days, pays again as well.
    pays(&mut store, &TERMS, Some(ASKED));
    for _ in 0..35 {
        store.leave_run(1).unwrap();
        later(&store, 299);
        assert!(enters(&mut store, 1, &TERMS, None).unwrap().paid());
    }
    assert_eq!(pays(&mut store, &TERMS, None), None);
    later(&store, 400);
    assert_eq!(pays(&mut store, &TERMS, None), Some(40));
    later(&store, 9 * DAY);
    assert_eq!(enters(&mut store, 1, &TERMS, None), Ok(Run::default()));
    // The kills of the old run are gone with it.
    assert_eq!(pays(&mut store, &TERMS, Some(ASKED)), Some(40));

    // So one entry a day is one a day.
    let once = RunTerms {
        continent: 9017,
        daily_limit: 1,
        coins: 0,
        ..TERMS
    };
    enters(&mut store, 1, &once, None).unwrap();
    pays(&mut store, &once, None);
    later(&store, 10_800);
    assert_eq!(enters(&mut store, 1, &once, None), Err(RunBar::NoEntries));
}

#[test]
fn a_look_into_another_dungeon_ends_no_run() {
    let mut store = store();
    let other = RunTerms {
        continent: 9088,
        ..TERMS
    };
    enters(&mut store, 1, &TERMS, None).unwrap();
    pays(&mut store, &TERMS, None);
    for _ in 0..3 {
        store.leave_run(1).unwrap();
        assert!(!enters(&mut store, 1, &other, None).unwrap().paid());
        store.leave_run(1).unwrap();
        assert!(enters(&mut store, 1, &TERMS, None).unwrap().paid());
    }
    assert_eq!(store.coins(1).unwrap().amount, 1_360);
    // Each has its own payment.
    store.leave_run(1).unwrap();
    enters(&mut store, 1, &other, None).unwrap();
    assert_eq!(pays(&mut store, &other, None), Some(40));
}

#[test]
fn a_cleared_run_goes_on_inside_and_costs_with_the_next_kill() {
    let mut store = store();
    let arena = RunTerms {
        continent: 9830,
        daily_limit: 1,
        on_entry: true,
        ..TERMS
    };
    let entered = store.enter_run(1, &arena, None).unwrap().unwrap();
    assert_eq!(entered.paid.unwrap().amount, 1_360);
    assert_eq!(pays(&mut store, &arena, Some(LAST)), None);
    store.record_dungeon_clear(1, 9830, 0).unwrap();
    // A relog and a move within the dungeon take nothing and throw nobody out, though there is
    // no entry left.
    for _ in 0..2 {
        let run = enters(&mut store, 1, &arena, None).unwrap();
        assert!(run.paid() && run.cleared);
    }
    assert_eq!(pays(&mut store, &arena, None), None);
    let next = store.pay_run(1, &arena, Some(LAST)).unwrap();
    assert_eq!(next, Err(RunBar::NoEntries));
    // Outside it is over.
    store.leave_run(1).unwrap();
    assert_eq!(enters(&mut store, 1, &arena, None), Err(RunBar::NoEntries));
    assert_eq!(store.coins(1).unwrap().amount, 1_360);
    let tomorrow = RunTerms { day: 11, ..arena };
    assert!(enters(&mut store, 1, &tomorrow, None).unwrap().paid());
}

#[test]
fn each_copy_of_a_dungeon_has_runs_of_its_own() {
    let mut store = store();
    let copy = |copy| RunTerms { copy, ..TERMS };
    enters(&mut store, 1, &TERMS, None).unwrap();
    pays(&mut store, &TERMS, None);
    store.leave_run(1).unwrap();
    // The number may be that of an old copy: the party says that it is new.
    for _ in 0..2 {
        assert!(!enters(&mut store, 1, &copy(7), Some(false)).unwrap().paid());
        assert_eq!(pays(&mut store, &copy(7), Some(LAST)), Some(40));
        store.leave_run(1).unwrap();
    }
    later(&store, 1_000);
    // Back in it after a long time, because others have kept it, and after its clear.
    store.record_dungeon_clear(1, 9087, 7).unwrap();
    assert_eq!(store.run_bar(1, &copy(7), Some(true)).unwrap(), None);
    let run = enters(&mut store, 1, &copy(7), Some(true)).unwrap();
    assert!(run.paid() && run.cleared);
    assert_eq!(pays(&mut store, &copy(7), Some(LAST)), Some(40));
    // Who has never been in a cleared copy pays there before anything counts.
    assert_eq!(
        enters(&mut store, 1, &copy(8), Some(true)),
        Ok(Run::default())
    );
    assert_eq!(pays(&mut store, &copy(8), Some(LAST)), Some(40));
    // The shared dungeon keeps its own row, and its clear is not that of a copy.
    store
        .connection
        .execute("UPDATE character_dungeon_runs SET left_at=server_ran()", [])
        .unwrap();
    let shared = enters(&mut store, 1, &TERMS, None).unwrap();
    assert!(shared.paid() && !shared.cleared);
}

#[test]
fn too_few_coins_or_entries_change_nothing() {
    let mut store = store();
    store.add_coins(1, -1_361).unwrap();
    let lacks = RunBar::LacksCoins;
    assert_eq!(enters(&mut store, 1, &TERMS, None), Err(lacks));
    assert_eq!(store.run_bar(1, &TERMS, None).unwrap(), Some(lacks));
    assert_eq!(store.coins(1).unwrap().amount, 39);
    store.add_coins(1, 1).unwrap();
    enters(&mut store, 1, &TERMS, None).unwrap();
    // Spent before the fight: neither the coins nor the entry.
    store.add_coins(1, -1).unwrap();
    assert_eq!(store.pay_run(1, &TERMS, None).unwrap(), Err(lacks));
    assert!(store.dungeon_entries(1, 10).unwrap().is_empty());
}

#[test]
fn a_level_with_a_higher_maximum_fills_every_purse() {
    let mut store = store();
    let rules = |level| CoinRules {
        most: if level < 2 { 1_400 } else { 2_000 },
        ..RULES
    };
    store.grow_coins(rules).unwrap();
    let held = |store: &mut Store, before: i32| {
        store
            .connection
            .execute("UPDATE characters SET level=1", [])
            .unwrap();
        let now = store.coins(1).unwrap().amount;
        store.add_coins(1, before - now).unwrap();
        store
            .connection
            .execute("UPDATE characters SET level=2", [])
            .unwrap();
        store.coins(1).unwrap().amount
    };
    // Some spent, full, and a gift below and above the new maximum.
    let after = [300, 1_400, 1_500, 2_500].map(|before| held(&mut store, before));
    assert_eq!(after, [2_000, 2_000, 2_000, 2_500]);
}
