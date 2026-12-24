// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities that scale damage only under a condition (`Passive@condition`).
//!
//! Resolves the passivities whose condition holds and adds up their shares (`value − 1`).
//! Damage dealt (152, and 178 against targets in the air) and damage taken (102) form one sum,
//! skill power (161) another; critical
//! chance (155, 179, and 105 of the struck player) and critical power (167 less 111) go into the
//! critical roll. Conditions the
//! emulator cannot judge yet (such as abnormalities on the target) never hold.

use tera_assets::constant;
use tera_datacenter::{ConditionalPassive, HitCondition, NpcSize, RuntimeCatalog};

use crate::{
    damage::{Attacker, Defender, Direction, Roll},
    game::landing::Shift,
};

/// What an attack knows when it lands.
#[derive(Clone, Copy, Debug)]
pub struct Attack<'a> {
    pub categories: &'a [i32],
    /// Side of the target the attacker stands on.
    pub direction: Direction,
    /// `None` for a player target.
    pub target_size: Option<NpcSize>,
    /// 0 for a player target and for monsters of no species.
    pub target_species: i32,
    pub target_hp: f64,
    pub own_hp: f64,
    pub target_enraged: bool,
    pub target_has_aggro_on_self: bool,
    pub target_in_reaction: bool,
    /// The reaction is a knockdown.
    pub target_down: bool,
    pub target_airborne: bool,
    /// The hit is critical; `false` until that is known.
    pub critical: bool,
    /// The strike comes out of the weak side the attacker sees on its target.
    pub weak_side: bool,
}

impl<'a> Attack<'a> {
    /// A hit of a skill with `categories` of which nothing else is known.
    pub fn of(categories: &'a [i32]) -> Self {
        Self {
            categories,
            direction: Direction::Front,
            target_size: None,
            target_species: 0,
            target_hp: 1.0,
            own_hp: 1.0,
            target_enraged: false,
            target_has_aggro_on_self: false,
            target_in_reaction: false,
            target_down: false,
            target_airborne: false,
            critical: false,
            weak_side: false,
        }
    }
}

/// The abnormalities on both sides of a hit when it strikes.
#[derive(Clone, Copy)]
pub struct Held<'a> {
    /// Without it no kind is known.
    pub catalog: Option<&'a RuntimeCatalog>,
    /// Of who is struck.
    pub target: &'a [u32],
    pub attacker: &'a [u32],
}

impl Held<'_> {
    /// Whether a condition that asks for an abnormality or one of a kind holds; `None` for the
    /// other conditions.
    pub fn meets(&self, condition: i32, value: f64) -> Option<bool> {
        let named = |held: &[u32]| held.contains(&(value as u32));
        let of_kind = |held: &[u32]| {
            let kind = |&id: &u32| self.catalog.map(|catalog| catalog.abnormality_kind(id));
            held.iter().any(|id| kind(id) == Some(value as i32))
        };
        Some(match condition {
            12 | 22 => named(self.target),
            13 | 23 => of_kind(self.target),
            37 => named(self.attacker),
            36 => {
                let mut held = self.target.iter();
                held.any(|&id| tera_assets::abnormality_in_categories(id, &[value as i32]))
            }
            38 => of_kind(self.attacker),
            _ => return None,
        })
    }

    /// `passives` without those whose abnormality is missing. The others count as unconditional.
    pub fn sift(&self, passives: Vec<ConditionalPassive>) -> Vec<ConditionalPassive> {
        let sifted = passives.into_iter().filter_map(|mut passive| {
            match self.meets(passive.condition, passive.condition_value) {
                Some(true) => passive.condition = 25,
                Some(false) => return None,
                None => {}
            }
            Some(passive)
        });
        sifted.collect()
    }
}

/// A hit that landed, for what answers it.
#[derive(Clone, Debug)]
pub struct LandedHit<'a> {
    pub attack: Attack<'a>,
    /// The abnormalities its target had before it.
    pub target_held: Vec<u32>,
    pub killed: bool,
}

impl LandedHit<'_> {
    /// Whether a passivity of the attacker, who has the abnormalities `own`, answers it.
    pub fn meets(&self, catalog: &RuntimeCatalog, when: &HitCondition, own: &[u32]) -> bool {
        let held = Held {
            catalog: Some(catalog),
            target: &self.target_held,
            attacker: own,
        };
        let size = self.attack.target_size;
        when.target.is_none_or(|wanted| wanted.includes(size))
            && (!when.kill || self.killed)
            && held
                .meets(when.condition, when.value)
                .unwrap_or_else(|| hit_holds(when.condition, when.value, &self.attack))
    }
}

/// What a hit on a player knows.
#[derive(Clone, Copy, Debug)]
pub struct Defence {
    /// Side of the player the attacker stands on.
    pub direction: Direction,
    /// `None` for a player attacker.
    pub attacker_size: Option<NpcSize>,
    pub attacker_species: i32,
    pub own_hp: f64,
    pub attacker_enraged: bool,
    pub attacker_has_aggro_on_self: bool,
    pub self_in_reaction: bool,
    /// The reaction is a knockdown.
    pub self_down: bool,
    /// The hit is critical.
    pub critical: bool,
}

fn shares<'a>(held: impl Iterator<Item = &'a ConditionalPassive>) -> f64 {
    held.map(|p| f64::from(p.value) - 1.0).sum()
}

/// The passivities that work against one struck target: those with a chance each roll for it.
pub fn rolled(passives: &[ConditionalPassive], roll: &mut impl Roll) -> Vec<ConditionalPassive> {
    let works = |passive: &&ConditionalPassive| {
        passive.prob >= 1.0 || roll.unit() < f64::from(passive.prob)
    };
    passives.iter().filter(works).copied().collect()
}

/// Multiplier of the attacker's damage: `(1 + Σ damage dealt + taken) × (1 + Σ skill power)`.
/// `taken` is the struck player's [`taken_share`]; both sides feed one sum.
pub fn outgoing(passives: &[ConditionalPassive], attack: &Attack, taken: f64) -> f64 {
    let share = |kind| {
        shares(
            passives
                .iter()
                .filter(|p| p.kind == kind && attack_holds(p, attack)),
        )
    };
    // 178 is the same against a target in the air.
    let airborne = if attack.target_airborne {
        share(178)
    } else {
        0.0
    };
    (1.0 + share(152) + airborne + taken).max(0.0) * (1.0 + share(161)).max(0.0)
}

/// What the attacker is stronger by against the species of the target.
pub fn against_species(passives: &[ConditionalPassive], attack: &Attack, attacker: &mut Attacker) {
    let more = |kind| {
        flat(passives, |p| {
            p.kind == kind && p.species > 0 && attack_holds(p, attack)
        })
    };
    attacker.physical_attack += more(1101);
    attacker.magical_attack += more(1102);
    attacker.physical_critical_power += more(1005);
    attacker.magical_critical_power += more(1006);
}

/// What the struck player is harder by against the species of the attacker.
pub fn guard_against_species(
    passives: &[ConditionalPassive],
    defence: &Defence,
    defender: &mut Defender,
) {
    let more = |kind| flat(passives, |p| p.kind == kind && defence_holds(p, defence));
    defender.physical_defence += more(116);
    defender.magical_defence += more(117);
}

fn flat(passives: &[ConditionalPassive], works: impl Fn(&ConditionalPassive) -> bool) -> f64 {
    let held = passives.iter().filter(|passive| works(passive));
    held.map(|passive| f64::from(passive.value)).sum()
}

/// Attack that EP perks add to a hit (181), as a share of [`tera_assets::ep_attack`].
pub fn ep_attack(passives: &[ConditionalPassive], attack: &Attack) -> f64 {
    let held = passives
        .iter()
        .filter(|p| p.kind == 181 && attack_holds(p, attack));
    held.map(|p| f64::from(p.value)).sum()
}

/// Critical power added by passivities (type 167): a value of 1.2 adds 0.2 of the attacker's
/// class critical power, which reads "+0.4" in the client.
pub fn crit_power_bonus(
    passives: &[ConditionalPassive],
    attack: &Attack,
    class_critical_power: f64,
) -> f64 {
    let share = shares(
        passives
            .iter()
            .filter(|p| p.kind == 167 && attack_holds(p, attack)),
    );
    class_critical_power * share
}

/// Critical chance from passivities (types 155 and 179, the latter against airborne targets).
pub fn critical_chance(
    passives: &[ConditionalPassive],
    attack: &Attack,
) -> crate::damage::CriticalPassives {
    let held = |method| {
        passives.iter().filter(move |p| {
            p.method == method
                && (p.kind == 155 || (p.kind == 179 && attack.target_airborne))
                && attack_holds(p, attack)
        })
    };
    crate::damage::CriticalPassives {
        bonus: held(2).map(|p| f64::from(p.value)).sum(),
        scale: (1.0 + shares(held(3))).max(0.0),
    }
}

/// What the struck player's passivities (105) do to the critical chance of a hit. It shares the
/// sums of the attacker's.
pub fn critical_chance_taken(
    passives: &[ConditionalPassive],
    defence: &Defence,
) -> crate::damage::CriticalPassives {
    let held = |method| {
        passives
            .iter()
            .filter(move |p| p.kind == 105 && p.method == method && defence_holds(p, defence))
    };
    crate::damage::CriticalPassives {
        bonus: held(2).map(|p| f64::from(p.value)).sum(),
        scale: (1.0 + shares(held(3))).max(0.0),
    }
}

/// Critical power the struck player's passivities (111) take from an attacker whose own is
/// `critical_power`: a value of 0.07 takes 7% of it.
pub fn crit_power_taken(
    passives: &[ConditionalPassive],
    defence: &Defence,
    critical_power: f64,
) -> f64 {
    // It only matters for a hit that is critical.
    let defence = Defence {
        critical: true,
        ..*defence
    };
    critical_power
        * passives
            .iter()
            .filter(|p| p.kind == 111 && defence_holds(p, &defence))
            .map(|p| f64::from(p.value))
            .sum::<f64>()
}

/// What the attacker's passivities of `kind` (153: reactions, 154: abnormalities) change about a
/// chance.
pub fn attack_shift(passives: &[ConditionalPassive], kind: u16, attack: &Attack) -> Shift {
    let held = |method| {
        passives
            .iter()
            .filter(move |p| p.kind == kind && p.method == method && attack_holds(p, attack))
    };
    Shift {
        flat: held(2).map(|p| f64::from(p.value)).sum(),
        share: shares(held(3)),
    }
}

/// What the struck player's passivities (103) change about the chance of a reaction to a skill
/// with `categories`.
pub fn reaction_shift(
    passives: &[ConditionalPassive],
    defence: &Defence,
    categories: &[i32],
) -> Shift {
    let held = |method| {
        passives.iter().filter(move |p| {
            let any = ConditionalPassive {
                skill_category: None,
                ..**p
            };
            p.kind == 103
                && p.method == method
                && p.skill_category
                    .is_none_or(|category| category == 0 || categories.contains(&category))
                && defence_holds(&any, defence)
        })
    };
    Shift {
        flat: held(2).map(|p| f64::from(p.value)).sum(),
        share: shares(held(3)),
    }
}

/// Sum of the shares passivities add to the damage a player takes (type 102).
pub fn taken_share(passives: &[ConditionalPassive], defence: &Defence) -> f64 {
    shares(
        passives
            .iter()
            .filter(|p| p.kind == 102 && defence_holds(p, defence)),
    )
}

/// Damage multiplier between players from their PvP attack (176) and defence (113) points.
///
/// Attack points gain less the more there are, up to eight times the damage; defence points
/// follow an S-curve around 1 that ends at 0 and 5 times. `extra` are the attack and defence
/// points of abnormalities, which join those of passivities.
pub fn pvp(
    attacker: &[ConditionalPassive],
    attack: &Attack,
    defender: &[ConditionalPassive],
    defence: &Defence,
    extra: [f64; 2],
) -> f64 {
    let points = attacker
        .iter()
        .filter(|p| p.kind == 176 && attack_holds(p, attack))
        .map(|p| f64::from(p.value))
        .sum::<f64>();
    let points = (points + extra[0]).max(0.0);
    let guard = defender
        .iter()
        .filter(|p| p.kind == 113 && defence_holds(p, defence))
        .map(|p| f64::from(p.value))
        .sum::<f64>();
    let guard = (guard + extra[1]).trunc();
    let bound = constant("pvp_defence_bound");
    let guard = guard.clamp(-bound, bound);
    let share = points / constant("pvp_attack_points");
    let limit = constant("pvp_defence_limit");
    let gain = 1.0 + constant("pvp_attack_gain") * share / (1.0 + share);
    gain * limit / (1.0 + (limit - 1.0) * (constant("pvp_defence_slope") * guard).exp())
}

/// Multiplier of the damage a player takes from a monster.
pub fn incoming(passives: &[ConditionalPassive], defence: &Defence) -> f64 {
    (1.0 + taken_share(passives, defence)).max(0.0)
}

/// Direction conditions: `1` holds for every hit that is not from behind, `2` for hits from
/// behind and `10` for those from behind or the side.
fn side(value: f64, direction: Direction) -> bool {
    match value as i32 {
        1 => direction != Direction::Back,
        2 => direction == Direction::Back,
        10 => direction != Direction::Front,
        _ => false,
    }
}

fn size_matches(passive: &ConditionalPassive, size: Option<NpcSize>) -> bool {
    passive.mob_size.is_none_or(|wanted| wanted.includes(size))
}

fn attack_holds(passive: &ConditionalPassive, attack: &Attack) -> bool {
    [passive.skill_category, passive.also_category]
        .into_iter()
        .flatten()
        .all(|category| category == 0 || attack.categories.contains(&category))
        && size_matches(passive, attack.target_size)
        && [0, attack.target_species].contains(&passive.species)
        && hit_holds(passive.condition, passive.condition_value, attack)
}

/// Whether somebody is in the reaction `value` names: 1 a stagger, 2 a knockdown, else any.
fn reaction_holds(value: f64, reacting: bool, down: bool) -> bool {
    match value as i32 {
        1 => reacting && !down,
        2 => down,
        _ => reacting,
    }
}

/// Whether a condition holds that asks for nothing but the hit itself.
fn hit_holds(condition: i32, value: f64, attack: &Attack) -> bool {
    // 4: enraged, 5: not enraged.
    let wants_enraged = value != 5.0;
    match condition {
        21 => reaction_holds(value, attack.target_in_reaction, attack.target_down),
        24 => side(value, attack.direction),
        25 => true,
        26 => attack.target_enraged == wants_enraged,
        27 => attack.target_hp <= value,
        28 => attack.own_hp <= value,
        // 6: the target is after the attacker, 7: it is not.
        29 => attack.target_has_aggro_on_self == (value != 7.0),
        // 9: the target is down, 11: any critical hit, else by its side.
        33 => {
            attack.critical
                && match value as i32 {
                    9 => attack.target_down,
                    11 => true,
                    _ => side(value, attack.direction),
                }
        }
        34 => attack.target_hp >= value,
        35 => attack.own_hp >= value,
        40 => attack.weak_side,
        _ => false,
    }
}

fn defence_holds(passive: &ConditionalPassive, defence: &Defence) -> bool {
    passive.skill_category.is_none_or(|category| category == 0)
        && size_matches(passive, defence.attacker_size)
        && [0, defence.attacker_species].contains(&passive.species)
        && struck_holds(passive.condition, passive.condition_value, defence)
}

/// Whether a condition of somebody who is struck holds.
pub fn struck_holds(condition: i32, value: f64, defence: &Defence) -> bool {
    let wants_enraged = value != 5.0;
    match condition {
        9 => defence.attacker_enraged == wants_enraged,
        10 => defence.attacker_has_aggro_on_self,
        11 => reaction_holds(value, defence.self_in_reaction, defence.self_down),
        14 => side(value, defence.direction),
        15 => true,
        17 => defence.own_hp <= value,
        18 => defence.critical,
        19 => defence.own_hp >= value,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_datacenter::PassiveTarget;

    fn passive(kind: u16, value: f32, condition: i32, condition_value: f64) -> ConditionalPassive {
        ConditionalPassive {
            kind,
            method: 3,
            value,
            condition,
            condition_value,
            mob_size: None,
            species: 0,
            skill_category: None,
            also_category: None,
            prob: 1.0,
        }
    }

    #[test]
    fn passivities_with_a_chance_roll_for_each_target() {
        let lucky = ConditionalPassive {
            prob: 0.15,
            ..passive(161, 2.0, 25, 0.0)
        };
        let both = [passive(152, 1.1, 25, 0.0), lucky];
        let mut roll = crate::damage::SplitMix(7);
        let mut worked = 0;
        for _ in 0..20_000 {
            let held = rolled(&both, &mut roll);
            assert_eq!(held[0], both[0], "a certain one always works");
            worked += held.len() - 1;
        }
        assert!((2_800..3_200).contains(&worked), "{worked}");
    }

    const ATTACK: Attack<'static> = Attack {
        categories: &[1004],
        direction: Direction::Back,
        target_size: Some(NpcSize::Medium),
        target_species: 0,
        target_hp: 0.25,
        own_hp: 1.0,
        target_enraged: false,
        target_has_aggro_on_self: false,
        target_in_reaction: false,
        target_down: false,
        target_airborne: false,
        critical: false,
        weak_side: false,
    };

    #[test]
    fn some_bonuses_work_against_one_species_alone() {
        let of = |kind, value, condition| ConditionalPassive {
            method: 2,
            species: 8,
            ..passive(kind, value, condition, 0.0)
        };
        let held = [of(1101, 100.0, 25), of(1102, 40.0, 25), of(1005, 0.5, 25)];
        let share = ConditionalPassive {
            species: 8,
            ..passive(152, 1.5, 25, 0.0)
        };
        let guards = [of(116, 30.0, 15), of(117, 20.0, 15)];
        for (species, times) in [(8, 1.0), (7, 0.0), (0, 0.0)] {
            let attack = Attack {
                target_species: species,
                ..ATTACK
            };
            let plain = Attacker::player(0, 60, 1, 2, 0);
            let mut strong = plain;
            against_species(&held, &attack, &mut strong);
            assert_eq!(strong.physical_attack, 100.0 * times);
            assert_eq!(strong.magical_attack, 40.0 * times);
            let more = strong.physical_critical_power - plain.physical_critical_power;
            assert_eq!(more, 0.5 * times);
            assert_eq!(outgoing(&[share], &attack, 0.0), 1.0 + 0.5 * times);
            let defence = Defence {
                direction: Direction::Front,
                attacker_size: Some(NpcSize::Medium),
                attacker_species: species,
                own_hp: 1.0,
                attacker_enraged: false,
                attacker_has_aggro_on_self: false,
                self_in_reaction: false,
                self_down: false,
                critical: false,
            };
            let mut hard = Defender::player(0, 60, 10, 0);
            guard_against_species(&guards, &defence, &mut hard);
            let gained = [hard.physical_defence, hard.magical_defence];
            assert_eq!(gained, [30.0 * times, 20.0 * times]);
        }
    }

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
        let multiplier = outgoing(&passives, &ATTACK, 0.0);
        assert!((multiplier - 1.1 * 1.2).abs() < 1e-6);
    }

    #[test]
    fn categories_sizes_and_target_health_filter_bonuses() {
        let mut skill = passive(161, 1.3, 25, 0.0);
        skill.skill_category = Some(2001);
        let mut large = passive(152, 1.3, 25, 3.0);
        large.mob_size = Some(PassiveTarget::Large);
        let execute = passive(152, 1.1, 27, 0.3);
        let multiplier = outgoing(&[skill, large, execute], &ATTACK, 0.0);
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
            attacker_species: 0,
            own_hp: 0.9,
            attacker_enraged: false,
            attacker_has_aggro_on_self: false,
            self_in_reaction: false,
            self_down: false,
            critical: false,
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
        assert!((crit_power_bonus(&passives, &ATTACK, 2.0)).abs() < 1e-6);
        let active = Attack {
            target_enraged: true,
            target_has_aggro_on_self: true,
            target_in_reaction: true,
            ..ATTACK
        };
        assert!((crit_power_bonus(&passives, &active, 2.0) - 0.7).abs() < 1e-6);
        assert!((outgoing(&passives, &active, 0.0) - 1.17).abs() < 1e-6);

        let def = Defence {
            direction: Direction::Front,
            attacker_size: Some(NpcSize::Large),
            attacker_species: 0,
            own_hp: 1.0,
            attacker_enraged: true,
            attacker_has_aggro_on_self: true,
            self_in_reaction: true,
            self_down: true,
            critical: false,
        };
        assert!((incoming(&passives, &def) - 0.7).abs() < 1e-6);
    }

    #[test]
    fn critical_chance_follows_the_client_texts() {
        // "Quadruples the chance to crit" (4) and "doubles" it (2) add up to five times.
        let four = passive(155, 4.0, 25, 3.0);
        let both = [four, passive(155, 2.0, 25, 0.0)];
        assert!((critical_chance(&[four], &ATTACK).scale - 4.0).abs() < 1e-6);
        assert!((critical_chance(&both, &ATTACK).scale - 5.0).abs() < 1e-6);
        // "Increases the chance to crit by 1% when attacking from behind."
        let flat = ConditionalPassive {
            method: 2,
            ..passive(155, 0.01, 24, 2.0)
        };
        assert!((critical_chance(&[flat], &ATTACK).bonus - 0.01).abs() < 1e-6);
        // Type 179 needs an airborne target.
        let air = [passive(179, 3.0, 25, 0.0)];
        assert!((critical_chance(&air, &ATTACK).scale - 1.0).abs() < 1e-6);
        let airborne = Attack {
            target_airborne: true,
            ..ATTACK
        };
        assert!((critical_chance(&air, &airborne).scale - 3.0).abs() < 1e-6);
        // So does 178, which joins the shares of damage.
        let both = [passive(178, 1.1, 25, 0.0), passive(152, 1.2, 25, 0.0)];
        assert!((outgoing(&both, &ATTACK, 0.0) - 1.2).abs() < 1e-6);
        assert!((outgoing(&both, &airborne, 0.0) - 1.3).abs() < 1e-6);
        // Critical power 1.2 reads "by 0.4".
        let power = [passive(167, 1.2, 25, 3.0)];
        assert!((crit_power_bonus(&power, &ATTACK, 2.0) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn the_struck_player_lowers_critical_chance_and_power() {
        let defence = Defence {
            direction: Direction::Front,
            attacker_size: Some(NpcSize::Medium),
            attacker_species: 0,
            own_hp: 0.5,
            attacker_enraged: false,
            attacker_has_aggro_on_self: false,
            self_in_reaction: false,
            self_down: false,
            critical: false,
        };
        let flat = |kind, value, condition| ConditionalPassive {
            method: 2,
            ..passive(kind, value, condition, 0.0)
        };
        let chance = |passives: &[ConditionalPassive], defence: &Defence| {
            let taken = critical_chance_taken(passives, defence);
            (0.2 + taken.bonus) * taken.scale
        };
        // "Increases the chance to resist crits by 1.25%."
        assert!((chance(&[flat(105, -0.0125, 15)], &defence) - 0.1875).abs() < 1e-6);
        // A share that works below 60% HP.
        let below = [passive(105, 0.961, 17, 0.6)];
        assert!((chance(&below, &defence) - 0.1922).abs() < 1e-6);
        let healthy = Defence {
            own_hp: 0.9,
            ..defence
        };
        assert!((chance(&below, &healthy) - 0.2).abs() < 1e-6);
        // "Decreases damage taken from crits": 0.07 of the attacker's critical power, whether
        // the row names every hit (15) or critical ones (18).
        for condition in [15, 18] {
            let taken = crit_power_taken(&[flat(111, 0.07, condition)], &defence, 2.0);
            assert!((2.0 - taken - 1.86).abs() < 1e-6);
        }
        // PvP gear counts against players only.
        let mut against_players = flat(111, 0.2, 15);
        against_players.mob_size = Some(PassiveTarget::Player);
        assert_eq!(crit_power_taken(&[against_players], &defence, 2.0), 0.0);
    }

    #[test]
    fn pvp_points_scale_damage_between_players() {
        let points = |kind, value| {
            let mut points = passive(kind, value, if kind == 176 { 25 } else { 15 }, 3.0);
            points.method = 2;
            points.mob_size = Some(PassiveTarget::Player);
            points
        };
        let attack = Attack {
            target_size: None,
            target_species: 0,
            ..ATTACK
        };
        let defence = Defence {
            direction: Direction::Front,
            attacker_size: None,
            attacker_species: 0,
            own_hp: 1.0,
            attacker_enraged: false,
            attacker_has_aggro_on_self: false,
            self_in_reaction: false,
            self_down: false,
            critical: false,
        };
        let scale = |a: f32, d: f32| {
            10_000.0
                * pvp(
                    &[points(176, a)],
                    &attack,
                    &[points(113, d)],
                    &defence,
                    [0.0; 2],
                )
        };
        assert!((scale(50.0, 10.0) - 12_295.67).abs() < 0.05);
        assert!((scale(5.0, 0.0) - 10_290.46).abs() < 0.05);
        assert!((scale(0.0, 6.0) - 9_762.16).abs() < 0.05);
        assert!((scale(0.0, 0.0) - 10_000.0).abs() < 1e-6);
        // Monsters are not players: the points do nothing against them.
        assert_eq!(
            pvp(&[points(176, 50.0)], &ATTACK, &[], &defence, [0.0; 2]),
            1.0
        );
        // Points of abnormalities count like those of passivities.
        let both = pvp(&[], &attack, &[], &defence, [10.0, 20.0]);
        assert_eq!(10_000.0 * both, scale(10.0, 20.0));
    }

    #[test]
    fn damage_dealt_and_taken_share_one_sum() {
        let dealt = [passive(152, 1.1, 25, 0.0)];
        assert!((outgoing(&dealt, &ATTACK, -0.1) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn targets_directions_and_negated_conditions() {
        let on = |target| {
            let mut limited = passive(152, 1.5, 25, 0.0);
            limited.mob_size = Some(target);
            limited
        };
        let player = Attack {
            target_size: None,
            target_species: 0,
            ..ATTACK
        };
        for size in [NpcSize::Small, NpcSize::Medium, NpcSize::Large] {
            let monster = Attack {
                target_size: Some(size),
                target_species: 0,
                ..ATTACK
            };
            assert!(attack_holds(&on(PassiveTarget::Monster), &monster));
            assert!(!attack_holds(&on(PassiveTarget::Player), &monster));
        }
        assert!(!attack_holds(&on(PassiveTarget::Monster), &player));
        assert!(attack_holds(&on(PassiveTarget::Player), &player));

        for (value, front, flank, back) in [
            (1.0, true, true, false),
            (2.0, false, false, true),
            (10.0, false, true, true),
        ] {
            assert_eq!(side(value, Direction::Front), front);
            assert_eq!(side(value, Direction::Side), flank);
            assert_eq!(side(value, Direction::Back), back);
        }
        // Neither enraged nor after the attacker: the negated conditions hold.
        assert!(attack_holds(&passive(152, 1.1, 26, 5.0), &ATTACK));
        assert!(!attack_holds(&passive(152, 1.1, 26, 4.0), &ATTACK));
        assert!(attack_holds(&passive(152, 1.1, 29, 7.0), &ATTACK));
        assert!(!attack_holds(&passive(152, 1.1, 29, 6.0), &ATTACK));
    }

    #[test]
    fn a_passivity_answers_the_hits_its_condition_names() {
        let catalog = RuntimeCatalog::default();
        let plain = LandedHit {
            attack: Attack::of(&[]),
            target_held: vec![89_011_301],
            killed: false,
        };
        let answers = |hit: &LandedHit, condition, value| {
            let when = HitCondition {
                condition,
                value,
                target: None,
                kill: false,
            };
            hit.meets(&catalog, &when, &[7])
        };
        assert!(answers(&plain, 25, 0.0));
        // Neighbours among large IDs are told apart.
        assert!(answers(&plain, 22, 89_011_301.0) && !answers(&plain, 22, 89_011_302.0));
        assert!(answers(&plain, 37, 7.0) && !answers(&plain, 37, 89_011_301.0));
        assert!(!answers(&plain, 23, 5.0) && !answers(&plain, 38, 5.0));
        // Critical hits: any, from behind, not from behind, on somebody down.
        assert!(!answers(&plain, 33, 11.0));
        let mut critical = plain.clone();
        critical.attack.critical = true;
        let held = [11.0, 2.0, 1.0, 9.0].map(|value| answers(&critical, 33, value));
        assert_eq!(held, [true, false, true, false]);
        critical.attack.direction = Direction::Back;
        critical.attack.target_in_reaction = true;
        critical.attack.target_down = true;
        let held = [11.0, 2.0, 1.0, 9.0].map(|value| answers(&critical, 33, value));
        assert_eq!(held, [true, true, false, true]);
        // Any reaction, a stagger, a knockdown.
        let held = [0.0, 1.0, 2.0].map(|value| answers(&critical, 21, value));
        assert_eq!(held, [true, false, true]);

        let kill = HitCondition {
            condition: 25,
            value: 0.0,
            target: Some(PassiveTarget::Player),
            kill: true,
        };
        assert!(!plain.meets(&catalog, &kill, &[]));
        let mut last = LandedHit {
            killed: true,
            ..plain
        };
        assert!(last.meets(&catalog, &kill, &[]));
        last.attack.target_size = Some(NpcSize::Large);
        assert!(!last.meets(&catalog, &kill, &[]), "no player");
    }

    #[test]
    fn attack_of_perks_adds_up_where_its_condition_holds() {
        let share = |value, condition, condition_value| ConditionalPassive {
            method: 2,
            ..passive(181, value, condition, condition_value)
        };
        let mut both = share(0.25, 25, 0.0);
        both.skill_category = Some(3014);
        both.also_category = Some(10_002);
        let perks = [share(0.5, 25, 0.0), share(1.0, 33, 11.0), both];
        let mut attack = Attack::of(&[3014]);
        assert_eq!(ep_attack(&perks, &attack), 0.5);
        attack.categories = &[3014, 10_002];
        assert_eq!(ep_attack(&perks, &attack), 0.75);
        attack.critical = true;
        assert_eq!(ep_attack(&perks, &attack), 1.75);
    }
}
