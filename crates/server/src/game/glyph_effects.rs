// SPDX-License-Identifier: AGPL-3.0-only
//! Switches on every glyph of the client data and looks for something that it changes about the
//! skills or stats of its class, through the functions the server asks in a fight. A glyph whose
//! effect is there, but for a value that no skill has, is found here and not by a fixture.

use std::collections::BTreeSet;

use tera_assets::effects::AbnormalityEffectType;
use tera_datacenter::{Crest, FriendlySide, NpcSize, PlayerSkill, RuntimeCatalog, SkillReach};

use crate::{
    damage::Direction,
    game::passive_triggers::WHEN_HIT,
    passive_conditions::{self as conditions, Attack},
    skill_effects::{self, Contact},
};

/// Glyphs in use that do nothing on this server yet; `docs/STATUS.md` says what is missing.
const WITHOUT_EFFECT: &[i32] = &[
    // The type of their passivity is missing (31038: its data does not fit its text).
    21083, 24006, 24049, 24062, 24095, 25060, 25073, 25082, 27014, 27076, 27078, 27081, 27098,
    27099, 31038, 32033, 32058,
    // They ask for a perfect evasion, which the server does not recognise.
    33032, 33062,
    // The HP a charge costs while it is held.
    26063, // "No longer used", as their own text says.
    25021, 27019, 28020,
];

/// A class with everything its skills do.
struct Class<'a> {
    catalog: &'a RuntimeCatalog,
    template: u32,
    skills: Vec<&'a PlayerSkill>,
}

fn strikes(skill: &PlayerSkill) -> bool {
    skill.total_atk > 0.0 || skill.impacts.iter().any(|impact| impact.power > 0.0)
}

/// The abnormalities a skill puts on somebody.
fn gives(skill: &PlayerSkill) -> impl Iterator<Item = u32> + '_ {
    let own = skill.self_abnormalities.iter().map(|it| it.abnormality_id);
    let target = skill
        .target_abnormalities
        .iter()
        .map(|it| it.abnormality_id);
    let allies = skill.ally_abnormalities.iter().map(|it| it.abnormality_id);
    let around = skill.friendly.iter().flat_map(|area| &area.abnormalities);
    own.chain(target).chain(allies).chain(around.copied())
}

fn differs(value: f64, neutral: f64) -> bool {
    (value - neutral).abs() > 1e-6
}

impl Class<'_> {
    fn any(&self, works: impl Fn(&PlayerSkill) -> bool) -> bool {
        self.skills.iter().any(|skill| works(skill))
    }

    /// Whether abnormality `id` does anything to whom it is on, or for the skills of the class.
    fn acts(&self, id: u32, depth: usize) -> bool {
        let catalog = self.catalog;
        if depth > 4 || catalog.abnormality_duration(id).is_none() {
            return false;
        }
        let stats = catalog.abnormality_stats(id);
        let covered = catalog.abnormality_categories(id);
        let covers = |skill: &PlayerSkill| {
            covered.is_empty()
                || covered.contains(&9999)
                || covered.iter().any(|it| skill.categories.contains(it))
        };
        let effects: Vec<_> = skill_effects::running(catalog, id, 1).collect();
        let changes = |skill: &PlayerSkill| {
            let contact = Contact {
                categories: &skill.categories,
                other: Some(NpcSize::Medium),
            };
            let mut roll = crate::damage::SplitMix(7);
            strikes(skill)
                && (differs(
                    skill_effects::damage_dealt(&effects, contact, &mut roll),
                    1.0,
                ) || skill_effects::strikes_from_behind(&effects, contact)
                    || skill_effects::critical_chance(&effects, contact) != Default::default())
                || skill.stamina_cost.is_some()
                    && skill_effects::stamina_cost(&effects, &skill.categories) != 0
                || skill.mp_cost > 0
                    && effects
                        .iter()
                        .any(|it| it.mp_cost(&skill.categories, skill.mp_cost) != skill.mp_cost)
        };
        let pool = tera_assets::class_resource((self.template % 100) as i32 - 1, 70);
        let resource =
            pool.is_some_and(|pool| catalog.abnormality_stamina_on_begin(id, pool.max) != 0);
        let more = catalog
            .abnormality_companions(id)
            .iter()
            .map(|it| it.abnormality_id)
            .chain(
                catalog
                    .abnormality_follow_ups(id)
                    .iter()
                    .map(|it| it.abnormality_id),
            )
            .chain(
                catalog
                    .abnormality_stack_triggers(id)
                    .iter()
                    .map(|it| it.abnormality_id),
            )
            .chain(
                catalog
                    .abnormality_auras(id)
                    .iter()
                    .map(|it| it.abnormality_id),
            );
        !catalog.abnormality_stat_effects(id).is_empty()
            || !catalog.abnormality_ticks(id).is_empty()
            || stats.shield > 0
            || stats.barrier.is_some()
            || tera_assets::abnormality_hp_on_hit(id).is_some()
                && self.any(|skill| {
                    let gives = |it: &skill_effects::RunningEffect| {
                        it.hp_on_hit(&skill.categories, 1_000) != 0.0
                    };
                    strikes(skill) && effects.iter().any(gives)
                })
            || stats.attack_speed_bonus != 0 && self.any(covers)
            || catalog.abnormality_immunity(id) != 0
            || catalog.abnormality_takes_control(id)
            || catalog.abnormality_rebirth(id).is_some()
            || catalog.abnormality_hp_on_end(id).is_some()
            || catalog.abnormality_block_scale(id).is_some()
            || resource
            || skill_effects::healing_received(&effects, Contact::HEALING) != 1.0
            || self.any(changes)
            || self.any(|skill| {
                let scale = catalog.abnormality_cooldown_scale(id, &skill.categories);
                skill.cooldown_ms > 0 && differs(scale, 1.0)
            })
            || self.any(|skill| {
                let speed = catalog.abnormality_charge_speed(id, &skill.categories);
                skill.is_charge() && differs(speed, 1.0)
            })
            || self.any(|skill| {
                let changed = tera_assets::abnormality_cooldowns(id).iter();
                let changed = changed.map(|change| &change.skill_category);
                let mut resets = catalog
                    .abnormality_cooldown_resets(id)
                    .iter()
                    .chain(changed);
                skill.cooldown_ms > 0 && resets.any(|it| skill.categories.contains(it))
            })
            || catalog.abnormality_has_effect(id, AbnormalityEffectType::SkillUnlock)
                && self.any(covers)
            || self.any(|skill| {
                let mut ways = skill.connections.iter();
                ways.any(|way| way.required_abnormality == Some(id))
            })
            || more
                .collect::<Vec<_>>()
                .into_iter()
                .any(|id| self.acts(id, depth + 1))
    }

    /// What glyph `crest` changes, or `None`.
    fn effect(&self, crest: &Crest) -> Option<&'static str> {
        let (catalog, ids) = (self.catalog, [crest.passivity_id]);
        let stat = catalog.passive_stat_effect(ids[0], 70);
        if stat.is_some_and(|it| it.method != 3 && it.value != 0.0 || it.value != 1.0) {
            return Some("stat");
        }
        if catalog.passive_max_stamina(&ids) != 0 {
            return Some("resource");
        }
        // The answers to a hit are judged as if a perfect block had stopped it.
        let answers = catalog.passive_triggers(&ids, &[], &WHEN_HIT);
        let blocks = |skill: &PlayerSkill| skill.defence.is_some();
        if answers.iter().any(|it| self.acts(it.abnormality, 0)) && self.any(blocks) {
            return Some("hit taken");
        }
        self.skills
            .iter()
            .find_map(|skill| self.changes(crest, skill))
    }

    fn changes(&self, crest: &Crest, skill: &PlayerSkill) -> Option<&'static str> {
        let (catalog, ids) = (self.catalog, &[crest.passivity_id][..]);
        let of = &skill.categories[..];
        let (template, id) = (skill.template_id, skill.skill_id);
        let costs = catalog.passive_skill_costs(ids, of);
        let targetings = || (0..64).chain([-1]);
        let gain = |has: fn(&tera_assets::OnHitGain) -> bool| {
            targetings().any(|at| tera_assets::on_hit_gains(template, id, at).iter().any(has))
        };
        let acts = |id: u32| self.acts(id, 0);
        let yes = |what: &'static str, is: bool| is.then_some(what);
        let given = |is: fn(&Self, u32, f64, f64) -> bool| {
            gives(skill).any(|id| {
                let time = catalog.passive_applied_duration(ids, of, id);
                is(
                    self,
                    id,
                    time,
                    catalog.passive_applied_strength(ids, of, id),
                )
            })
        };
        let reach = catalog.passive_skill_reach(ids, of);
        let flies =
            |launch: &tera_datacenter::SkillLaunch| launch.range > 0.0 && launch.speed > 0.0;
        let areas = || skill.impacts.iter().flat_map(|impact| &impact.areas);
        let helps = |area: &tera_datacenter::FriendlyArea| {
            area.side != FriendlySide::Caster && area.area.radius > 0.0
        };
        let landed = strikes(skill) || !skill.target_abnormalities.is_empty();
        // Skills that only help, and shouts: `Visit::glyphs_without_a_blow`.
        let shouts = !skill.impacts.is_empty()
            && (tera_assets::skill_aggro(template, id).is_some()
                || !skill.target_abnormalities.is_empty());
        let helped = !skill.hurts()
            && (skill.self_abnormalities.iter().any(|it| !it.on_hit)
                || skill.friendly.iter().any(helps));
        let soft_own = helped
            && catalog
                .passive_on_hit_abnormalities(ids, of)
                .iter()
                .any(|it| it.other.is_none() && acts(it.abnormality));
        let soft_theirs = (helped || shouts && !strikes(skill))
            && catalog
                .passive_target_abnormalities_on_hit(ids, of)
                .iter()
                .any(|it| (shouts || it.other.is_none()) && acts(it.abnormality));

        yes(
            "cooldown",
            skill.cooldown_ms > 0 && differs(costs.cooldown, 1.0),
        )
        .or(yes(
            "no cooldown",
            skill.cooldown_ms > 0 && !costs.no_cooldown.is_empty(),
        ))
        .or(yes(
            "MP",
            skill.mp_cost > 0 && costs.mp_cost(skill.mp_cost) != skill.mp_cost,
        ))
        .or(yes(
            "free of MP",
            skill.mp_cost > 0 && !costs.free_mp.is_empty(),
        ))
        .or(yes(
            "HP",
            (skill.hp_cost > 0 || skill.hp_cost_rate > 0.0) && differs(costs.hp, 1.0),
        ))
        .or(yes(
            "resource cost",
            skill.stamina_cost.is_some() && costs.stamina != 0,
        ))
        .or(yes(
            "speed",
            !skill.stage_durations_ms.is_empty()
                && differs(catalog.passive_skill_speed(ids, of), 1.0),
        ))
        .or(yes(
            "charge",
            skill.is_charge() && differs(catalog.passive_charge_speed(ids, of), 1.0),
        ))
        .or(yes(
            "full speed",
            tera_assets::charge_abnormality(template, id).is_some()
                && catalog.passive_unhindered_charge(ids, of),
        ))
        .or(yes(
            "damage taken",
            differs(catalog.passive_damage_while_casting(ids, of), 1.0),
        ))
        .or(yes(
            "reach",
            reach != SkillReach::default()
                && (areas().any(|area| area.radius > 0.0)
                    || skill.friendly.iter().any(helps)
                    || skill.projectile.is_some()
                    || skill.launches.iter().any(flies)),
        ))
        .or(self.strike(crest, skill))
        .or(yes(
            "cast",
            catalog
                .passive_skill_abnormality_triggers(ids, of)
                .iter()
                .any(|it| acts(it.abnormality)),
        ))
        .or(yes(
            "hit",
            landed
                && catalog
                    .passive_on_hit_abnormalities(ids, of)
                    .iter()
                    .chain(&catalog.passive_target_abnormalities_on_hit(ids, of))
                    .any(|it| acts(it.abnormality)),
        ))
        .or(yes(
            "block",
            skill.defence.is_some()
                && (catalog.passive_block_mp(ids, of) > 0.0
                    || catalog
                        .passive_block_abnormalities(ids, of)
                        .iter()
                        .any(|it| acts(it.abnormality))),
        ))
        .or(yes(
            "time of a buff",
            given(|_, _, time, _| differs(time, 1.0)),
        ))
        .or(yes(
            "strength of a buff",
            given(|class, id, _, strength| differs(strength, 1.0) && class.acts(id, 0)),
        ))
        .or(yes("help or shout", soft_own || soft_theirs))
        .or(yes(
            "healing on hit",
            (landed || helped) && !catalog.passive_hit_restores(ids, of).is_empty(),
        ))
        .or(yes(
            "MP on hit",
            gain(|it| it.mp > 0.0 || it.mp_rate > 0.0)
                && differs(catalog.passive_mp_on_hit_scale(ids, of), 1.0),
        ))
        .or(yes(
            "resource on hit",
            landed && catalog.passive_stamina_on_hit(ids, of) != 0
                || gain(|it| it.stamina > 0.0)
                    && differs(catalog.passive_stamina_on_hit_scale(ids, of), 1.0),
        ))
        .or(yes(
            "own resource",
            tera_assets::own_resource(template, id).is_some()
                && differs(catalog.passive_stamina_given_scale(ids, of), 1.0),
        ))
        .or(yes(
            "hatred",
            (strikes(skill) || tera_assets::skill_aggro(template, id).is_some())
                && differs(catalog.passive_skill_threat_scale(ids, of), 1.0),
        ))
        .or(yes(
            "healing",
            !skill.friendly.is_empty()
                && (differs(catalog.passive_skill_heal_scale(ids, of), 1.0)
                    || differs(catalog.passive_heal_power_scale(ids, of), 1.0)),
        ))
        .or(yes(
            "MP given",
            skill.friendly.iter().any(|area| area.mp > 0)
                && differs(catalog.passive_skill_mp_scale(ids, of), 1.0),
        ))
        .or(yes(
            "resurrection",
            tera_assets::resurrection(template, id).is_some()
                && catalog.passive_resurrection_share(ids, of).is_some(),
        ))
        .or(yes(
            "Edge",
            targetings().any(|at| tera_assets::skill_edge_gain(template, id, at) > 0)
                && catalog.passive_edge_bonus(ids, of) != 0
                || targetings().any(|at| tera_assets::edge_explosion(template, id, at).is_some())
                    && differs(catalog.passive_edge_explosion_scale(ids, of), 1.0),
        ))
        .or(yes(
            "summon",
            tera_assets::player_summon(template, id).is_some()
                && catalog.passive_summon_bonus(ids, of) != Default::default(),
        ))
        .or(yes(
            "other cooldown",
            catalog
                .passive_cooldown_reset_categories(ids, of)
                .iter()
                .any(|(ended, _)| {
                    self.any(|it| it.cooldown_ms > 0 && it.categories.contains(ended))
                })
                || !catalog.passive_cooldown_cuts(ids, of).is_empty(),
        ))
        .or(yes(
            "other skill",
            skill
                .connections
                .iter()
                .any(|way| way.required_crest == Some(crest.id))
                || !catalog.passive_combo_hotkey_triggers(ids, of).is_empty(),
        ))
        // The client finds as many targets as the glyph allows, and the server takes them.
        .or(yes(
            "locks",
            skill.locks_on && catalog.passive_lock_on_targets(ids, of) > 0,
        ))
    }

    /// What changes about a strike under some circumstances.
    fn strike(&self, crest: &Crest, skill: &PlayerSkill) -> Option<&'static str> {
        let catalog = self.catalog;
        let categories = &skill.categories[..];
        if differs(
            catalog.passive_crit_power_scale(&[crest.passivity_id], categories),
            1.0,
        ) && strikes(skill)
        {
            return Some("critical power");
        }
        let passive = [catalog.conditional_passive(crest.passivity_id)?];
        let sizes = [
            None,
            Some(NpcSize::Small),
            Some(NpcSize::Medium),
            Some(NpcSize::Large),
        ];
        for (at, size) in (0..256).flat_map(|at| sizes.map(|size| (at, size))) {
            let is = |bit: u32| at >> bit & 1 != 0;
            let attack = Attack {
                categories,
                direction: match at & 3 {
                    0 => Direction::Front,
                    1 => Direction::Side,
                    _ => Direction::Back,
                },
                target_size: size,
                target_hp: if is(2) { 0.05 } else { 1.0 },
                own_hp: if is(3) { 0.05 } else { 1.0 },
                target_enraged: is(4),
                target_has_aggro_on_self: is(5),
                target_in_reaction: is(6),
                target_airborne: is(7),
            };
            let critical = conditions::critical_chance(&passive, &attack);
            if strikes(skill)
                && (differs(conditions::outgoing(&passive, &attack, 0.0), 1.0)
                    || differs(conditions::crit_power_bonus(&passive, &attack, 2.0), 0.0)
                    || differs(critical.bonus, 0.0)
                    || differs(critical.scale, 1.0))
            {
                return Some("damage");
            }
            let reacts = skill
                .impacts
                .iter()
                .flat_map(|impact| &impact.areas)
                .any(|area| area.reaction.is_some());
            if reacts && conditions::attack_shift(&passive, 153, &attack) != Default::default()
                || !skill.target_abnormalities.is_empty()
                    && conditions::attack_shift(&passive, 154, &attack) != Default::default()
            {
                return Some("landing");
            }
        }
        None
    }
}

#[test]
#[ignore = "requires a local GF catalog"]
fn every_glyph_of_the_client_changes_something_but_the_known_ones() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
    });
    let catalog = RuntimeCatalog::load(&path).unwrap();
    let (mut found, mut without) = (std::collections::BTreeMap::new(), BTreeSet::new());
    for number in 0..13 {
        let crests = catalog.class_crests(number);
        let class = Class {
            catalog: &catalog,
            template: 10_101 + number as u32,
            skills: catalog.combat.class_skills(number).collect(),
        };
        assert!(
            !crests.is_empty() && !class.skills.is_empty(),
            "class {number}"
        );
        for crest in crests {
            match class.effect(crest) {
                Some(what) => *found.entry(what).or_insert(0) += 1,
                None => {
                    without.insert(crest.id);
                }
            }
        }
    }
    println!("{found:?}");
    let known: BTreeSet<_> = WITHOUT_EFFECT.iter().copied().collect();
    let new: Vec<_> = without.difference(&known).collect();
    let works: Vec<_> = known.difference(&without).collect();
    assert!(
        new.is_empty() && works.is_empty(),
        "nothing: {new:?}; works now: {works:?}"
    );
}
