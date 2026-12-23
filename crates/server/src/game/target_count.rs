// SPDX-License-Identifier: AGPL-3.0-only
//! What a strike loses when it takes several targets.
//!
//! The texts of GF name the rule ("Damage of Rain of Arrows is not diverted", "Increases damage
//! to multiple targets with Whirlwind"), but GF ships neither its numbers nor its exceptions:
//! those are Inferred. Only damage by power is weakened; fixed losses of HP and heals are not.
//! One target always takes everything.

use tera_assets::{TargetCountException, target_count_share};
use tera_datacenter::Spread;

use crate::skill_effects::{Contact, RunningEffect};

/// The place of a target among those of its strike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crowd {
    /// Struck before it: by the same area, nearest first, by the same shot, or by the same
    /// flying projectile.
    pub before: usize,
    /// All that the area takes; for a shot or projectile, those struck so far with this one.
    pub targets: usize,
    /// A shot or projectile strikes it, not an area.
    pub in_flight: bool,
}

impl Crowd {
    pub const ALONE: Self = Self {
        before: 0,
        targets: 1,
        in_flight: false,
    };

    /// The target that a shot or projectile meets after `before` others.
    pub fn on_the_way(before: usize) -> Self {
        Self {
            before,
            targets: before + 1,
            in_flight: true,
        }
    }

    /// The share of its damage that the strike keeps against this target. `bonus` is what
    /// passivities of the attacker add to it, and its abnormalities `effects` may replace it.
    pub fn share<'a>(
        self,
        (spread, exception): (Spread, Option<TargetCountException>),
        bonus: f64,
        effects: impl IntoIterator<Item = &'a RunningEffect>,
        contact: Contact,
    ) -> f64 {
        if let Some(share) = crate::skill_effects::undivided(effects, contact, self.targets) {
            return share;
        }
        let shared = || (target_count_share(self.targets).shared + bonus).min(1.0);
        let pierced = || target_count_share(self.before + 1).pierced;
        match (spread, exception) {
            (_, Some(TargetCountException::Exempt)) => 1.0,
            (_, Some(TargetCountException::Both)) => shared() * pierced(),
            (Spread::Shared, None) => shared(),
            (Spread::InOrder, None) => pierced(),
            (Spread::Flight, None) if self.in_flight => pierced(),
            (Spread::Flight, None) => 1.0,
        }
    }
}

/// The places of targets that several areas took, in the order they are struck.
///
/// `struck` names the area of each target, `None` for one that does not count: an earlier slice
/// of the same swing struck it already. `more` counts targets that are not in the list.
pub fn places(struck: &[Option<usize>], more: usize) -> Vec<Crowd> {
    let of = |area: usize, struck: &[Option<usize>]| {
        struck.iter().filter(|&&other| other == Some(area)).count()
    };
    struck
        .iter()
        .enumerate()
        .map(|(index, area)| {
            area.map_or(Crowd::ALONE, |area| Crowd {
                before: of(area, &struck[..index]),
                targets: of(area, struck) + more,
                in_flight: false,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANY: Contact<'static> = Contact {
        categories: &[],
        other: None,
    };

    fn shares(rule: (Spread, Option<TargetCountException>), crowds: &[Crowd], bonus: f64) -> f64 {
        let share = |crowd: &Crowd| crowd.share(rule, bonus, &[], ANY);
        crowds.iter().map(share).sum()
    }

    #[test]
    fn targets_share_a_swing_and_shots_lose_by_the_way() {
        let three = places(&[Some(0); 3], 0);
        let close = |found: f64, wanted: f64| assert!((found - wanted).abs() < 1e-9, "{found}");
        close(shares((Spread::Shared, None), &three, 0.0), 2.1);
        close(shares((Spread::InOrder, None), &three, 0.0), 2.94);
        // What bursts from a projectile loses nothing, the projectile itself does.
        close(shares((Spread::Flight, None), &three, 0.0), 3.0);
        let way: Vec<_> = (0..3).map(Crowd::on_the_way).collect();
        close(shares((Spread::Flight, None), &way, 0.0), 2.94);
        let both = (Spread::Flight, Some(TargetCountException::Both));
        close(shares(both, &way, 0.0), 1.0 + 0.8 * 0.98 + 0.7 * 0.96);
        close(shares(both, &three, 0.0), 0.7 * 2.94);
        let exempt = (Spread::Flight, Some(TargetCountException::Exempt));
        close(shares(exempt, &way, 0.0), 3.0);
        // Flame Pillar with its passive skill: full damage up to twelve targets.
        for (targets, share) in [(12, 1.0), (13, 0.995)] {
            let all = places(&vec![Some(0); targets], 0);
            close(all[0].share((Spread::Shared, None), 0.67, &[], ANY), share);
        }
    }

    #[test]
    fn one_target_takes_exactly_everything() {
        for spread in [Spread::Shared, Spread::InOrder, Spread::Flight] {
            for exception in [
                None,
                Some(TargetCountException::Both),
                Some(TargetCountException::Exempt),
            ] {
                for crowd in [Crowd::ALONE, Crowd::on_the_way(0)] {
                    for bonus in [0.0, 0.67] {
                        let share = crowd.share((spread, exception), bonus, &[], ANY);
                        assert_eq!(share.to_bits(), 1.0_f64.to_bits());
                    }
                }
            }
        }
    }

    #[test]
    fn each_area_counts_its_own_and_no_one_twice() {
        let found = places(&[Some(0), Some(1), None, Some(0)], 0);
        let numbers: Vec<_> = found.iter().map(|it| (it.before, it.targets)).collect();
        assert_eq!(numbers, [(0, 2), (0, 1), (0, 1), (1, 2)]);
        // The opponent of a duel stands among the monsters.
        assert_eq!(places(&[Some(0)], 1)[0].targets, 2);
    }
}
