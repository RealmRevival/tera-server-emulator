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
    copy: 7,
    day: 10,
    daily_limit: 0,
    coins: 40,
    on_entry: false,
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
        copy: time as u64,
        ..TERMS
    };
    let entry = RunTerms {
        copy: TERMS.copy,
        ..terms(SEEN + 366 * DAY)
    };
    assert!(enters(&mut store, 1, &entry).unwrap().paid);
    store
        .record_dungeon_clear(1, TERMS.continent, TERMS.copy)
        .unwrap();

    let right = SEEN + 2 * DAY;
    store.trust_clock_at(right).unwrap();
    assert_eq!(held(&store), 400);
    assert_eq!(store.coins(1).unwrap().grows_in, Some(180));
    // The entry of the day is not given back, and the next day is like any other.
    let refused = store.enter_run(1, &terms(right)).unwrap();
    assert_eq!(refused, Err(RunBar::NoEntries));
    store.start_clock_at(right + 3_600).unwrap();
    assert_eq!(held(&store), 460);
    store.start_clock_at(right + DAY).unwrap();
    assert!(store.enter_run(1, &terms(right + DAY)).unwrap().is_ok());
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
fn enters(store: &mut Store, owner: i32, terms: &RunTerms) -> std::result::Result<Run, RunBar> {
    let entered = store.enter_run(owner, terms).unwrap();
    entered.map(|step| step.run)
}

/// The coins it takes to go on: `None` when nothing is due.
fn pays(store: &mut Store, terms: &RunTerms) -> Option<i32> {
    let before = store.coins(1).unwrap().amount;
    let step = store.pay_run(1, terms).unwrap().unwrap();
    assert!(step.run.paid);
    step.paid.map(|coins| before - coins.amount)
}

#[test]
fn a_run_is_paid_once_when_it_begins_to_fight() {
    let mut store = store();
    assert_eq!(enters(&mut store, 1, &TERMS), Ok(Run::default()));
    assert!(store.dungeon_entries(1, 10).unwrap().is_empty());
    // Two fights at once.
    assert_eq!(pays(&mut store, &TERMS), Some(40));
    assert_eq!(pays(&mut store, &TERMS), None);
    assert_eq!(store.dungeon_entries(1, 10).unwrap(), [(9087, 1)]);
    // Back after a relog or a way outside, though the entry would be of another day by now.
    let later = RunTerms { day: 12, ..TERMS };
    assert_eq!(store.run_bar(1, &later).unwrap(), None);
    assert!(enters(&mut store, 1, &later).unwrap().paid);
    assert_eq!(pays(&mut store, &later), None);
    assert_eq!(store.coins(1).unwrap().amount, 1_360);
    // Another character pays for itself.
    assert!(!enters(&mut store, 2, &TERMS).unwrap().paid);
    assert_eq!(store.coins(2).unwrap().amount, 1_400);
}

#[test]
fn every_copy_of_a_dungeon_is_a_run_of_its_own() {
    let mut store = store();
    let arena = |copy| RunTerms {
        continent: 9830,
        copy,
        daily_limit: 2,
        on_entry: true,
        ..TERMS
    };
    let entered = store.enter_run(1, &arena(1)).unwrap().unwrap();
    assert_eq!(entered.paid.unwrap().amount, 1_360);
    assert_eq!(pays(&mut store, &arena(1)), None);
    store.record_dungeon_clear(1, 9830, 1).unwrap();
    let second = store.enter_run(1, &arena(2)).unwrap().unwrap();
    assert_eq!(second.paid.unwrap().amount, 1_320);
    assert!(!second.run.cleared);
    // Both go on for nothing, and there is no entry left for a third.
    for (copy, cleared) in [(1, true), (2, false), (1, true)] {
        let run = Run {
            paid: true,
            cleared,
        };
        assert_eq!(enters(&mut store, 1, &arena(copy)), Ok(run));
        assert_eq!(pays(&mut store, &arena(copy)), None);
    }
    for copy in [0, 3] {
        let bar = store.run_bar(1, &arena(copy)).unwrap();
        assert_eq!(bar, Some(RunBar::NoEntries));
    }
    assert_eq!(enters(&mut store, 1, &arena(3)), Err(RunBar::NoEntries));
    assert_eq!(store.coins(1).unwrap().amount, 1_320);
    let tomorrow = RunTerms {
        day: 11,
        ..arena(3)
    };
    assert!(enters(&mut store, 1, &tomorrow).unwrap().paid);
}

/// What is left of the runs of character 1 after a restart: whether each of these dungeons lets
/// it into a new copy for nothing.
fn free_after_a_restart(store: &mut Store, dungeons: [i32; 5], day: i64) -> [bool; 5] {
    store.carry_runs_over().unwrap();
    dungeons.map(|continent| {
        let terms = RunTerms {
            continent,
            copy: 1,
            day,
            ..TERMS
        };
        enters(store, 1, &terms).unwrap().paid
    })
}

#[test]
fn who_had_paid_and_not_cleared_before_a_restart_enters_once_for_nothing() {
    let mut store = begun();
    store.add_coins(1, 1_000).unwrap();
    let day = SEEN.div_euclid(DAY);
    let run = |continent, copy, day| RunTerms {
        continent,
        copy,
        day,
        ..TERMS
    };
    let [paid, cleared, unpaid, old, replaced] = [9087, 9088, 9089, 9090, 9091];
    for terms in [
        run(paid, 1, day),
        run(cleared, 2, day),
        run(old, 4, day - 1),
        run(replaced, 5, day),
        run(replaced, 6, day),
    ] {
        enters(&mut store, 1, &terms).unwrap();
        pays(&mut store, &terms);
    }
    enters(&mut store, 1, &run(unpaid, 3, day)).unwrap();
    store.record_dungeon_clear(1, cleared, 2).unwrap();
    // The last of two counts.
    store.record_dungeon_clear(1, replaced, 6).unwrap();

    let dungeons = [paid, cleared, unpaid, old, replaced];
    store.carry_runs_over().unwrap();
    // The run is that of the next copy, for this day.
    let next = run(paid, 0, day);
    assert_eq!(store.run_bar(1, &next).unwrap(), None);
    store.add_coins(1, -9_999).unwrap();
    assert_eq!(store.run_bar(1, &next).unwrap(), None);
    let tomorrow = run(paid, 0, day + 1);
    let lacks = Some(RunBar::LacksCoins);
    assert_eq!(store.run_bar(1, &tomorrow).unwrap(), lacks);
    store.add_coins(1, 1_400).unwrap();
    // Another restart takes nothing from it.
    let free = free_after_a_restart(&mut store, dungeons, day);
    assert_eq!(free, [true, false, false, false, false]);
    // In this copy nothing is due; the next one is paid.
    assert_eq!(pays(&mut store, &run(paid, 1, day)), None);
    let second = enters(&mut store, 1, &run(paid, 2, day));
    assert_eq!(second, Ok(Run::default()));
    // Until the next restart.
    let free = free_after_a_restart(&mut store, dungeons, day);
    assert_eq!(free, [true, false, false, false, false]);
}

/// A paid run in the copy of a matched party, with a kill that a request had asked for.
#[test]
fn a_database_of_release_0_5_1_keeps_its_runs() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tera.db");
    let day = SEEN.div_euclid(DAY);
    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("schema_0_5_1.sql")).unwrap();
    old.execute_batch(&format!(
        "INSERT INTO characters (id,account_name,name,gender,race,class,appearance,details,shape,
             level,created_at_unix,last_logout_time)
         VALUES (1,'Alice','Alice',0,0,0,x'',x'',x'',65,0,{SEEN});
         INSERT INTO character_dungeon_entries (character_id,continent_id,day,entries)
         VALUES (1,9087,{day},1);
         INSERT INTO character_dungeon_runs VALUES (1,9087,3,100,0,NULL);
         INSERT INTO character_dungeon_run_kills VALUES (1,9087,3,487,101,1);"
    ))
    .unwrap();
    drop(old);
    let mut store = Store::open(&path).unwrap();
    store.grow_coins(|_| RULES).unwrap();
    assert!(store.finish_upgrade().unwrap().is_none(), "nothing moves");
    store.start_clock_at(SEEN).unwrap();
    store.carry_runs_over().unwrap();
    // The file as it was lies beside it, with the kill.
    let copy = Connection::open(store.saved_copy().unwrap()).unwrap();
    let sql = "SELECT kills FROM character_dungeon_run_kills";
    assert_eq!(copy.query_row(sql, [], |row| row.get::<_, i32>(0)), Ok(1));
    drop(copy);
    let terms = RunTerms {
        day,
        copy: 1,
        ..TERMS
    };
    assert!(enters(&mut store, 1, &terms).unwrap().paid);
    drop(store);
    // Back to the old release: it finds every column it reads, and makes its table anew.
    let old = Connection::open(&path).unwrap();
    old.execute_batch(include_str!("schema_0_5_1.sql")).unwrap();
    for table in ["character_dungeon_runs", "character_dungeon_run_kills"] {
        let columns = |db: &Connection| {
            let sql = "SELECT count(*) FROM pragma_table_info(?1)";
            db.query_row(sql, [table], |row| row.get::<_, i32>(0))
                .unwrap()
        };
        let fresh = Connection::open_in_memory().unwrap();
        fresh
            .execute_batch(include_str!("schema_0_5_1.sql"))
            .unwrap();
        assert_eq!(columns(&old), columns(&fresh), "{table}");
    }
}

#[test]
fn a_run_ends_with_its_copy() {
    let mut store = store();
    let next = RunTerms {
        copy: TERMS.copy + 1,
        ..TERMS
    };
    for terms in [TERMS, next] {
        enters(&mut store, 1, &terms).unwrap();
        pays(&mut store, &terms);
    }
    store.forget_copies(&[TERMS.copy]).unwrap();
    assert!(!enters(&mut store, 1, &TERMS).unwrap().paid);
    assert!(enters(&mut store, 1, &next).unwrap().paid);
}

#[test]
fn too_few_coins_or_entries_change_nothing() {
    let mut store = store();
    store.add_coins(1, -1_361).unwrap();
    let lacks = RunBar::LacksCoins;
    assert_eq!(enters(&mut store, 1, &TERMS), Err(lacks));
    assert_eq!(store.run_bar(1, &TERMS).unwrap(), Some(lacks));
    assert_eq!(store.coins(1).unwrap().amount, 39);
    store.add_coins(1, 1).unwrap();
    enters(&mut store, 1, &TERMS).unwrap();
    // Spent before the fight: neither the coins nor the entry.
    store.add_coins(1, -1).unwrap();
    assert_eq!(store.pay_run(1, &TERMS).unwrap(), Err(lacks));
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

/// What was paid before a restart is good for one entry on its own day. Whoever pays again on the
/// next day gets nothing more for it.
#[test]
fn a_run_of_the_day_before_a_restart_gives_nothing_after_the_next_payment() {
    let mut store = begun();
    store.add_coins(1, 1_000).unwrap();
    let day = SEEN.div_euclid(DAY);
    let run = |copy, day| RunTerms {
        copy,
        day,
        daily_limit: 1,
        ..TERMS
    };
    assert_eq!(enters(&mut store, 1, &run(1, day)), Ok(Run::default()));
    assert_eq!(pays(&mut store, &run(1, day)), Some(40));
    store.carry_runs_over().unwrap();
    let tomorrow = day + 1;
    assert_eq!(enters(&mut store, 1, &run(1, tomorrow)), Ok(Run::default()));
    assert_eq!(pays(&mut store, &run(1, tomorrow)), Some(40));
    // The entry of that day is used up.
    let another = enters(&mut store, 1, &run(2, tomorrow));
    assert_eq!(another, Err(RunBar::NoEntries));
}
