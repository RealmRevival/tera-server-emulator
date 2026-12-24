// SPDX-License-Identifier: AGPL-3.0-only
//! How much HP a skill restores.
//!
//! ```text
//! power  = heal power × (1 + Σ 169) + magical attack × crit power × magical share of the class
//! factor = 1 + power × share of the class
//! heal   = points × factor × (1 + Σ 165 + Σ 110) × healing received
//! heal   = heal × 1.5 on a critical heal
//! ```
//!
//! Only Priests and Mystics have shares above zero (`HealAdjust` and `MagicalHealAdjust` of the
//! client): everybody else heals the points a skill names, and so does every common skill.

use tera_assets::constant;

/// What a healer brings to every heal of one skill.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Healer {
    /// Heal power from passivities and abnormalities (type 168), with its multiplier (169).
    pub heal_power: f64,
    pub magical_attack: f64,
    /// Critical factor, with that of the class.
    pub critical_factor: f64,
    /// Multiplier of the magical attack on a critical heal.
    pub critical_power: f64,
    /// Shares of the class in its heal power and its magical attack.
    pub shares: (f64, f64),
    /// Added to the healing: passivity 165 of the healer and 110 of the healed.
    pub bonus: f64,
    /// Multiplier of all it heals, by food (effect 164).
    pub given: f64,
}

impl Healer {
    fn factor(&self, critical: bool) -> f64 {
        let (share, magical) = self.shares;
        let critical = if critical {
            self.critical_power.max(1.0)
        } else {
            1.0
        };
        let grown = 1.0 + (self.heal_power + self.magical_attack * critical * magical) * share;
        grown * self.given
    }

    /// What the healer makes of the points an abnormality of its skill restores each time,
    /// without `bonus`.
    pub fn over_time(&self) -> f64 {
        self.factor(false)
    }

    /// Chance of a critical heal for a targeting with `rate`. The target has no part in it.
    pub fn critical_chance(&self, rate: f64, (added, scale): (f64, f64)) -> f64 {
        let ratio = self.critical_factor / constant("critical_heal_resist");
        (ratio * rate * constant("critical_heal_chance") + added) * scale
    }

    /// HP a heal of `points` restores to somebody who receives `received` times as much.
    pub fn heal(&self, points: f64, critical: bool, received: f64) -> i64 {
        let healed = (points * self.factor(critical) * (1.0 + self.bonus) * received).trunc();
        let healed = if critical {
            healed * constant("critical_heal_power")
        } else {
            healed
        };
        healed.max(0.0) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn priest() -> Healer {
        Healer {
            heal_power: 1_000.0,
            magical_attack: 20_000.0,
            critical_factor: 100.0,
            critical_power: 2.0,
            shares: tera_assets::heal_shares(6),
            bonus: 0.0,
            given: 1.0,
        }
    }

    #[test]
    fn a_heal_grows_with_heal_power_and_magical_attack() {
        // Healing Circle VII: 4,478.625 × (1 + (1,000 + 20,000 × 0.03) × 0.001).
        assert_eq!(priest().heal(4_478.625, false, 1.0), 11_644);
        // Only the magical attack takes the critical power: 14,331 (cut), then 1.5 of it.
        assert_eq!(priest().heal(4_478.625, true, 1.0), 21_496);
        // 28000 adds a fifth; a wound halves what is received.
        let trained = Healer {
            bonus: 0.2,
            ..priest()
        };
        assert_eq!(trained.heal(1_000.0, false, 1.0), 3_120);
        assert_eq!(trained.heal(1_000.0, false, 0.5), 1_560);
        // Fish Soup adds 9% to all of it, over time too.
        let fed = Healer {
            given: 1.09,
            ..trained
        };
        assert_eq!(fed.heal(1_000.0, false, 1.0), 3_400);
        assert!((fed.over_time() - 2.6 * 1.09).abs() < 1e-9);
    }

    #[test]
    fn other_classes_heal_the_points_alone() {
        let slayer = Healer {
            shares: tera_assets::heal_shares(2),
            ..priest()
        };
        assert_eq!(slayer.heal(35_000.0, false, 1.0), 35_000);
        assert_eq!(slayer.heal(35_000.0, true, 1.0), 52_500);
        assert_eq!(tera_assets::heal_shares(7), tera_assets::heal_shares(6));
    }

    #[test]
    fn a_critical_heal_ignores_who_is_healed() {
        let close = |chance: f64, wanted: f64| assert!((chance - wanted).abs() < 1e-9, "{chance}");
        close(priest().critical_chance(1.0, (0.0, 1.0)), 0.2);
        close(priest().critical_chance(0.5, (0.05, 1.2)), 0.18);
    }
}
