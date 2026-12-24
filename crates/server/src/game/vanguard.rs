// SPDX-License-Identifier: AGPL-3.0-only
//! Rules of Vanguard requests: when a day and a week begin, which requests a character has, and
//! how many pay in full.
//!
//! A character has at most one request of each category. The item level it wears and the limits
//! of the day decide only what it gets: until it reaches those limits the requests with full pay,
//! after that the others, which count for nothing. What it holds without any progress goes when
//! it no longer fits and is drawn again each day. A request with progress stays as long as the
//! character level allows it, and one that is ready to be reported always.

use std::collections::BTreeMap;

use tera_assets::constant;
use tera_database::{RequestCount, RequestPeriod, RequestState};
use tera_datacenter::{RequestKind, VanguardRequest, VanguardRules};

const DAY_S: i64 = 86_400;
/// 1970-01-01 was a Thursday, three days after a Monday.
const EPOCH_WEEKDAY: i64 = 3;

fn since_reset(now: i64) -> i64 {
    now - constant("vanguard_reset_hour") as i64 * 3_600
}

/// The day and the week at `now` (Unix seconds). Days begin at the reset hour in UTC, weeks with
/// the day `reset_weekday` (0 for Monday).
pub(crate) fn period(now: i64, reset_weekday: i64) -> RequestPeriod {
    let day = since_reset(now).div_euclid(DAY_S);
    RequestPeriod {
        day,
        week: (day + EPOCH_WEEKDAY - reset_weekday).div_euclid(7),
    }
}

/// Seconds until the next day and the next week.
pub(crate) fn seconds_left(now: i64, reset_weekday: i64) -> (i64, i64) {
    let RequestPeriod { day, week } = period(now, reset_weekday);
    let next_week = (week + 1) * 7 - EPOCH_WEEKDAY + reset_weekday;
    let until = |day: i64| day * DAY_S - since_reset(now);
    (until(day + 1), until(next_week))
}

pub(crate) fn count(kind: RequestKind) -> RequestCount {
    match kind {
        RequestKind::Dungeon | RequestKind::SoloDungeon => RequestCount::Dungeon,
        RequestKind::Battleground => RequestCount::Battleground,
        RequestKind::Field => RequestCount::Field,
    }
}

/// Whether requests of `kind` still pay in full today.
pub(crate) fn pays_in_full(
    rules: &VanguardRules,
    state: &RequestState,
    level: i32,
    kind: RequestKind,
) -> bool {
    let limits = rules.limits(level);
    let done = match count(kind) {
        RequestCount::Dungeon => state.dungeons,
        RequestCount::Battleground => state.battlegrounds,
        RequestCount::Field => state.fields,
    };
    state.today() < limits.total && done < limits.of(kind)
}

/// A request in the journal of a character.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Held<'a> {
    pub request: &'a VanguardRequest,
    pub started: bool,
    pub ready: bool,
}

/// What [`settle`] changes, by quest.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes {
    pub dropped: Vec<i32>,
    pub added: Vec<i32>,
}

/// Works out which requests a character of `level` and `item_level` loses and gets. `open` are
/// those that can be done on this server; `roll` picks one of so many equal ones.
pub(crate) fn settle<'a>(
    rules: &VanguardRules,
    open: impl Iterator<Item = &'a VanguardRequest>,
    state: &RequestState,
    (level, item_level): (i32, f32),
    held: &[Held<'_>],
    mut roll: impl FnMut(usize) -> usize,
) -> Changes {
    let suits = |request: &VanguardRequest| level >= rules.from_level && request.suits(level);
    let open: Vec<_> = open.collect();
    let known = |id: i32| open.iter().any(|open| open.id == id);
    let fits = |request: &VanguardRequest| {
        suits(request)
            && request.item_level <= item_level
            && request.full_pay == pays_in_full(rules, state, level, request.kind)
    };
    let mut dropped = Vec::new();
    let mut taken = Vec::new();
    for held in held {
        let request = held.request;
        let keeps = held.ready
            || known(request.id)
                && if held.started {
                    suits(request) || level <= request.keep_level
                } else {
                    fits(request) && !state.new_day
                };
        if keeps {
            taken.push(request.category);
        } else {
            dropped.push(request.quest_id);
        }
    }
    let mut best = BTreeMap::<i32, Vec<&VanguardRequest>>::new();
    for &request in open.iter().filter(|request| fits(request)) {
        let done = !request.repeats && state.reported.contains(&request.quest_id);
        if done || taken.contains(&request.category) {
            continue;
        }
        let equal = best.entry(request.category).or_default();
        let highest = equal.first().map_or(f32::MIN, |other| other.item_level);
        if request.item_level > highest {
            equal.clear();
        }
        if request.item_level >= highest {
            equal.push(request);
        }
    }
    let mut added: Vec<i32> = best
        .into_values()
        .map(|equal| equal[roll(equal.len()) % equal.len()].quest_id)
        .collect();
    // One that was drawn again stays as it is.
    dropped.retain(|quest| match added.iter().position(|new| new == quest) {
        Some(again) => {
            added.remove(again);
            false
        }
        None => true,
    });
    Changes { dropped, added }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_datacenter::RequestLimits;

    const WEDNESDAY: i64 = 2;

    #[test]
    fn days_begin_at_seven_and_weeks_on_wednesday() {
        // 2026-12-22 is a Tuesday.
        let tuesday = 1_797_897_600;
        let hour = |hours: i64| tuesday + hours * 3_600;
        let before = period(hour(6), WEDNESDAY);
        let after = period(hour(7), WEDNESDAY);
        assert_eq!(after.day, before.day + 1);
        assert_eq!(after.week, before.week);
        let late = period(hour(24 + 7) - 1, WEDNESDAY);
        assert_eq!(late, after);
        let wednesday = period(hour(24 + 7), WEDNESDAY);
        assert_eq!(
            (wednesday.day, wednesday.week),
            (after.day + 1, after.week + 1)
        );
        assert_eq!(period(hour(8 * 24 + 7) - 1, WEDNESDAY).week, wednesday.week);
        assert_eq!(seconds_left(hour(6), WEDNESDAY), (3_600, 25 * 3_600));
        assert_eq!(seconds_left(hour(24 + 7), WEDNESDAY), (DAY_S, 7 * DAY_S));
    }

    fn request(id: i32, category: i32, full_pay: bool) -> VanguardRequest {
        VanguardRequest {
            id,
            quest_id: id * 10,
            category,
            full_pay,
            repeats: true,
            min_level: 20,
            max_level: 22,
            keep_level: 23,
            ..Default::default()
        }
    }

    fn rules() -> VanguardRules {
        VanguardRules {
            from_level: 20,
            limits: vec![RequestLimits {
                min_level: 10,
                max_level: 59,
                total: 3,
                dungeons: 3,
                battlegrounds: 3,
                fields: 2,
            }],
            ..Default::default()
        }
    }

    fn held(request: &VanguardRequest, started: bool, ready: bool) -> Held<'_> {
        Held {
            request,
            started,
            ready,
        }
    }

    fn changes(dropped: &[i32], added: &[i32]) -> Changes {
        Changes {
            dropped: dropped.to_vec(),
            added: added.to_vec(),
        }
    }

    #[test]
    fn a_level_gives_one_request_of_each_category() {
        let mut strong = request(3, 7, true);
        strong.item_level = 100.0;
        let all = [
            request(1, 7, true),
            request(2, 8, true),
            strong,
            request(4, 7, false),
        ];
        let state = RequestState::default();
        let given = |level, item_level| {
            settle(
                &rules(),
                all.iter(),
                &state,
                (level, item_level),
                &[],
                |_| 0,
            )
        };
        assert_eq!(given(19, 50.0), Changes::default());
        assert_eq!(given(20, 50.0), changes(&[], &[10, 20]));
        assert_eq!(given(22, 100.0), changes(&[], &[30, 20]));
        assert_eq!(given(23, 100.0), Changes::default());
    }

    #[test]
    fn a_request_that_no_longer_fits_goes_unless_it_is_ready_or_begun() {
        let all = [request(1, 7, true)];
        let state = RequestState::default();
        let after = |level, started, ready| {
            let held = [held(&all[0], started, ready)];
            settle(&rules(), all.iter(), &state, (level, 0.0), &held, |_| 0)
        };
        assert_eq!(after(22, false, false), Changes::default());
        assert_eq!(after(23, false, false), changes(&[10], &[]));
        assert_eq!(after(23, true, false), Changes::default());
        assert_eq!(after(24, true, false), changes(&[10], &[]));
        assert_eq!(after(60, true, true), Changes::default());
    }

    #[test]
    fn a_weaker_weapon_takes_only_what_is_not_begun() {
        let mut all = [request(1, 7, true), request(2, 7, true)];
        all[0].item_level = 400.0;
        // Requests from level 60 on have no level up to which they may be kept.
        all.iter_mut().for_each(|request| request.keep_level = 0);
        let state = RequestState::default();
        let after = |item_level, started| {
            let held = [held(&all[0], started, false)];
            settle(&rules(), all.iter(), &state, (20, item_level), &held, |_| 0)
        };
        assert_eq!(after(400.0, false), Changes::default());
        assert_eq!(after(399.0, false), changes(&[10], &[20]));
        assert_eq!(after(399.0, true), Changes::default());
        assert_eq!(after(0.0, true), Changes::default());
    }

    #[test]
    fn what_can_no_longer_be_done_goes_even_when_it_is_begun() {
        let gone = request(1, 7, true);
        let state = RequestState::default();
        let after = |ready| {
            let held = [held(&gone, true, ready)];
            settle(
                &rules(),
                std::iter::empty(),
                &state,
                (20, 0.0),
                &held,
                |_| 0,
            )
        };
        assert_eq!(after(false), changes(&[10], &[]));
        assert_eq!(after(true), Changes::default());
    }

    #[test]
    fn the_limit_of_the_day_brings_the_requests_with_less_pay() {
        let mut once = request(3, 9, true);
        once.repeats = false;
        let all = [request(1, 7, true), request(2, 7, false), once];
        let mut state = RequestState {
            fields: 1,
            ..Default::default()
        };
        state.reported.insert(30);
        let given = |state: &RequestState, held: &[Held<'_>]| {
            settle(&rules(), all.iter(), state, (20, 0.0), held, |_| 0)
        };
        // The third is done for today.
        assert_eq!(given(&state, &[]), changes(&[], &[10]));
        state.fields = 2;
        assert!(!pays_in_full(&rules(), &state, 20, RequestKind::Field));
        assert!(pays_in_full(&rules(), &state, 20, RequestKind::Dungeon));
        let holding = |started, ready| [held(&all[0], started, ready)];
        assert_eq!(given(&state, &holding(false, false)), changes(&[10], &[20]));
        assert_eq!(given(&state, &holding(true, true)), Changes::default());
        // The last report with full pay leaves the others that are begun.
        assert_eq!(given(&state, &holding(true, false)), Changes::default());
        // And the new day those with less pay.
        let less = [held(&all[1], true, false)];
        let morning = RequestState {
            new_day: true,
            ..Default::default()
        };
        assert_eq!(given(&morning, &less).dropped, [0; 0]);
        let less = [held(&all[1], false, false)];
        assert_eq!(given(&morning, &less).dropped, [20]);
        state.dungeons = 1;
        assert!(!pays_in_full(&rules(), &state, 20, RequestKind::Dungeon));
    }

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn every_level_has_what_a_character_of_it_can_finish() {
        use std::path::Path;
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let mut catalog = tera_datacenter::RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let rules = catalog.vanguard();
        let given = |level, item_level, full_pay| {
            let limits = rules.limits(20);
            let state = RequestState {
                fields: if full_pay { 0 } else { limits.total },
                ..Default::default()
            };
            let standing = (level, item_level);
            settle(rules, catalog.open_requests(), &state, standing, &[], |_| 0).added
        };
        // Ten fish: with battlegrounds the only request from level 65 on that asks for no gear.
        const FISH: i32 = 983_501;
        let battlegrounds: Vec<i32> = rules
            .requests
            .iter()
            .filter(|request| request.kind == RequestKind::Battleground)
            .map(|request| request.quest_id)
            .collect();
        let hunt = |quest: &i32| *quest != FISH && !battlegrounds.contains(quest);
        // Gear of the level: the requests ask for none below level 65.
        for level in 20..=70 {
            for item_level in [0.0, 409.0, 412.0, 439.0, 446.0, 600.0] {
                for full_pay in [true, false] {
                    let given = given(level, item_level, full_pay);
                    println!("{level} {item_level} {full_pay}: {given:?}");
                    let least = if level < 65 { 0.0 } else { 410.0 };
                    let hunts = given.iter().any(hunt);
                    assert_eq!(hunts, item_level >= least, "level {level}");
                }
            }
        }
        // What nobody can finish is not handed out: at level 65 with item level 412 only
        // Celestial Arena, four missions of the Guardian Legion and the fish are left, without
        // Echoes of Aranea.
        let mut left = given(65, 412.0, true);
        left.sort_unstable();
        assert_eq!(left, [983_001, 983_302, 983_303, 983_304, 983_402, FISH]);
        for request in &rules.requests {
            assert!(catalog.quest(request.quest_id).is_some(), "{}", request.id);
            for pay in request.pay.iter().filter(|pay| pay.reputation > 0) {
                assert!(catalog.reputation(pay.reputation).is_some());
            }
        }
    }

    #[test]
    fn a_new_day_draws_untouched_requests_again() {
        let all = [request(1, 7, true), request(2, 7, true)];
        let state = RequestState {
            new_day: true,
            ..Default::default()
        };
        let after = |started, pick| {
            let held = [held(&all[0], started, false)];
            settle(&rules(), all.iter(), &state, (20, 0.0), &held, |_| pick)
        };
        assert_eq!(after(true, 1), Changes::default());
        assert_eq!(after(false, 1), changes(&[10], &[20]));
        assert_eq!(after(false, 0), Changes::default());
    }
}
