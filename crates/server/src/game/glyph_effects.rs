// SPDX-License-Identifier: AGPL-3.0-only
//! Switches on every glyph of the client data and looks for something that it changes about the
//! skills or stats of its class, through the functions the server asks in a fight. A glyph whose
//! effect is there, but for a value that no skill has, is found here and not by a fixture.
//! The abnormalities they bring run once on a character: what it has afterwards counts, and not
//! that the catalog has an entry for it.

use std::{
    collections::{BTreeSet, HashMap, hash_map::Entry},
    sync::Arc,
    time::Duration,
};

use tera_assets::effects::AbnormalityEffectType;
use tera_datacenter::{Crest, FriendlySide, NpcSize, PlayerSkill, RuntimeCatalog, SkillReach};
use tera_protocol::{frame, opcode, packets::C_CREATE_USER};

use crate::{
    damage::Direction,
    game::{passive_triggers::WHEN_HIT, stat_sheet::StatSheet, vitals::Vitals},
    passive_conditions::{self as conditions, Attack},
    skill_effects::{self, Contact},
    world::Visit,
};

/// Glyphs in use that do nothing on this server yet; `docs/STATUS.md` says what is missing.
const WITHOUT_EFFECT: &[i32] = &[
    // The type of their passivity is missing (31038: its data does not fit its text).
    21083, 24062, 25060, 25073, 25082, 27014, 27078, 27081, 27099,
    31038, // They ask for a perfect evasion, which the server does not recognise.
    33032, 33062, // "No longer used", as their own text says.
    25021, 27019, 28020,
];

/// Passivities of EP perks that do nothing yet, by the ID of the client.
const PERKS_WITHOUT_EFFECT: &[i32] = &[
    // More stacks of a buff.
    88325200, // A knockdown by chance.
    88203100, 88716110, // A mount that is faster for a while.
    81020100, // Takes buffs off a target.
    88735200, // Their skill strikes nobody here.
    88829100, 88829200, // Their skill never brings the abnormality they change.
    88217120, 88317000, 89311100, 89417010, 89417020,
];

/// A class with everything its skills do.
struct Class<'a> {
    catalog: &'a RuntimeCatalog,
    skills: Vec<&'a PlayerSkill>,
    /// What the perks of the class bring its characters.
    brought: Vec<u32>,
    /// What abnormalities did to a character of the class.
    trials: HashMap<u32, Trial>,
}

/// What came of an abnormality on a character.
#[derive(Default)]
struct Trial {
    /// Its stats, HP, MP, resource or shields changed, or a debuff is gone.
    changed: bool,
    /// The other abnormalities it had for a while.
    brought: BTreeSet<u32>,
}

/// A character of one class in the world, with a debuff, and with half its HP, MP and resource
/// when a trial begins.
struct Subject {
    catalog: Arc<RuntimeCatalog>,
    visit: Visit,
    debuff: u32,
    _dir: tempfile::TempDir,
}

type Condition = (
    StatSheet,
    [i64; 4],
    (i32, i32),
    i64,
    tera_datacenter::Barrier,
);

impl Subject {
    async fn new(catalog: &Arc<RuntimeCatalog>, class: i32) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let store = tera_database::Store::open(&path).unwrap();
        let new = C_CREATE_USER {
            Name: "Alice".into(),
            Class: class,
            ..Default::default()
        };
        store.create("first", &new).unwrap();
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute("UPDATE characters SET level=70", [])
            .unwrap();
        let mut visit = Visit::select(
            Arc::new(parking_lot::Mutex::new(store)),
            Default::default(),
            Default::default(),
            Arc::default(),
            catalog.clone(),
            "first".into(),
            &frame(opcode::C_SELECT_USER, &1i32.to_le_bytes()).unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
        visit.handle(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
        let weakest = tera_assets::Cleanse {
            kinds: Vec::new(),
            level: Some(1),
            reactions: false,
        };
        // One that does nothing itself.
        let debuff = (1..100_000_000).find(|&id| {
            catalog.abnormality_cleansed(id, &weakest)
                && catalog.abnormality_stat_effects(id).is_empty()
                && catalog.abnormality_ticks(id).is_empty()
                && catalog
                    .abnormality_duration(id)
                    .is_some_and(|it| it >= 10_000)
        });
        Self {
            catalog: catalog.clone(),
            visit,
            debuff: debuff.expect("a weak debuff"),
            _dir: dir,
        }
    }

    fn condition(&self) -> Condition {
        let visit = &self.visit;
        let vitals = visit.vitals();
        let online = visit.online().lock();
        let player = &online.players[&visit.character().Id];
        let (shield, barrier) = (player.shield, player.barrier);
        drop(online);
        let pools = [
            vitals.hp,
            vitals.mp.into(),
            vitals.max_hp,
            vitals.max_mp.into(),
        ];
        (visit.stat_sheet(), pools, visit.stamina(), shield, barrier)
    }

    /// Lets abnormality `id` run for its time, though not for longer than some beats.
    async fn undergoes(&mut self, id: u32) -> Trial {
        let mut trial = Trial::default();
        let Some(lasts) = self.catalog.abnormality_duration(id) else {
            return trial;
        };
        let visit = &mut self.visit;
        visit.end_abnormalities(|_| true).unwrap();
        let vitals = visit.vitals();
        let half = Vitals {
            hp: vitals.max_hp / 2,
            mp: vitals.max_mp / 2,
            ..vitals
        };
        visit.apply_vitals(half).unwrap();
        let (now, most) = visit.stamina();
        visit.change_stamina(most / 2 - now).unwrap();
        visit.apply_abnormality(self.debuff, 3_600_000).unwrap();
        let before = self.condition();
        self.visit.apply_abnormality(id, lasts.min(6_000)).unwrap();
        // More stacks only where something waits for them: all else has to work with the first cast.
        let stacks = self.catalog.abnormality_stack_triggers(id).iter();
        let stacks = stacks.map(|it| it.threshold).max().unwrap_or(1);
        for beat in 1..8 + stacks {
            let running = self.visit.active_abnormalities();
            let mut running: BTreeSet<u32> = running.into_iter().map(|(id, _)| id).collect();
            trial.changed |= !running.remove(&self.debuff) || self.condition() != before;
            running.remove(&id);
            trial.brought.extend(running);
            if beat < stacks {
                self.visit.apply_abnormality(id, lasts.min(6_000)).unwrap();
                continue;
            }
            tokio::time::advance(Duration::from_millis(1_001)).await;
            self.visit.expire_abnormalities().unwrap();
        }
        trial
    }

    /// Tries every abnormality of the `skills` and those that `passivities` name, and what those
    /// bring.
    async fn tries(&mut self, passivities: &[i32], skills: &[&PlayerSkill]) -> HashMap<u32, Trial> {
        use tera_assets::effects::PassivityEffectType as Event;
        let catalog = self.catalog.clone();
        let on_target = [Event::LinkedEffect, Event::TargetAbnormalityOnCrit];
        let mut due = catalog.passive_own_abnormalities(passivities);
        let on_target = catalog.passive_answers(passivities, &on_target);
        due.extend(on_target.iter().map(|it| it.abnormality));
        due.extend(skills.iter().flat_map(|skill| gives(skill)));
        let mut trials = HashMap::new();
        while let Some(id) = due.pop() {
            if let Entry::Vacant(open) = trials.entry(id) {
                let trial = self.undergoes(id).await;
                due.extend(&trial.brought);
                let auras = catalog.abnormality_auras(id).iter();
                due.extend(auras.map(|aura| aura.abnormality_id));
                open.insert(trial);
            }
        }
        trials
    }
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
        let Some(trial) = self.trials.get(&id).filter(|_| depth <= 4) else {
            return false;
        };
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
        // What it gives others does not show on a character alone.
        let auras = catalog.abnormality_auras(id).iter();
        let more = trial.brought.iter().copied();
        trial.changed
            || skill_effects::damage_taken(&effects, Contact::HEALING) != 1.0
            || skill_effects::reaction_share(&effects, Contact::HEALING) != 0.0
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
            || catalog.abnormality_block_scale(id).is_some()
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
                .chain(auras.map(|aura| aura.abnormality_id))
                .any(|id| self.acts(id, depth + 1))
    }

    /// What glyph `crest` changes, or `None`.
    fn effect(&self, crest: &Crest) -> Option<&'static str> {
        self.passivity_effect(crest.passivity_id, Some(crest.id))
    }

    /// The same for a passivity, of glyph `crest` if any.
    fn passivity_effect(&self, passivity: i32, crest: Option<i32>) -> Option<&'static str> {
        let (catalog, ids) = (self.catalog, [passivity]);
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
        use tera_assets::effects::PassivityEffectType as Event;
        // What happens to the character without a skill of its own.
        let events = [
            Event::AbnormalityWhenHit,
            Event::CooldownCutWhenHit,
            Event::AbnormalityOnReaction,
            Event::AbnormalityOnReactionCaused,
            Event::AbnormalityOnRevival,
            Event::AbnormalityWhileCharging,
        ];
        for trigger in catalog.passive_answers(&ids, &events) {
            if trigger.event == Event::CooldownCutWhenHit {
                let cut = tera_assets::passivity_cooldown_target(trigger.passivity);
                if cut.is_some_and(|of| self.any(|it| it.categories.contains(&of))) {
                    return Some("cooldown when hit");
                }
            } else if self.acts(trigger.abnormality, 0) {
                return Some("event");
            }
        }
        self.skills
            .iter()
            .find_map(|skill| self.changes(passivity, crest, skill))
    }

    fn changes(
        &self,
        passivity: i32,
        crest: Option<i32>,
        skill: &PlayerSkill,
    ) -> Option<&'static str> {
        let (catalog, ids) = (self.catalog, &[passivity][..]);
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
            (skill.hp_cost > 0
                || skill.hp_cost_rate > 0.0
                || (skill.overcharge).is_some_and(|it| it.hp > 0 || it.hp_share > 0.0))
                && differs(costs.hp, 1.0),
        ))
        .or(yes(
            "overcharge",
            skill.overcharge.is_some()
                && tera_assets::overcharge_gain(template, id) > 0.0
                && differs(catalog.passive_overcharge_scale(ids, of), 1.0),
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
            skill.is_charge() && differs(catalog.passive_charge_speed(ids, of, |_, _| true), 1.0),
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
        .or(self.strike(passivity, skill))
        .or(yes(
            "cast",
            catalog
                .passive_skill_abnormality_triggers(ids, of)
                .iter()
                .chain(&catalog.passive_party_abnormalities(ids, of))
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
            "own buff",
            self.brought
                .iter()
                .any(|&id| catalog.passive_own_changes(ids, of, id) != (1.0, 1.0)),
        ))
        .or(yes(
            "shield",
            gives(skill).any(|id| {
                let stats = catalog.abnormality_stats(id);
                (stats.shield > 0 || stats.barrier.is_some())
                    && differs(catalog.passive_received_strength(ids, id), 1.0)
            }),
        ))
        .or(yes(
            "help",
            !skill.friendly.is_empty()
                && catalog
                    .passive_target_abnormalities_on_hit(ids, of)
                    .iter()
                    .any(|it| {
                        it.other == Some(tera_datacenter::PassiveTarget::Player)
                            && catalog.abnormality_is_buff(it.abnormality)
                            && acts(it.abnormality)
                    }),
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
            landed && !catalog.passive_stamina_on_hit(ids, of).is_empty()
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
                .any(|way| crest.is_some() && way.required_crest == crest)
                || !catalog.passive_combo_hotkey_triggers(ids, of).is_empty(),
        ))
        // The client finds as many targets as the glyph allows, and the server takes them.
        .or(yes(
            "locks",
            skill.locks_on && catalog.passive_lock_on_targets(ids, of) > 0,
        ))
    }

    /// What changes about a strike under some circumstances.
    fn strike(&self, passivity: i32, skill: &PlayerSkill) -> Option<&'static str> {
        let catalog = self.catalog;
        let categories = &skill.categories[..];
        if differs(
            catalog.passive_crit_power_scale(&[passivity], categories),
            1.0,
        ) && strikes(skill)
        {
            return Some("critical power");
        }
        let mut passive = [catalog.conditional_passive(passivity)?];
        let named = [passive[0].skill_category, passive[0].also_category];
        if !named
            .iter()
            .flatten()
            .all(|it| *it == 0 || categories.contains(it))
        {
            return None;
        }
        if matches!(passive[0].condition, 22 | 23 | 36 | 37 | 38) {
            // The abnormality it asks for is there.
            passive[0].condition = 25;
        }
        let sizes = [
            None,
            Some(NpcSize::Small),
            Some(NpcSize::Medium),
            Some(NpcSize::Large),
        ];
        for (at, size) in (0..512).flat_map(|at| sizes.map(|size| (at, size))) {
            let is = |bit: u32| at >> bit & 1 != 0;
            let attack = Attack {
                categories,
                direction: match at & 3 {
                    0 => Direction::Front,
                    1 => Direction::Side,
                    _ => Direction::Back,
                },
                target_size: size,
                target_species: 0,
                target_hp: if is(2) { 0.05 } else { 1.0 },
                own_hp: if is(3) { 0.05 } else { 1.0 },
                target_enraged: is(4),
                target_has_aggro_on_self: is(5),
                target_in_reaction: is(6),
                target_down: is(6) && is(8),
                target_airborne: is(7),
                critical: true,
                weak_side: false,
            };
            let critical = conditions::critical_chance(&passive, &attack);
            if strikes(skill) && conditions::ep_attack(&passive, &attack) > 0.0 {
                return Some("EP attack");
            }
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

#[tokio::test(start_paused = true)]
#[ignore = "requires a local GF catalog"]
async fn every_glyph_of_the_client_changes_something_but_the_known_ones() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
    });
    let catalog = Arc::new(RuntimeCatalog::load(&path).unwrap());
    let (mut found, mut without) = (std::collections::BTreeMap::new(), BTreeSet::new());
    for number in 0..13 {
        let crests = catalog.class_crests(number);
        let skills: Vec<_> = catalog.combat.class_skills(number).collect();
        let ids: Vec<i32> = crests.iter().map(|crest| crest.passivity_id).collect();
        let mut subject = Subject::new(&catalog, number).await;
        let class = Class {
            catalog: &catalog,
            trials: subject.tries(&ids, &skills).await,
            skills,
            brought: Vec::new(),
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

#[tokio::test(start_paused = true)]
#[ignore = "requires a local GF catalog"]
async fn every_perk_of_the_client_changes_something_but_the_known_ones() {
    let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
    let path = path.unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
    });
    let catalog = Arc::new(RuntimeCatalog::load(&path).unwrap());
    let mut without = BTreeSet::new();
    let mut found = std::collections::BTreeMap::new();
    for number in 0..13 {
        let mut class = Class {
            catalog: &catalog,
            skills: catalog.combat.class_skills(number).collect(),
            brought: Vec::new(),
            trials: HashMap::new(),
        };
        let perks = catalog.ep().perks.iter();
        let perks: Vec<_> = perks
            .filter(|perk| perk.character_class.is_none_or(|of| of == number))
            .collect();
        let first = perks.iter().flat_map(|perk| &perk.levels[0].passivities);
        let first: Vec<i32> = first.copied().collect();
        for skill in &class.skills {
            let cast = catalog.passive_skill_abnormality_triggers(&first, &skill.categories);
            let hit = catalog.passive_on_hit_abnormalities(&first, &skill.categories);
            let brought = cast.iter().chain(&hit).map(|it| it.abnormality);
            class.brought.extend(brought);
        }
        class.brought.sort_unstable();
        class.brought.dedup();
        // The levels between differ from these in their numbers only.
        let steps =
            |perk: &tera_datacenter::EpPerk| BTreeSet::from([0, perk.levels.len() - 1]).into_iter();
        let named = perks.iter().flat_map(|perk| {
            let levels = steps(perk).map(|level| &perk.levels[level]);
            levels.flat_map(|level| level.passivities.iter().copied())
        });
        let named: Vec<i32> = named.collect();
        let mut subject = Subject::new(&catalog, number).await;
        class.trials = subject.tries(&named, &class.skills).await;
        for perk in perks {
            for level in steps(perk) {
                let step = &perk.levels[level];
                for (&passivity, effect) in step.passivities.iter().zip(&step.effects) {
                    match class.passivity_effect(passivity, None) {
                        Some(what) => *found.entry(what).or_insert(0) += 1,
                        None => {
                            without.insert(effect.passivity);
                        }
                    }
                }
            }
        }
    }
    println!("{found:?}");
    let known: BTreeSet<_> = PERKS_WITHOUT_EFFECT.iter().copied().collect();
    let new: Vec<_> = without.difference(&known).collect();
    let works: Vec<_> = known.difference(&without).collect();
    assert!(
        new.is_empty() && works.is_empty(),
        "nothing: {new:?}; works now: {works:?}"
    );
}
