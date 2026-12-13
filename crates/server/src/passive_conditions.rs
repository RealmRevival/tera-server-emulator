// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities that scale damage only under a condition (`Passive@condition`).
//!
//! The historical server resolves the passivities whose condition holds and adds their shares
//! (`value − 1`) per kind: damage dealt (152) and skill power (161) on attack, damage taken
//! (102) when hit. Each kind then scales the damage once. Conditions the emulator cannot
//! judge yet (reaction states, enraged or aggro-holding monsters) never hold.

use tera_datacenter::{ConditionalPassive, NpcSize};

use crate::damage::Direction;

/// What an attack knows when it lands.
#[derive(Clone, Copy, Debug)]
pub struct Attack<'a> {
    pub categories: &'a [i32],
    /// Side of the target the attacker stands on.
    pub direction: Direction,
    /// `None` for a player target.
    pub target_size: Option<NpcSize>,
    pub target_hp: f64,
    pub own_hp: f64,
    pub target_enraged: bool,
    pub target_has_aggro_on_self: bool,
    pub target_in_reaction: bool,
}

/// What a hit on a player knows.
#[derive(Clone, Copy, Debug)]
pub struct Defence {
    /// Side of the player the attacker stands on.
    pub direction: Direction,
    /// `None` for a player attacker.
    pub attacker_size: Option<NpcSize>,
    pub own_hp: f64,
    pub attacker_enraged: bool,
    pub attacker_has_aggro_on_self: bool,
    pub self_in_reaction: bool,
}

/// Multiplier of the attacker's damage: `(1 + Σ damage dealt) × (1 + Σ skill power)`.
pub fn outgoing(passives: &[ConditionalPassive], attack: &Attack) -> f64 {
    let share = |kind| {
        passives
            .iter()
            .filter(|p| p.kind == kind && attack_holds(p, attack))
            .map(|p| f64::from(p.value) - 1.0)
            .sum::<f64>()
    };
    ((1.0 + share(152)) * (1.0 + share(161))).max(0.0)
}

/// Flat critical power added by conditional passivities (type 167, e.g. Focused/Bitter/Savage).
pub fn crit_power_bonus(passives: &[ConditionalPassive], attack: &Attack) -> f64 {
    passives
        .iter()
        .filter(|p| p.kind == 167 && attack_holds(p, attack))
        .map(|p| f64::from(p.value))
        .sum()
}

/// Multiplier of the damage a player takes: `1 + Σ damage taken`.
pub fn incoming(passives: &[ConditionalPassive], defence: &Defence) -> f64 {
    let share: f64 = passives
        .iter()
        .filter(|p| p.kind == 102 && defence_holds(p, defence))
        .map(|p| f64::from(p.value) - 1.0)
        .sum();
    (1.0 + share).max(0.0)
}

fn side(value: f32, direction: Direction) -> bool {
    match value as i32 {
        1 => direction == Direction::Front,
        2 => direction == Direction::Back,
        3 => direction == Direction::Side,
        _ => false,
    }
}

fn size_matches(passive: &ConditionalPassive, size: Option<NpcSize>) -> bool {
    passive.mob_size.is_none_or(|wanted| size == Some(wanted))
}

fn attack_holds(passive: &ConditionalPassive, attack: &Attack) -> bool {
    let value = f64::from(passive.condition_value);
    passive
        .skill_category
        .is_none_or(|category| category == 0 || attack.categories.contains(&category))
        && size_matches(passive, attack.target_size)
        && match passive.condition {
            21 => attack.target_in_reaction,
            24 => side(passive.condition_value, attack.direction),
            25 => true,
            26 => attack.target_enraged,
            27 => attack.target_hp < value,
            28 => attack.own_hp <= value,
            29 => attack.target_has_aggro_on_self,
            34 => attack.target_hp >= value,
            35 => attack.own_hp >= value,
            _ => false,
        }
}

fn defence_holds(passive: &ConditionalPassive, defence: &Defence) -> bool {
    let value = f64::from(passive.condition_value);
    passive.skill_category.is_none_or(|category| category == 0)
        && size_matches(passive, defence.attacker_size)
        && match passive.condition {
            9 => defence.attacker_enraged,
            10 => defence.attacker_has_aggro_on_self,
            11 => defence.self_in_reaction,
            14 => side(passive.condition_value, defence.direction),
            15 => true,
            17 => defence.own_hp <= value,
            19 => defence.own_hp >= value,
            _ => false,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passive(kind: u16, value: f32, condition: i32, condition_value: f32) -> ConditionalPassive {
        ConditionalPassive {
            kind,
            value,
            condition,
            condition_value,
            mob_size: None,
            skill_category: None,
        }
    }

    const ATTACK: Attack<'static> = Attack {
        categories: &[1004],
        direction: Direction::Back,
        target_size: Some(NpcSize::Medium),
        target_hp: 0.25,
        own_hp: 1.0,
        target_enraged: false,
        target_has_aggro_on_self: false,
        target_in_reaction: false,
    };

    #[test]
    fn shares_add_up_per_kind_and_kinds_multiply() {
        let passives = [
            passive(152, 1.05, 25, 3.0),
            passive(152, 1.05, 24, 2.0),
            passive(161, 1.2, 25, 0.0),
            // Front-only and low-own-HP bonuses do not hold.
            passive(152, 1.5, 24, 1.0),
            passive(152, 1.5, 28, 0.5),
        ];
        let multiplier = outgoing(&passives, &ATTACK);
        assert!((multiplier - 1.1 * 1.2).abs() < 1e-6);
    }

    #[test]
    fn categories_sizes_and_target_health_filter_bonuses() {
        let mut skill = passive(161, 1.3, 25, 0.0);
        skill.skill_category = Some(2001);
        let mut large = passive(152, 1.3, 25, 3.0);
        large.mob_size = Some(NpcSize::Large);
        let execute = passive(152, 1.1, 27, 0.3);
        let multiplier = outgoing(&[skill, large, execute], &ATTACK);
        assert!((multiplier - 1.1).abs() < 1e-6);
    }

    #[test]
    fn damage_taken_follows_the_hit_side_and_own_health() {
        let passives = [
            passive(102, 0.97, 14, 1.0),
            passive(102, 0.9, 15, 3.0),
            passive(102, 0.8, 17, 0.5),
        ];
        let front = Defence {
            direction: Direction::Front,
            attacker_size: Some(NpcSize::Medium),
            own_hp: 0.9,
            attacker_enraged: false,
            attacker_has_aggro_on_self: false,
            self_in_reaction: false,
        };
        assert!((incoming(&passives, &front) - 0.87).abs() < 1e-6);
        let low_from_behind = Defence {
            direction: Direction::Back,
            own_hp: 0.4,
            ..front
        };
        assert!((incoming(&passives, &low_from_behind) - 0.7).abs() < 1e-6);
    }

    #[test]
    fn enraged_aggro_and_reaction_conditions_and_crit_power_crystals_hold() {
        let passives = [
            passive(167, 1.35, 26, 4.0),
            passive(152, 1.07, 21, 0.0),
            passive(152, 1.1, 29, 6.0),
            passive(102, 0.9, 9, 4.0),
            passive(102, 0.95, 10, 0.0),
            passive(102, 0.85, 11, 2.0),
        ];
        assert!((crit_power_bonus(&passives, &ATTACK)).abs() < 1e-6);
        let active = Attack {
            target_enraged: true,
            target_has_aggro_on_self: true,
            target_in_reaction: true,
            ..ATTACK
        };
        assert!((crit_power_bonus(&passives, &active) - 1.35).abs() < 1e-6);
        assert!((outgoing(&passives, &active) - 1.17).abs() < 1e-6);

        let def = Defence {
            direction: Direction::Front,
            attacker_size: Some(NpcSize::Large),
            own_hp: 1.0,
            attacker_enraged: true,
            attacker_has_aggro_on_self: true,
            self_in_reaction: true,
        };
        assert!((incoming(&passives, &def) - 0.7).abs() < 1e-6);
    }
}
