// SPDX-License-Identifier: AGPL-3.0-only
//! The rules for putting abnormalities on a creature and for ending them, shared by players
//! and NPCs. What the client data leaves out comes from `combat/abnormality_rules.tsv`.

use tera_assets::{CancelCondition, abnormality_rule};
use tera_datacenter::{FollowUp, FollowUpTime, RuntimeCatalog};

/// Abnormalities a creature carries at most.
pub(crate) const SLOTS: usize = 70;

/// Links (companions, stack triggers, follow-ups) one abnormality may set off in a row; the
/// authored chains are far shorter.
pub(crate) const MAX_CHAIN: usize = 16;

/// Why an abnormality ends, which decides its parting effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndReason {
    /// It ran out by itself.
    Expired,
    /// A condition of its own cancelled it whole.
    Cancelled,
    /// Something else took it: a stronger one, death, the end of its owner, the server.
    Removed,
}

/// What becomes of an abnormality put on a creature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Admission {
    Refused,
    /// The same abnormality runs already.
    Refresh,
    /// It begins and ends the one of its kind.
    Begin {
        replaces: Option<u32>,
    },
}

/// `duration_ms` times `scale`; one without a time limit stays so.
pub(crate) fn stretched(duration_ms: u64, scale: f64) -> u64 {
    if scale == 1.0 || duration_ms >= i32::MAX as u64 {
        return duration_ms;
    }
    (duration_ms as f64 * scale).round() as u64
}

/// Whether a creature of `level` that carries `running` takes abnormality `id`.
///
/// A creature carries one abnormality of each kind: a lower level never replaces a higher one,
/// an equal or higher one takes its place.
pub(crate) fn admit(
    catalog: &RuntimeCatalog,
    running: &[u32],
    id: u32,
    (level, in_combat): (i32, bool),
) -> Admission {
    let rule = abnormality_rule(id);
    if rule.held_back
        || !rule.levels.contains(&level)
        || (rule.peace_only && in_combat)
        || rule.needs.is_some_and(|needed| !running.contains(&needed))
    {
        return Admission::Refused;
    }
    let new = catalog.abnormality_stats(id);
    let Some(old) = running.iter().copied().find(|&old| {
        old == id || (new.kind != 0 && catalog.abnormality_stats(old).kind == new.kind)
    }) else {
        return Admission::Begin { replaces: None };
    };
    if abnormality_rule(old).no_overwrite || new.level < catalog.abnormality_stats(old).level {
        Admission::Refused
    } else if old != id {
        Admission::Begin {
            replaces: Some(old),
        }
    } else if rule.no_refresh || (new.infinite && !rule.infinity_stack) {
        Admission::Refused
    } else {
        Admission::Refresh
    }
}

/// The abnormality that makes room for a new one when all slots are taken: the highest
/// priority number, and of those the one that ends first.
pub(crate) fn crowded_out<T: Ord>(
    catalog: &RuntimeCatalog,
    running: impl ExactSizeIterator<Item = (u32, T)>,
) -> Option<u32> {
    if running.len() < SLOTS {
        return None;
    }
    running
        .min_by(|(first, first_end), (second, second_end)| {
            let priority = |id| catalog.abnormality_stats(id).priority;
            priority(*second)
                .cmp(&priority(*first))
                .then_with(|| first_end.cmp(second_end))
        })
        .map(|(id, _)| id)
}

/// The abnormalities among `running` that `condition` ends; `categories` are those of the skill
/// that caused it, if any.
pub(crate) fn cancelled(
    running: impl Iterator<Item = u32>,
    condition: CancelCondition,
    categories: &[i32],
) -> Vec<u32> {
    let mut ids: Vec<u32> = running
        .filter(|&id| abnormality_rule(id).cancelled_by(condition, categories))
        .collect();
    ids.sort_unstable();
    ids
}

/// What begins when abnormality `id` ends for `reason`.
pub(crate) fn follow_ups(
    catalog: &RuntimeCatalog,
    id: u32,
    reason: EndReason,
) -> impl Iterator<Item = FollowUp> {
    catalog
        .abnormality_follow_ups(id)
        .iter()
        .copied()
        .filter(move |follow_up| match follow_up.after {
            FollowUpTime::Expiry => reason == EndReason::Expired,
            FollowUpTime::Cancel => reason == EndReason::Cancelled,
            FollowUpTime::AnyEnd => true,
        })
}

/// Takes `damage` from `barrier` as long as `mp` pays for it; returns the absorbed part and
/// whether this used up the barrier, which it also does when the MP run out.
pub(crate) fn absorb_for_mp(
    barrier: &mut tera_datacenter::Barrier,
    mp: &mut i32,
    damage: i64,
) -> (i64, bool) {
    let taken = damage.min(barrier.pool).max(0);
    if taken == 0 {
        return (0, false);
    }
    let cost = taken as f64 * barrier.mp_rate;
    let (absorbed, dry) = if cost > f64::from(*mp) {
        ((f64::from(*mp) / barrier.mp_rate) as i64, true)
    } else {
        (taken, false)
    };
    *mp = (*mp - (cost as i32).max(1)).max(0);
    barrier.pool = if dry { 0 } else { barrier.pool - absorbed };
    (absorbed, barrier.pool == 0)
}

/// Takes `damage` from a shield `pool`; returns the absorbed part and whether this used the
/// pool up.
pub(crate) fn absorb(pool: &mut i64, damage: i64) -> (i64, bool) {
    let absorbed = damage.min(*pool).max(0);
    *pool -= absorbed;
    (absorbed, absorbed > 0 && *pool == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(abnormalities: &str) -> RuntimeCatalog {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("abnormalities.json"), abnormalities).unwrap();
        RuntimeCatalog::from_cache(dir.path()).unwrap()
    }

    #[test]
    fn a_barrier_takes_damage_for_mp() {
        let full = tera_datacenter::Barrier {
            pool: 40_000,
            mp_rate: 0.02,
        };
        let hit = |mut barrier: tera_datacenter::Barrier, mut mp, damage| {
            let taken = absorb_for_mp(&mut barrier, &mut mp, damage);
            (taken, barrier.pool, mp)
        };
        assert_eq!(hit(full, 3_000, 10_000), ((10_000, false), 30_000, 2_800));
        // The rest of a hit goes through, and even a scratch costs one point.
        assert_eq!(hit(full, 3_000, 50_000), ((40_000, true), 0, 2_200));
        assert_eq!(hit(full, 3_000, 10), ((10, false), 39_990, 2_999));
        // 100 MP pay for 5,000 damage; then it breaks.
        assert_eq!(hit(full, 100, 10_000), ((5_000, true), 0, 0));
        assert_eq!(hit(full, 100, 0), ((0, false), 40_000, 100));
    }

    #[test]
    fn one_abnormality_of_a_kind_runs_and_a_weaker_one_is_refused() {
        let catalog = catalog(
            r#"[{"Id":1,"DurationMs":1000,"Kind":7,"Level":1},
                {"Id":2,"DurationMs":1000,"Kind":7,"Level":2},
                {"Id":3,"DurationMs":1000,"Kind":7,"Level":2},
                {"Id":4,"DurationMs":1000,"Kind":8,"Level":1},
                {"Id":5,"DurationMs":2147483647,"Infinite":true}]"#,
        );
        let admit = |running: &[u32], id| admit(&catalog, running, id, (65, false));
        let begin = |replaces| Admission::Begin { replaces };
        assert_eq!(admit(&[], 1), begin(None));
        assert_eq!(admit(&[4, 1], 2), begin(Some(1)));
        assert_eq!(admit(&[2], 3), begin(Some(2)));
        assert_eq!(admit(&[2], 1), Admission::Refused);
        assert_eq!(admit(&[2], 2), Admission::Refresh);
        assert_eq!(admit(&[5], 5), Admission::Refused);
    }

    #[test]
    fn listed_rules_refuse_refreshes_levels_and_missing_companions() {
        let catalog = RuntimeCatalog::default();
        let admit = |running: &[u32], id| admit(&catalog, running, id, (65, true));
        // Shield Barrier needs its stance; 15 begins out of combat only.
        assert_eq!(admit(&[], 103_100), Admission::Refused);
        assert_ne!(admit(&[102_900], 103_100), Admission::Refused);
        assert_eq!(admit(&[], 15), Admission::Refused);
    }

    #[test]
    fn a_full_creature_drops_the_highest_priority_number_that_ends_first() {
        let entries: Vec<String> = (1..=70)
            .map(|id| {
                let priority = if id > 60 { 8 } else { 1 };
                format!(r#"{{"Id":{id},"DurationMs":1000,"Priority":{priority}}}"#)
            })
            .collect();
        let catalog = catalog(&format!("[{}]", entries.join(",")));
        let running: Vec<(u32, u32)> = (1..=70).map(|id| (id, 1000 - id)).collect();
        assert_eq!(crowded_out(&catalog, running.iter().copied()), Some(70));
        assert_eq!(crowded_out(&catalog, running[1..].iter().copied()), None);
    }

    #[test]
    fn follow_ups_depend_on_how_the_abnormality_ended() {
        let catalog = catalog(
            r#"[{"Id":1,"DurationMs":1000,"FollowUps":[{"AbnormalityId":2},
                {"AbnormalityId":3,"After":"Cancel"},{"AbnormalityId":4,"After":"AnyEnd"}]}]"#,
        );
        let ids = |reason| -> Vec<u32> {
            follow_ups(&catalog, 1, reason)
                .map(|follow_up| follow_up.abnormality_id)
                .collect()
        };
        assert_eq!(ids(EndReason::Expired), [2, 4]);
        assert_eq!(ids(EndReason::Cancelled), [3, 4]);
        assert_eq!(ids(EndReason::Removed), [4]);
    }

    #[test]
    fn what_is_held_back_never_begins() {
        // The stun of Hellen's 1616 and her endless immunity.
        for id in [32_092_004, 32_092_039] {
            let admission = admit(&RuntimeCatalog::default(), &[], id, (70, true));
            assert_eq!(admission, Admission::Refused);
        }
    }

    #[test]
    fn durations_stretch_unless_they_are_unlimited() {
        assert_eq!(stretched(20_000, 1.4), 28_000);
        assert_eq!(stretched(10_000, 0.7), 7_000);
        assert_eq!(stretched(i32::MAX as u64, 1.5), i32::MAX as u64);
    }

    #[test]
    fn a_shield_breaks_when_its_pool_is_used_up() {
        let mut pool = 1_000;
        assert_eq!(absorb(&mut pool, 400), (400, false));
        assert_eq!(absorb(&mut pool, 600), (600, true));
        assert_eq!(absorb(&mut pool, 50), (0, false));
        assert_eq!(pool, 0);
    }
}
