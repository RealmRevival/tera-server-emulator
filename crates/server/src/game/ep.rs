// SPDX-License-Identifier: AGPL-3.0-only
//! Experience for enhancement points (EP): what monsters give, and the limit of a day. The limit
//! is a soft one: from about nine tenths of it on less and less is gained, down to a twentieth.
//! What a day leaves of it goes to the next ones. Days begin with those of Vanguard requests.

use tera_assets::constant;
use tera_database::EpState;
use tera_datacenter::{EpSystem, NpcSize, QuestNpc};

/// Experience for a character.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Offer {
    /// Counts toward the limit of the day and shrinks near it.
    Limited(i64),
    /// This share of the level, whatever the limit.
    Level(f64),
}

/// What an [`Offer`] came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gain {
    pub exp: i64,
    pub leveled: bool,
    /// What the limit of the day left of the offer.
    pub reduction: f64,
}

/// What gains and limits are multiplied by: threefold for everybody. An EP level was expected of
/// each day since October 2015, and who was behind it learned faster, up to threefold. From 2021
/// on that level lay so far above the last one that everybody had the most.
pub(crate) fn day_factor() -> f64 {
    constant("ep_day_factor")
}

/// The number of the day at `now`, in Unix seconds.
pub(crate) fn day(now: i64) -> i64 {
    super::vanguard::period(now, 0).day
}

/// The experience of the EP level that `state` has reached.
fn span(ep: &EpSystem, state: &EpState) -> i64 {
    let level = usize::try_from(ep.level(state.exp)).unwrap_or(0);
    let ends = |level: usize| ep.levels.get(level).map_or(0, |level| level.ends);
    ends(level) - level.checked_sub(1).map_or(0, ends)
}

fn fresh_limit(ep: &EpSystem, state: &EpState) -> i64 {
    (tera_assets::ep_daily_limit(ep.level(state.exp)) as f64 * day_factor()) as i64
}

/// The limit of today, with what earlier days have left.
pub(crate) fn limit(ep: &EpSystem, state: &EpState) -> i64 {
    fresh_limit(ep, state) + state.today.saved
}

/// Lets `days` pass: what they leave of their limits is saved, up to that of some levels. None
/// at all still gives the limit of today anew.
pub(crate) fn renew(ep: &EpSystem, state: &mut EpState, days: i64) {
    let most = constant("ep_most_saved_levels") * day_factor() * span(ep, state) as f64;
    let left = fresh_limit(ep, state).saturating_mul(days) - state.today.gained;
    state.today.saved = (left + state.today.saved).clamp(0, most as i64);
    state.today.gained = 0;
}

/// Begins `day` when it is later than that of `state`. A clock that is set back changes nothing,
/// so that setting it forward again does not begin the same day once more.
pub(crate) fn begin_day(ep: &EpSystem, state: &mut EpState, day: i64) -> bool {
    let days = day - state.today.day;
    if days <= 0 {
        return false;
    }
    state.today.day = day;
    renew(ep, state, days);
    true
}

/// The share of an offer that is gained today.
fn reduction(gained: i64, limit: i64) -> f64 {
    if limit <= 0 {
        return 1.0;
    }
    let (from, least) = (constant("ep_reduced_from"), constant("ep_least_share"));
    // Halfway at the limit itself, and as far beyond it as it begins before.
    let left = (limit - gained) as f64 / limit as f64;
    let share = (left / (2.0 * (1.0 - from)) + 0.5) * (1.0 - least);
    share.clamp(least, 1.0)
}

impl Offer {
    /// The offer with what boosts add to it.
    pub(crate) fn boosted(self, factor: f64) -> Self {
        match self {
            Self::Limited(exp) => Self::Limited((exp as f64 * factor + 1e-3) as i64),
            Self::Level(share) => Self::Level(share * factor),
        }
    }
}

/// Adds what `offer` comes to on `day`; `None` when that is nothing.
pub(crate) fn gain(ep: &EpSystem, state: &mut EpState, day: i64, offer: Offer) -> Option<Gain> {
    let level = ep.level(state.exp);
    if state.exp <= 0 || level >= ep.max_level {
        return None;
    }
    begin_day(ep, state, day);
    let reduction = reduction(state.today.gained, limit(ep, state));
    let (offered, share) = match offer {
        Offer::Limited(exp) => (exp as f64 * day_factor(), reduction),
        Offer::Level(share) => (span(ep, state) as f64 * share * day_factor(), 1.0),
    };
    let exp = (offered * share) as i64;
    if exp <= 0 {
        return None;
    }
    let last = usize::try_from(ep.max_level).ok()?.checked_sub(1)?;
    state.exp = (state.exp + exp).min(ep.levels.get(last)?.ends);
    state.today.gained += exp;
    if let Offer::Level(_) = offer {
        // It leaves as much to gain today as before.
        state.today.saved += (offered * (1.0 - reduction)) as i64;
    }
    Some(Gain {
        exp,
        leveled: ep.level(state.exp) > level,
        reduction: share,
    })
}

/// What the kill of a monster offers each member of the party that gets experience for it. It is not
/// shared among them.
pub(crate) fn hunt(key: QuestNpc, size: NpcSize) -> i64 {
    let own = tera_assets::ep_monster(key.hunting_zone_id.into(), key.template_id);
    own.unwrap_or(match size {
        NpcSize::Large => constant("ep_large_monster") as i64,
        _ => 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_database::EpDay;
    use tera_datacenter::{EpLevel, EpPerk};

    /// The first levels of the client.
    fn system() -> EpSystem {
        let ends = [1, 100, 200, 300, 500, 900, 1_400];
        EpSystem {
            max_level: 6,
            max_points: 500,
            levels: ends.map(|ends| EpLevel { ends, points: 1 }).to_vec(),
            perks: Vec::<EpPerk>::new(),
            ..Default::default()
        }
    }

    /// A character at `exp` on day 10.
    fn state(exp: i64, gained: i64, saved: i64) -> EpState {
        EpState {
            exp,
            today: EpDay {
                day: 10,
                gained,
                saved,
            },
            ..Default::default()
        }
    }

    #[test]
    fn gains_shrink_around_the_limit_of_the_day() {
        let shares = [0, 888, 889, 900, 1_000, 1_089, 1_090, 5_000].map(|gained| {
            let share = reduction(gained, 1_000);
            (share * 1_000.0).round() as i64
        });
        assert_eq!(shares, [1_000, 1_000, 1_000, 950, 475, 52, 50, 50]);
        assert_eq!(reduction(10, 0), 1.0);

        let ep = system();
        // Level 4 has a limit of three times 500 a day, and gains are threefold too.
        let mut fresh = state(301, 0, 0);
        assert_eq!(limit(&ep, &fresh), 1_500);
        let gained = gain(&ep, &mut fresh, 10, Offer::Limited(10)).unwrap();
        assert_eq!(
            (gained.exp, gained.leveled, gained.reduction),
            (30, false, 1.0)
        );
        assert_eq!((fresh.exp, fresh.today.gained), (331, 30));
        let mut full = state(301, 1_500, 0);
        assert_eq!(
            gain(&ep, &mut full, 10, Offer::Limited(10)).unwrap().exp,
            14
        );
        // Less than one is nothing.
        let mut over = state(301, 2_700, 0);
        assert_eq!(gain(&ep, &mut over, 10, Offer::Limited(6)), None);
        assert_eq!(over, state(301, 2_700, 0));
        assert_eq!(gain(&ep, &mut over, 10, Offer::Limited(0)), None);
        assert_eq!(gain(&ep, &mut over, 10, Offer::Limited(-5)), None);
    }

    #[test]
    fn a_share_of_a_level_does_not_use_up_the_day() {
        let ep = system();
        let mut full = state(301, 1_500, 0);
        let gained = gain(&ep, &mut full, 10, Offer::Level(0.1)).unwrap();
        assert_eq!((gained.exp, gained.reduction), (60, 1.0));
        // Half of it would have been lost to the limit, and that much is added to it.
        assert_eq!((full.today.gained, full.today.saved), (1_560, 31));
    }

    #[test]
    fn days_leave_what_was_not_gained() {
        let ep = system();
        let after = |mut state: EpState, day| {
            begin_day(&ep, &mut state, day);
            (state.today.gained, state.today.saved, state.today.day)
        };
        assert_eq!(after(state(301, 1_500, 0), 11), (0, 0, 11));
        assert_eq!(after(state(301, 1_540, 0), 11), (0, 0, 11), "no debts");
        assert_eq!(after(state(301, 100, 50), 11), (0, 1_450, 11));
        assert_eq!(after(state(301, 0, 0), 13), (0, 4_500, 13));
        // No more than ten levels of 200, threefold.
        assert_eq!(after(state(301, 0, 0), 400), (0, 6_000, 400));
        assert_eq!(after(state(301, 70, 5), 10), (70, 5, 10), "the same day");
        assert_eq!(after(state(301, 70, 5), 9), (70, 5, 10), "a clock set back");
        let mut anew = state(301, 500, 0);
        renew(&ep, &mut anew, 0);
        assert_eq!((anew.today.gained, limit(&ep, &anew)), (0, 1_500));
        // A gain on the next day counts for that one.
        let mut next = state(301, 1_500, 0);
        assert_eq!(
            gain(&ep, &mut next, 11, Offer::Limited(10)).unwrap().exp,
            30
        );
        assert_eq!(next.today.gained, 30);
    }

    #[test]
    fn levels_come_with_experience_and_end_with_the_last_one() {
        let ep = system();
        let mut near = state(495, 0, 0);
        assert!(
            gain(&ep, &mut near, 10, Offer::Limited(10))
                .unwrap()
                .leveled
        );
        assert_eq!(ep.level(near.exp), 5);
        let mut last = state(890, 0, 0);
        assert!(
            gain(&ep, &mut last, 10, Offer::Limited(400))
                .unwrap()
                .leveled
        );
        assert_eq!((last.exp, ep.level(last.exp)), (900, 6));
        assert_eq!(gain(&ep, &mut last, 10, Offer::Limited(400)), None);
        // Nobody gains before it has begun.
        assert_eq!(gain(&ep, &mut state(0, 0, 0), 10, Offer::Limited(10)), None);
    }

    #[test]
    fn large_monsters_give_experience_unless_the_table_says_otherwise() {
        let monster = |hunting_zone_id, template_id, size| {
            let key = QuestNpc {
                hunting_zone_id,
                template_id,
            };
            hunt(key, size)
        };
        assert_eq!(monster(9_999, 1, NpcSize::Large), 10);
        assert_eq!(monster(9_999, 1, NpcSize::Medium), 0);
        assert_eq!(monster(3_035, 1_003, NpcSize::Large), 30_000);
        assert_eq!(monster(110, 2_000, NpcSize::Large), 0, "a statue");
    }
}
