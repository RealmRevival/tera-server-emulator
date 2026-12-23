// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormality effects read when a skill is used or a hit lands ([`SkillEffect`]).
//!
//! | Type | Effect | Several abnormalities |
//! |---|---|---|
//! | 104 | damage taken | multiply |
//! | 151 | HP of the holder with each struck target | each for itself |
//! | 105 | healing received | multiply, bounded by the range of each |
//! | 162 | damage dealt | shares (`value − 1`) add up; a range rolls a factor per hit |
//! | 167 | critical chance | method 2 adds points, method 3 adds shares |
//! | 230 | MP cost | only the newest counts |
//! | 239 | cost in the class resource | add up |
//! | 253 | share of the damage against several targets | the first counts |
//! | 316 | hits count as from behind | one is enough |
//!
//! The first two read no method. Stacks scale each change.

use tera_datacenter::{NpcSize, RuntimeCatalog, SkillEffect};

use crate::damage::{CriticalPassives, Roll};

/// An effect of a running abnormality, with its stacks and the categories it is limited to.
#[derive(Clone, Debug)]
pub struct RunningEffect {
    pub effect: SkillEffect,
    pub stacks: u32,
    pub categories: Vec<i32>,
}

/// The skill of a hit, and the creature on the other side of it.
#[derive(Clone, Copy, Debug)]
pub struct Contact<'a> {
    pub categories: &'a [i32],
    /// `None` for a player.
    pub other: Option<NpcSize>,
}

impl Contact<'_> {
    /// Healing without a known skill: periodic effects and potions.
    pub const HEALING: Contact<'static> = Contact {
        categories: &[],
        other: None,
    };
}

/// The effects of abnormality `id`.
pub fn running(
    catalog: &RuntimeCatalog,
    id: u32,
    stacks: u32,
) -> impl Iterator<Item = RunningEffect> + '_ {
    catalog
        .abnormality_skill_effects(id)
        .iter()
        .map(move |&effect| RunningEffect {
            effect,
            stacks,
            categories: catalog.abnormality_categories(id).to_vec(),
        })
}

impl RunningEffect {
    /// HP that somebody with `max_hp` gets, or loses, for a strike of a skill with `categories`
    /// (151). The struck targets share it.
    pub fn hp_on_hit(&self, categories: &[i32], max_hp: i64) -> f64 {
        if self.effect.kind != 151 || !self.covers(categories) {
            return 0.0;
        }
        let value = f64::from(self.effect.value) * f64::from(self.stacks.max(1));
        match self.effect.method {
            3 => (value - 1.0) * max_hp as f64,
            _ => value,
        }
    }

    /// The skill has to carry every category; `9999` stands for all skills.
    fn covers(&self, categories: &[i32]) -> bool {
        self.categories
            .iter()
            .all(|category| *category == 9999 || categories.contains(category))
    }

    fn works_on(&self, kind: u16, contact: Contact) -> bool {
        self.effect.kind == kind
            && self.covers(contact.categories)
            && self
                .effect
                .target
                .is_none_or(|target| target.includes(contact.other))
    }

    fn value(&self) -> f64 {
        f64::from(self.effect.value)
    }

    /// `(value × factor − 1) × stacks`.
    fn share(&self, factor: f64) -> f64 {
        (self.value() * factor - 1.0) * f64::from(self.stacks)
    }

    /// The MP a skill with `categories` costs under this effect. Fractions are cut off.
    pub fn mp_cost(&self, categories: &[i32], cost: i32) -> i32 {
        if self.effect.kind != 230 || !self.covers(categories) {
            return cost;
        }
        let change = self.value() * f64::from(self.stacks);
        if self.effect.method == 3 {
            (f64::from(cost) * change) as i32
        } else {
            cost.saturating_add(change as i32)
        }
    }
}

/// What `effects` add to the class resource a skill with `categories` costs.
pub fn stamina_cost<'a>(
    effects: impl IntoIterator<Item = &'a RunningEffect>,
    categories: &[i32],
) -> i32 {
    effects
        .into_iter()
        .filter(|running| running.effect.kind == 239 && running.covers(categories))
        .map(|running| (running.value() * f64::from(running.stacks)) as i32)
        .sum()
}

/// Whether every hit of the holder of `effects` counts as one from behind.
pub fn strikes_from_behind<'a>(
    effects: impl IntoIterator<Item = &'a RunningEffect>,
    contact: Contact,
) -> bool {
    effects
        .into_iter()
        .any(|running| running.works_on(316, contact))
}

/// What `effects` add to the chance that a hit staggers their holder or throws it down (103).
pub fn reaction_share<'a>(
    effects: impl IntoIterator<Item = &'a RunningEffect>,
    contact: Contact,
) -> f64 {
    effects
        .into_iter()
        .filter(|running| running.works_on(103, contact))
        .map(|running| running.share(1.0))
        .sum()
}

/// Multiplier of the damage the holder of `effects` takes.
pub fn damage_taken<'a>(
    effects: impl IntoIterator<Item = &'a RunningEffect>,
    contact: Contact,
) -> f64 {
    effects
        .into_iter()
        .filter(|running| running.works_on(104, contact))
        .map(|running| 1.0 + running.share(1.0))
        .product::<f64>()
        .max(0.0)
}

/// Whether the holder of `effects` can regain no HP, and no MP (type 202). Losses stay.
pub fn recovery_blocked<'a>(effects: impl IntoIterator<Item = &'a RunningEffect>) -> (bool, bool) {
    effects
        .into_iter()
        .filter(|running| running.effect.kind == 202)
        .fold((false, false), |(hp, mp), running| {
            let method = running.effect.method;
            (hp || method == 1, mp || method == 2)
        })
}

/// Multiplier of the healing the holder of `effects` receives.
pub fn healing_received<'a>(
    effects: impl IntoIterator<Item = &'a RunningEffect>,
    contact: Contact,
) -> f64 {
    effects
        .into_iter()
        .filter(|running| running.works_on(105, contact))
        .fold(1.0, |received, running| {
            let received = received * (1.0 + running.share(1.0));
            match running.effect.range {
                Some([min, max]) => received.max(f64::from(min)).min(f64::from(max)),
                None => received,
            }
        })
        .max(0.0)
}

/// Multiplier of the damage a hit of the holder of `effects` deals.
pub fn damage_dealt<'a>(
    effects: impl IntoIterator<Item = &'a RunningEffect>,
    contact: Contact,
    roll: &mut impl Roll,
) -> f64 {
    let shares: f64 = effects
        .into_iter()
        .filter(|running| running.works_on(162, contact))
        .map(|running| {
            let factor = running.effect.range.map_or(1.0, |[min, max]| {
                f64::from(min) + roll.unit() * f64::from(max - min)
            });
            running.share(factor)
        })
        .sum();
    (1.0 + shares).max(0.0)
}

/// The share of the damage a hit of the holder of `effects` keeps against each of `targets`,
/// when an abnormality sets it (type 253). GF names it: "Increases skill damage by 50% every time
/// its number of targets increases, up to a maximum of 5".
pub fn undivided<'a>(
    effects: impl IntoIterator<Item = &'a RunningEffect>,
    contact: Contact,
    targets: usize,
) -> Option<f64> {
    let running = effects
        .into_iter()
        .find(|running| running.works_on(253, contact))?;
    let further = running.effect.range.map_or(0.0, |[least, most]| {
        (targets as f64).min(f64::from(most)) - f64::from(least)
    });
    Some(running.value() + further.max(0.0) * f64::from(running.effect.step))
}

/// What `effects` do to the critical chance of a hit of their holder.
pub fn critical_chance<'a>(
    effects: impl IntoIterator<Item = &'a RunningEffect>,
    contact: Contact,
) -> CriticalPassives {
    let mut chance = CriticalPassives::default();
    for running in effects {
        if !running.works_on(167, contact) {
            continue;
        }
        if running.effect.method == 2 {
            chance.bonus += running.value() * f64::from(running.stacks);
        } else {
            chance.scale += running.share(1.0);
        }
    }
    chance
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::damage::SplitMix;
    use tera_datacenter::PassiveTarget;

    fn running(kind: u16, method: u8, value: f32) -> RunningEffect {
        RunningEffect {
            effect: SkillEffect {
                kind,
                method,
                value,
                target: None,
                range: None,
                step: 0.0,
            },
            stacks: 1,
            categories: Vec::new(),
        }
    }

    const MONSTER: Contact<'static> = Contact {
        categories: &[4003, 9012, 9999],
        other: Some(NpcSize::Large),
    };

    fn close(value: f64, expected: f64) {
        assert!((value - expected).abs() < 1e-6, "{value} != {expected}");
    }

    #[test]
    fn damage_taken_multiplies_across_abnormalities_and_stacks_add_within_one() {
        let guard = running(104, 3, 0.7);
        close(damage_taken([&guard, &guard], MONSTER), 0.49);
        let mut stacked = running(104, 3, 1.2);
        stacked.stacks = 2;
        close(damage_taken([&stacked, &guard], MONSTER), 1.4 * 0.7);
        // Clemency takes nothing from players only; the method does not matter.
        let mut clemency = running(104, 0, 0.0);
        clemency.effect.target = Some(PassiveTarget::Player);
        close(damage_taken([&clemency], MONSTER), 1.0);
        let player = Contact {
            other: None,
            ..MONSTER
        };
        close(damage_taken([&clemency], player), 0.0);
    }

    #[test]
    fn hits_from_behind_and_resource_costs_follow_target_and_category() {
        let mut behind = running(316, 1, 0.0);
        behind.effect.target = Some(PassiveTarget::Monster);
        let player = Contact {
            other: None,
            ..MONSTER
        };
        assert!(strikes_from_behind([&behind], MONSTER));
        assert!(!strikes_from_behind([&behind], player));
        assert!(strikes_from_behind([&running(316, 0, 80_000.0)], player));
        // Windsong: "Reduces the RE cost of [Wind Walk] by 10", from 30 less to 40 less.
        let mut wind = running(239, 2, -40.0);
        wind.categories = vec![336];
        assert_eq!(stamina_cost([&wind], &[336, 9999]), -40);
        assert_eq!(stamina_cost([&wind], &[335]), 0);
    }

    #[test]
    fn a_skill_needs_every_category() {
        let mut ranged = running(104, 3, 0.7);
        ranged.categories = vec![9012];
        close(damage_taken([&ranged], MONSTER), 0.7);
        ranged.categories = vec![9012, 9011];
        close(damage_taken([&ranged], MONSTER), 1.0);
        ranged.categories = vec![9999];
        close(damage_taken([&ranged], Contact::HEALING), 0.7);
    }

    #[test]
    fn healing_stays_in_the_range_of_each_abnormality() {
        let mut wound = running(105, 0, 0.5);
        wound.effect.range = Some([0.4, 1.0]);
        close(healing_received([&wound], Contact::HEALING), 0.5);
        close(healing_received([&wound, &wound], Contact::HEALING), 0.4);
        let blessing = running(105, 3, 1.5);
        close(
            healing_received([&blessing, &wound], Contact::HEALING),
            0.75,
        );
    }

    #[test]
    fn some_abnormalities_keep_the_damage_undivided() {
        let mut bane = running(253, 3, 1.0);
        assert_eq!(undivided([&bane], MONSTER, 7), Some(1.0));
        // Nexus Bane: half as much again for each further target, three times with five.
        (bane.effect.range, bane.effect.step) = (Some([1.0, 5.0]), 0.5);
        for (targets, share) in [(1, 1.0), (2, 1.5), (5, 3.0), (9, 3.0)] {
            assert_eq!(undivided([&bane], MONSTER, targets), Some(share));
        }
        // Rain of Arrows alone.
        bane.categories = vec![6005];
        assert_eq!(undivided([&bane], MONSTER, 5), None);
    }

    #[test]
    fn damage_dealt_adds_shares_and_rolls_ranges() {
        let roll = &mut SplitMix(7);
        let mut beasts = running(162, 3, 1.1);
        beasts.effect.target = Some(PassiveTarget::Monster);
        let potion = running(162, 3, 1.2);
        close(damage_dealt([&beasts, &potion], MONSTER, roll), 1.3);
        let player = Contact {
            other: None,
            ..MONSTER
        };
        close(damage_dealt([&beasts, &potion], player, roll), 1.2);
        // Noctenium Elixir: 4% to 12% more, rolled for each hit.
        let mut elixir = running(162, 3, 1.0);
        elixir.effect.range = Some([1.04, 1.12]);
        let rolls: Vec<f64> = (0..50)
            .map(|_| damage_dealt([&elixir], MONSTER, roll))
            .collect();
        assert!(rolls.iter().all(|rolled| (1.0399..1.1201).contains(rolled)));
        assert!(rolls.iter().any(|rolled| (rolled - rolls[0]).abs() > 0.01));
    }

    #[test]
    fn critical_chance_adds_points_and_shares() {
        let whipsaw = running(167, 2, 0.3);
        let carving = running(167, 3, 1.2);
        let chance = critical_chance([&whipsaw, &carving], MONSTER);
        // A base of 0.2 becomes (0.2 + 0.3) × 1.2.
        close((0.2 + chance.bonus) * chance.scale, 0.6);
        let alone = critical_chance([&carving], MONSTER);
        close((0.2 + alone.bonus) * alone.scale, 0.24);
    }

    #[test]
    fn mp_costs_change_for_the_named_skills_only() {
        let mut glyph = running(230, 2, -88.0);
        glyph.categories = vec![1004];
        assert_eq!(glyph.mp_cost(&[1004, 9999], 400), 312);
        assert_eq!(glyph.mp_cost(&[1005, 9999], 400), 400);
        assert_eq!(running(230, 3, 0.8).mp_cost(&[], 99), 79);
    }
}
