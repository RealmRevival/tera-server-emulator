// SPDX-License-Identifier: AGPL-3.0-only
//! Fixed changes of HP a skill authors (`Effect/HpDiff`), apart from its attack.
//!
//! ```text
//! change = points + share × maximum HP, damage divided among the targets when split
//! ```
//!
//! A loss comes after the damage of the attack. Attack, defence, criticals, levels and
//! everything that raises or lowers damage leave it alone, and so does a block; only a Shield
//! Wall keeps it off. Shields absorb it, invincibility spares the HP, and it can kill.

use tera_datacenter::{AreaHpChange, SkillArea};

/// The most targets that divide a split loss; more of them take it whole.
const MOST_SPLIT: usize = 32;

/// What the areas of one strike change on one target.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FixedChange {
    points: f64,
    share: f64,
}

impl FixedChange {
    /// Adds up the `areas` that reach a target, one of each targeting: the first. `targets` is
    /// how many the strike reaches.
    pub fn of<'a>(areas: impl IntoIterator<Item = &'a SkillArea>, targets: usize) -> Self {
        let mut seen = Vec::new();
        let mut sum = Self::default();
        for change in areas.into_iter().filter_map(|area| area.hp_change) {
            if !seen.contains(&change.targeting) {
                seen.push(change.targeting);
                sum.add(change, targets);
            }
        }
        sum
    }

    fn add(&mut self, change: AreaHpChange, targets: usize) {
        let part = |value: f64| {
            let split = change.split && value < 0.0 && (1..=MOST_SPLIT).contains(&targets);
            if split { value / targets as f64 } else { value }
        };
        self.points += part(change.points);
        self.share += part(change.share);
    }

    /// The change for a target with `max_hp`, before it is cut to whole points: negative for a
    /// loss.
    pub fn exact(self, max_hp: i64) -> f64 {
        self.points + self.share * max_hp as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(points: f64, share: f64, split: bool, targeting: u32) -> SkillArea {
        SkillArea {
            hp_change: Some(AreaHpChange {
                points,
                share,
                split,
                targeting,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn points_and_shares_add_up_once_per_targeting() {
        let amount =
            |areas: &[SkillArea], targets| FixedChange::of(areas, targets).exact(200_000) as i64;
        assert_eq!(amount(&[area(-15_000.0, 0.0, false, 0)], 1), -15_000);
        assert_eq!(amount(&[area(0.0, -0.3, false, 0)], 5), -60_000);
        assert_eq!(amount(&[area(0.0, 0.02, false, 0)], 1), 4_000);
        // Two areas of one targeting strike once, those of two targetings each.
        let same = [area(-100.0, 0.0, false, 0), area(-900.0, 0.0, false, 0)];
        assert_eq!(amount(&same, 1), -100);
        let two = [area(-100.0, 0.0, false, 0), area(0.0, -0.5, false, 1)];
        assert_eq!(amount(&two, 1), -100_100);
        // Less than a point is nothing.
        assert_eq!(amount(&[area(-0.8, 0.0, false, 0)], 1), 0);
        assert_eq!(
            FixedChange::of(&[SkillArea::default()], 1),
            FixedChange::default()
        );
    }

    #[test]
    fn a_split_loss_is_divided_among_at_most_32_targets() {
        let each = |value, targets| {
            FixedChange::of(&[area(value, 0.0, true, 0)], targets).exact(1_000) as i64
        };
        assert_eq!(
            [1, 5, 32, 33].map(|n| each(-3_200.0, n)),
            [-3_200, -640, -100, -3_200]
        );
        assert_eq!(each(3_200.0, 5), 3_200, "healing is not");
    }
}
