// SPDX-License-Identifier: AGPL-3.0-only
//! Whether an abnormality of a skill lands on the creature it strikes.
//!
//! ```text
//! base   = min(1, rate × (strength / resistance) / 2)
//! chance = ((base − repeat) + flat) × (1 + share) × received × crowd
//! ```
//!
//! Strength and resistance belong to the abnormality's property (weakening, periodic damage,
//! stun, other). Monsters grow resistant to a kind that lands on them again and again
//! (`repeat`). Levels count only through the stats.

use tera_assets::effects::AbnormalityEffectType as Effect;
use tera_datacenter::{AbnormalityLanding, NpcSize, RuntimeCatalog};
use tera_protocol::{
    packets::{S_ABNORMALITY_FAIL, S_ABNORMALITY_RESIST},
    wire::Packet,
};

use crate::{
    damage::Roll,
    game::immunity::Immunity,
    stat_sheet::{Stat, StatSheet},
};

/// Abnormality effect types that hold their target or make it run away.
const STUN: u32 = 211;
const PETRIFY: u32 = 212;
const FEAR: u32 = 232;
const HEAVY_STUN: u32 = 340;

fn has_effect(catalog: &RuntimeCatalog, id: u32, types: &[u32]) -> bool {
    catalog
        .abnormality_tooltip_values(id)
        .iter()
        .any(|value| types.contains(&value.effect_type))
}

/// Whether abnormality `id` keeps its holder from being staggered: a stun or fear.
pub fn holds(catalog: &RuntimeCatalog, id: u32) -> bool {
    has_effect(catalog, id, &[STUN, HEAVY_STUN, FEAR])
}

/// Whether abnormality `id` makes its holder run away.
pub fn frightens(catalog: &RuntimeCatalog, id: u32) -> bool {
    has_effect(catalog, id, &[FEAR])
}

/// What passivities of both sides change about a chance.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shift {
    pub flat: f64,
    pub share: f64,
}

/// The attacker's side of a landing.
#[derive(Clone, Copy, Debug)]
pub struct Attempt {
    pub id: u32,
    pub landing: AbnormalityLanding,
    /// Strength for each property of abnormalities.
    pub strength: [f64; 4],
    pub shift: Shift,
    /// Factor for the number of targets struck at once.
    pub crowd: f64,
    /// No immunity of the target helps (`Skill@breakInvincible`).
    pub breaks_immunity: bool,
}

/// The struck creature.
#[derive(Clone, Copy, Debug)]
pub struct Target<'a> {
    /// `None` for a player.
    pub size: Option<NpcSize>,
    pub resistance: [f64; 4],
    /// Resistance grown against this kind.
    pub repeat: f64,
    /// Multiplier its passivities put on the chance.
    pub received: f64,
    pub running: &'a [u32],
    pub immunity: Immunity,
    pub immune_categories: &'a [i32],
    pub knocked_down: bool,
}

/// Why the attacker is told that an abnormality did not land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// A stronger one of its kind is running.
    Weaker = 1,
    Resisted = 2,
    Immune = 3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// It lands and runs this many times its duration.
    Lands(f64),
    /// It does not; without a reason nobody is told.
    Fails(Option<Reason>),
}

/// The four resistances of a stat sheet; none of its stats covers the last property, so that
/// one stays at `other`.
pub fn resistances(sheet: &StatSheet, other: f64) -> [f64; 4] {
    [
        sheet.get(Stat::WeakeningResist),
        sheet.get(Stat::PeriodicResist),
        sheet.get(Stat::StunResist),
        other,
    ]
}

/// The place of abnormality `id` among the four strengths and resistances.
fn property(catalog: &RuntimeCatalog, id: u32) -> usize {
    match catalog.abnormality_stats(id).property {
        property @ 1..=3 => property as usize - 1,
        _ => 3,
    }
}

/// The chance to land; at 1 and more it always does.
pub fn chance(attempt: &Attempt, target: &Target, property: usize) -> f64 {
    let resistance = target.resistance[property];
    let ratio = if resistance < 0.1 {
        1.0
    } else {
        attempt.strength[property] / resistance
    };
    let base = (f64::from(attempt.landing.rate) * ratio / 2.0).min(1.0);
    (base - target.repeat + attempt.shift.flat)
        * (1.0 + attempt.shift.share)
        * target.received
        * attempt.crowd
}

/// The multiplier of the duration on a creature of this size; `None` stands for a player.
fn time_on(landing: &AbnormalityLanding, size: Option<NpcSize>) -> f64 {
    f64::from(
        landing.time[match size {
            Some(NpcSize::Small) => 0,
            Some(NpcSize::Medium) => 1,
            Some(NpcSize::Large) => 2,
            None => 3,
        }],
    )
}

/// Whether an abnormality with this landing can work at all on a creature of this size.
pub fn may_land(landing: &AbnormalityLanding, size: Option<NpcSize>) -> bool {
    time_on(landing, size) > 0.0 && (landing.forced || landing.rate > 0.0)
}

/// Judges one abnormality of a hit that was not blocked.
pub fn judge(
    catalog: &RuntimeCatalog,
    attempt: &Attempt,
    target: &Target,
    roll: &mut impl Roll,
) -> Verdict {
    const SILENT: Verdict = Verdict::Fails(None);
    let fails = |reason| Verdict::Fails(Some(reason));
    let id = attempt.id;
    let time = time_on(&attempt.landing, target.size);
    if attempt.landing.forced {
        return if time > 0.0 {
            Verdict::Lands(time)
        } else {
            SILENT
        };
    }
    let immunity = if attempt.breaks_immunity {
        Immunity::default()
    } else {
        target.immunity
    };
    if time <= 0.0 || immunity.refuses_silently(catalog.abnormality_takes_control(id)) {
        return SILENT;
    }
    // Buffs always work, and never for less than their time.
    if catalog.abnormality_is_buff(id) {
        return Verdict::Lands(time.max(1.0));
    }
    let traits = tera_assets::abnormality_traits(id);
    if attempt.landing.rate <= 0.0 || (traits.skipped_in_reaction && target.knocked_down) {
        return SILENT;
    }
    if tera_assets::abnormality_in_categories(id, target.immune_categories)
        || immunity.refuses_debuffs()
        || wards_off(catalog, target.running, &traits.categories)
    {
        return fails(Reason::Immune);
    }
    if chance(attempt, target, property(catalog, id)) < roll.unit() {
        return fails(Reason::Resisted);
    }
    let new = catalog.abnormality_stats(id);
    if new.kind != 0
        && let Some(&old) = target
            .running
            .iter()
            .find(|&&old| catalog.abnormality_stats(old).kind == new.kind)
    {
        if tera_assets::abnormality_rule(old).no_overwrite {
            return SILENT;
        }
        if new.level < catalog.abnormality_stats(old).level {
            return fails(Reason::Weaker);
        }
    }
    // Whoever lies on the ground cannot be stunned, and whoever is held or lies cannot flee.
    let held = target
        .running
        .iter()
        .any(|&id| has_effect(catalog, id, &[STUN, HEAVY_STUN, PETRIFY]));
    let stuns = has_effect(catalog, id, &[STUN, HEAVY_STUN]);
    if (stuns && target.knocked_down)
        || (has_effect(catalog, id, &[FEAR]) && (target.knocked_down || held))
    {
        return SILENT;
    }
    Verdict::Lands(time)
}

/// Whether one of the `running` abnormalities (effect 234) keeps every debuff away, or those of
/// a category among `categories`.
fn wards_off(catalog: &RuntimeCatalog, running: &[u32], categories: &[i32]) -> bool {
    running
        .iter()
        .flat_map(|&id| catalog.abnormality_tooltip_values(id))
        .filter(|value| value.effect_type == Effect::CategoryImmunity.id() as u32)
        .any(|value| value.value == 0.0 || categories.contains(&(value.value as i32)))
}

/// Tells an attacking player that abnormality `id` did not land on `target`.
pub fn failure_notice(target: u64, id: u32, reason: Reason) -> Option<Vec<u8>> {
    S_ABNORMALITY_FAIL {
        Target: target,
        Id: id,
        Reason: reason as u16,
        WithoutTarget: false,
    }
    .encode()
    .ok()
}

/// Tells a struck player that it resisted abnormality `id` of `attacker`.
pub fn resist_notice(attacker: u64, id: u32) -> Option<Vec<u8>> {
    S_ABNORMALITY_RESIST {
        Attacker: attacker,
        Id: id,
    }
    .encode()
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attempt(strength: f64, rate: f32) -> Attempt {
        Attempt {
            id: 1,
            landing: AbnormalityLanding {
                rate,
                ..Default::default()
            },
            strength: [strength; 4],
            shift: Shift::default(),
            crowd: 1.0,
            breaks_immunity: false,
        }
    }

    fn target(resistance: f64) -> Target<'static> {
        Target {
            size: Some(NpcSize::Medium),
            resistance: [resistance; 4],
            repeat: 0.0,
            received: 1.0,
            running: &[],
            immunity: Immunity::default(),
            immune_categories: &[],
            knocked_down: false,
        }
    }

    #[test]
    fn the_chance_follows_strength_resistance_and_passivities() {
        let close = |chance: f64, wanted: f64| assert!((chance - wanted).abs() < 5e-5, "{chance}");
        // A Warrior stun on a monster that grew resistant to it.
        let warrior = attempt(95.0, 0.951);
        for (repeat, wanted) in [(0.0, 1.0), (0.3, 0.7), (0.6, 0.4), (0.9, 0.1)] {
            let npc = Target {
                repeat,
                ..target(40.0)
            };
            close(chance(&warrior, &npc, 2), wanted);
        }
        // Several targets at once.
        for (targets, wanted) in [(2, 0.9), (3, 0.85), (4, 0.3833)] {
            let crowd = tera_assets::multi_hit_landing(10101, 10100, targets);
            close(
                chance(&Attempt { crowd, ..warrior }, &target(40.0), 2),
                wanted,
            );
        }
        // A boss that resists stuns.
        assert!(chance(&warrior, &target(99_999.0), 2) < 0.0005);
        // A monster's debuff on a Warrior, with passivities of either side.
        let monster = attempt(50.0, 1.0);
        close(chance(&monster, &target(41.0), 0), 0.6098);
        let received = Target {
            received: 0.65,
            ..target(41.0)
        };
        close(chance(&monster, &received, 0), 0.3963);
        let shift = Shift {
            flat: 0.0,
            share: 0.1,
        };
        close(
            chance(&Attempt { shift, ..monster }, &target(41.0), 0),
            0.6707,
        );
        // A Berserker's on a Priest.
        close(chance(&attempt(86.0, 1.0), &target(66.0), 0), 0.6515);
    }

    struct Fixed(f64);
    impl Roll for Fixed {
        fn unit(&mut self) -> f64 {
            self.0
        }
    }

    #[test]
    fn immunities_stronger_kinds_and_knockdowns_keep_debuffs_away() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("abnormalities.json"),
            r#"[{"Id":1,"DurationMs":1000,"Kind":7,"Level":1,"Property":3,
                 "TooltipValues":[{"EffectType":211,"Value":0}]},
                {"Id":2,"DurationMs":1000,"Kind":7,"Level":2},
                {"Id":3,"DurationMs":1000,"IsBuff":true},
                {"Id":4,"DurationMs":1000,"TooltipValues":[{"EffectType":234,"Value":0}]},
                {"Id":5,"DurationMs":1000,"TooltipValues":[{"EffectType":232,"Value":0}]},
                {"Id":101200,"DurationMs":1000}]"#,
        )
        .unwrap();
        let catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
        let sure = attempt(100.0, 1.0);
        let judge = |attempt: &Attempt, target: &Target| {
            super::judge(&catalog, attempt, target, &mut Fixed(0.99))
        };
        let plain = target(40.0);
        let lands = Verdict::Lands(1.0);
        let fails = |reason| Verdict::Fails(Some(reason));
        assert_eq!(judge(&sure, &plain), lands);
        let resisted = attempt(10.0, 1.0);
        assert_eq!(judge(&resisted, &plain), fails(Reason::Resisted));
        assert_eq!(judge(&attempt(100.0, 0.0), &plain), Verdict::Fails(None));
        let running = |running| Target { running, ..plain };
        assert_eq!(judge(&sure, &running(&[2])), fails(Reason::Weaker));
        assert_eq!(judge(&sure, &running(&[4])), fails(Reason::Immune));
        let down = Target {
            knocked_down: true,
            ..plain
        };
        assert_eq!(judge(&sure, &down), Verdict::Fails(None));
        let fear = Attempt { id: 5, ..sure };
        assert_eq!(judge(&fear, &plain), lands);
        assert_eq!(judge(&fear, &running(&[1])), Verdict::Fails(None));
        // A category the monster is immune to.
        let boss = Target {
            immune_categories: &[1],
            ..plain
        };
        let weakening = Attempt {
            id: 101_200,
            ..sure
        };
        assert_eq!(judge(&weakening, &boss), fails(Reason::Immune));
        // Buffs and forced abnormalities do not roll, but never last on a size they exclude.
        assert_eq!(judge(&Attempt { id: 3, ..resisted }, &boss), lands);
        let forced = |time| Attempt {
            landing: AbnormalityLanding {
                rate: 0.0,
                forced: true,
                time: [1.0, time, 1.0, 1.0],
            },
            ..weakening
        };
        assert_eq!(judge(&forced(0.5), &boss), Verdict::Lands(0.5));
        assert_eq!(judge(&forced(0.0), &boss), Verdict::Fails(None));
    }
}
