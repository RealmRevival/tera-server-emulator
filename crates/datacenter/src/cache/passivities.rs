// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities: their catalog entries and lookups.

use super::*;

/// What passivities make of the reach of a skill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkillReach {
    pub scale: f32,
    pub added: f32,
}

impl Default for SkillReach {
    fn default() -> Self {
        Self {
            scale: 1.0,
            added: 0.0,
        }
    }
}

impl SkillReach {
    /// How far something reaches that is authored with `range`; what has none gets none.
    pub fn of(self, range: f32) -> f32 {
        if range > 0.0 {
            range * self.scale + self.added
        } else {
            range
        }
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Passivity {
    pub(crate) id: i32,
    pub(crate) r#type: i32,
    pub(crate) method: i32,
    /// Exact for the IDs of abnormalities too, which `f32` rounds.
    pub(crate) value: f64,
    #[serde(default)]
    pub(crate) kind: i32,
    pub(crate) condition: i32,
    #[serde(default)]
    /// Exact for the IDs of abnormalities.
    pub(crate) condition_value: f64,
    #[serde(default)]
    pub(crate) mob_size: Option<crate::PassiveTarget>,
    /// It works against this kind of creature alone; 0 for any.
    #[serde(default)]
    pub(crate) species: i32,
    #[serde(default)]
    pub(crate) needed_abnormality: Option<u32>,
    #[serde(default)]
    pub(crate) abnormality_kind: i32,
    #[serde(default)]
    pub(crate) abnormality_category: i32,
    #[serde(default)]
    pub(crate) tick_interval: u32,
    #[serde(default)]
    pub(crate) balanced: bool,
    #[serde(default)]
    pub(crate) once: bool,
    #[serde(default)]
    pub(crate) skill_category: Option<i32>,
    /// A second category the skill has to have as well.
    #[serde(default)]
    pub(crate) also_category: Option<i32>,
    #[serde(default = "default_prob")]
    pub(crate) prob: f32,
    /// Skills the client replaces with `replacement_skill` while the passivity works.
    #[serde(default)]
    pub(crate) replaced_skills: Vec<u32>,
    #[serde(default)]
    pub(crate) replacement_skill: Option<u32>,
    /// Seconds until it ends on an item; 0 for good.
    #[serde(default)]
    pub(crate) lasts_s: u32,
    /// Skills of this category cannot be used.
    #[serde(default)]
    pub(crate) banned_category: Option<i32>,
}

impl Passivity {
    /// Whether it works for a skill with `categories`: all it names have to be among them.
    pub(crate) fn for_skill(&self, categories: &[i32]) -> bool {
        let named = [self.skill_category, self.also_category];
        named
            .into_iter()
            .flatten()
            .all(|category| category == 9999 || categories.contains(&category))
    }
}

impl Passivity {
    /// The own hits it answers; `None` for a condition that does not ask for one.
    fn on_hit(&self) -> Option<HitCondition> {
        (21..=38).contains(&self.condition).then_some(HitCondition {
            condition: self.condition,
            value: self.condition_value,
            target: self.mob_size,
            kill: matches!(self.r#type, 185 | 186),
        })
    }
}

fn default_prob() -> f32 {
    1.0
}

/// A passivity that changes damage or critical hits only when its condition holds
/// (`Passive@condition`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConditionalPassive {
    /// `103` reactions taken, `153` reactions caused, `154` landing of own abnormalities, `105`
    /// chance to be struck critically, `111` damage of critical hits taken, `102` damage taken, `152` damage dealt, `161` skill power, `155` critical chance, `179`
    /// critical chance against airborne targets, `167` critical power, `113` PvP defence, `176`
    /// PvP attack, `181` attack of EP perks. Against one species: `1101` and `1102` physical and
    /// magical attack, `1005` and `1006` such critical power, `116` and `117` such defence.
    pub kind: u16,
    /// `2` adds the value, `3` is a share (`value − 1`).
    pub method: u8,
    pub value: f32,
    pub condition: i32,
    pub condition_value: f64,
    pub mob_size: Option<crate::PassiveTarget>,
    /// The species it is limited to (`NpcTemplate::species`), 0 for none.
    pub species: i32,
    /// The skill category the effect is limited to, when any (`9999` and `0` mean any).
    pub skill_category: Option<i32>,
    /// A second one the skill has to have as well.
    pub also_category: Option<i32>,
    /// The chance to work, rolled for each struck target.
    pub prob: f32,
}

/// A passivity's change to abnormalities its holder receives, limited to a kind or category
/// unless they are zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReceivedAbnormality {
    pub kind: i32,
    pub category: i32,
    pub share: f64,
}

/// What passivities make of the costs of a skill.
#[derive(Clone, Debug, PartialEq)]
pub struct SkillCosts {
    /// Multiplier of the cooldown (71).
    pub cooldown: f64,
    /// Added to the MP cost (72).
    pub mp: i32,
    /// Multiplier of the MP cost (72).
    pub mp_scale: f64,
    /// Multiplier of an HP cost that is a share of the maximum (73).
    pub hp: f64,
    /// Added to the stamina cost (82).
    pub stamina: i32,
    /// Chances to pay no MP (211); each passivity rolls for itself.
    pub free_mp: Vec<f32>,
    /// Chances to start no cooldown (212).
    pub no_cooldown: Vec<f32>,
}

/// The authored decimals of a value, without the error single precision adds.
fn decimals(value: f64) -> f64 {
    (value * 1e6).round() / 1e6
}

/// HP (51) or MP (52) a passivity gives back at intervals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PassiveRegeneration {
    pub passivity: i32,
    pub hp: bool,
    /// `2` gives the value, `3` that share of the maximum.
    pub method: i32,
    pub value: f32,
    /// Seconds from one gain to the next.
    pub interval: u32,
    /// Works only below this share of the maximum HP.
    pub below: Option<f32>,
}

impl PassiveRegeneration {
    /// What a character with `max` HP or MP gets each time.
    pub fn amount(&self, max: i64) -> i64 {
        let value = decimals(f64::from(self.value));
        if self.method == 3 {
            (max as f64 * value) as i64
        } else {
            value as i64
        }
    }
}

/// Damage a struck character throws back (203).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reflection {
    /// The attackers it works against, when not all.
    pub from: Option<crate::PassiveTarget>,
    /// Share of the damage taken.
    pub share: f32,
}

/// Which own hits a passivity answers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitCondition {
    /// `Passive@condition`, 21 to 38; 25 takes every hit.
    pub condition: i32,
    pub value: f64,
    /// The struck creatures it works on, when not all.
    pub target: Option<crate::PassiveTarget>,
    /// Only a hit that kills counts.
    pub kill: bool,
}

/// Time a landed hit takes off the cooldowns of other skills (182, 192, 195, 196; 185 only for
/// one that kills).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CooldownCut {
    pub passivity: i32,
    /// Category of the skills it shortens.
    pub category: i32,
    pub milliseconds: u32,
    pub when: HitCondition,
    /// It works once for each use of the skill, however many it strikes (192, 195).
    pub once: bool,
}

/// Multipliers of what a skill summons (227).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SummonBonus {
    pub damage: f64,
    pub defence: f64,
    pub duration: f64,
    /// What it carries from the start; 0 for none.
    pub abnormalities: [u32; 3],
}

impl Default for SummonBonus {
    fn default() -> Self {
        Self {
            damage: 1.0,
            defence: 1.0,
            duration: 1.0,
            abnormalities: [0; 3],
        }
    }
}

impl SkillCosts {
    /// What a skill with an MP cost of `base` costs: the flat change first, then the share.
    pub fn mp_cost(&self, base: i32) -> i32 {
        (f64::from(base.saturating_add(self.mp)) * decimals(self.mp_scale)) as i32
    }
}

/// HP (158) or MP (159) a landed hit gives back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitRestore {
    pub passivity: i32,
    pub hp: bool,
    /// `2` gives the value, `3` the share `value − 1` of the maximum.
    pub method: i32,
    pub value: f32,
    /// The struck targets share the gain.
    pub balanced: bool,
    /// Counts once per struck target and skill use.
    pub once: bool,
    pub when: HitCondition,
}

/// HP or MP that a skill gives back once for each use, by a passivity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UseRestore {
    pub passivity: i32,
    /// HP for a use that strikes something (226), otherwise MP for every use (232).
    pub hp: bool,
    /// A share of the maximum, or points.
    pub share: bool,
    pub value: f64,
}

impl UseRestore {
    pub fn amount(&self, max: i64) -> i64 {
        // Shares are decimals in single precision; 0.004 of 100,000 is 400.
        let amount = if self.share {
            max as f64 * decimals(self.value) + 1e-6
        } else {
            self.value
        };
        amount.trunc() as i64
    }
}

impl HitRestore {
    /// What one struck target of `targets` gives a character with `max` HP or MP.
    pub fn amount(&self, max: i64, targets: u32) -> i64 {
        let value = f64::from(self.value);
        let mut amount = if self.method == 3 {
            max as f64 * decimals(value - 1.0)
        } else {
            value
        };
        if self.balanced {
            amount /= f64::from(targets.max(1));
        }
        if self.hp {
            amount.trunc() as i64
        } else {
            amount.round() as i64
        }
    }
}

impl RuntimeCatalog {
    /// `passivities` without those whose kind above 0 an earlier one already has. Passivities of
    /// kind 0 all count, however often they come.
    pub fn first_of_each_kind(&self, passivities: impl IntoIterator<Item = i32>) -> Vec<i32> {
        let mut kinds = HashSet::new();
        passivities
            .into_iter()
            .filter(|id| {
                self.passivities
                    .get(id)
                    .is_none_or(|effect| effect.kind <= 0 || kinds.insert(effect.kind))
            })
            .collect()
    }

    /// The type and value of a passivity, by which players look for items.
    pub fn passivity_value(&self, id: i32) -> Option<(i32, f32)> {
        let passivity = self.passivities.get(&id)?;
        Some((passivity.r#type, passivity.value as f32))
    }

    /// The stat change passivity `id` applies to a character of `level`: unconditional or limited
    /// to a level (condition 2 up to it, 3 from it), not limited to a skill category, on a
    /// creature stat (types 1-9, 17-19, 168 and 1001-1010) with method 1, 2 or 3.
    ///
    /// The returned `kind` is in abnormality numbering, which the stat engine reads: passive
    /// run speed (5) stays 5, combat speed (17) becomes 25 and peace speed (18) becomes 27,
    /// mapping to the same stats. Heal power (168) is authored with
    /// condition 25 (on cast) and always feeds the character's heal stat.
    pub fn passive_stat_effect(&self, id: i32, level: i32) -> Option<crate::StatEffect> {
        let effect = self.passivities.get(&id)?;
        let kind = match effect.r#type {
            kind @ (1..=9 | 14..=16 | 19 | 20 | 21 | 168 | 1001..=1010) => kind,
            17 => 25,
            18 => 27,
            25 => 24,
            _ => return None,
        };
        let condition_ok = match effect.condition {
            0 => true,
            2 => f64::from(level) <= effect.condition_value,
            3 => f64::from(level) >= effect.condition_value,
            25 => effect.r#type == 168,
            // Critical resistance works when its owner is hit, as it does anyway.
            15 => effect.r#type == 7,
            _ => false,
        };
        (condition_ok
            && effect.species == 0
            && effect.skill_category.is_none()
            && (1..=3).contains(&effect.method)
            && effect.value.is_finite())
        .then_some(crate::StatEffect {
            kind: kind as u16,
            method: effect.method as u8,
            value: effect.value as f32,
            stat_link: None,
        })
    }

    /// What the skills a guild has `learned` give it of `effect`; a higher rank counts instead of
    /// the lower ones.
    pub fn guild_effect(&self, effect: crate::GuildEffect, learned: &[i32]) -> u32 {
        let perks = self.guild_rules.current_perks(learned);
        perks
            .filter_map(|perk| self.passivities.get(&perk.id))
            .filter(|passivity| passivity.r#type == effect as i32)
            .map(|passivity| passivity.value.max(0.0) as u32)
            .sum()
    }

    /// What `passivities` add to the speed of a mount (type 249).
    pub fn passive_mount_speed(&self, passivities: &[i32]) -> i32 {
        let known = passivities.iter().filter_map(|id| self.passivities.get(id));
        let faster = known.filter(|effect| effect.r#type == 249 && effect.method == 2);
        faster.map(|effect| effect.value.round() as i32).sum()
    }

    /// The stat (1007 to 1010) and the flat change of it that passivity `id` gives the hits of a
    /// skill with `categories` alone (condition 25).
    pub fn passive_strike_stat(&self, id: i32, categories: &[i32]) -> Option<(u16, f64)> {
        self.matching(&[id], categories)
            .find(|effect| {
                matches!(effect.r#type, 1007..=1010) && effect.method == 2 && effect.condition == 25
            })
            .map(|effect| (effect.r#type as u16, effect.value))
    }

    /// How long the etching `item` lasts on gear, in seconds; `None` for good.
    pub fn etching_time(&self, item: u32) -> Option<u32> {
        let effects = tera_assets::etching_passivities(item).iter();
        let times = effects.filter_map(|id| Some(self.passivities.get(id)?.lasts_s));
        times.filter(|&time| time > 0).min()
    }

    /// The abnormality the owner of passivity `id` has to carry for it to work, such as a
    /// Warrior stance.
    pub fn passivity_needs(&self, id: i32) -> Option<u32> {
        self.passivities.get(&id)?.needed_abnormality
    }

    /// Passivity `id` when it changes damage or critical hits under a condition: damage taken
    /// (102) or damage dealt (152) as a share (method 3), skill power (161) as a share whatever
    /// its method, critical chance (155, 179; 105 for hits taken, which method 2 may lower) and
    /// the chance of reactions (103 taken, 153 dealt) and of the character's own abnormalities
    /// (154) added (method 2) or as a share, critical power (167, and 111 for hits taken; method
    /// 2), or PvP defence and attack points (113 and 176, method 2; the server ignores their
    /// method 3).
    pub fn conditional_passive(&self, id: i32) -> Option<crate::ConditionalPassive> {
        let effect = self.passivities.get(&id)?;
        let valid = match effect.r#type {
            102 | 152 | 178 => effect.method == 3,
            111 | 113 | 167 | 176 | 181 => effect.method == 2,
            116 | 117 | 1005 | 1006 | 1101 | 1102 => effect.method == 2 && effect.species > 0,
            103 | 105 | 153 | 154 | 155 | 161 | 179 => matches!(effect.method, 2 | 3),
            _ => false,
        };
        let lowers = effect.r#type == 105 && effect.method == 2;
        (valid && effect.value.is_finite() && (effect.value > 0.0 || lowers)).then_some(
            crate::ConditionalPassive {
                kind: effect.r#type as u16,
                method: effect.method as u8,
                value: effect.value as f32,
                condition: effect.condition,
                condition_value: effect.condition_value,
                mob_size: effect.mob_size,
                species: effect.species,
                skill_category: effect.skill_category.filter(|&c| c != 9999),
                also_category: effect.also_category,
                prob: effect.prob,
            },
        )
    }

    /// Skill categories whose cooldown a cast with `categories` may end, each with its chance
    /// (`SkillCooldownReset`, e.g. Valkyrie `94002`: Slash 4th hit resets Leaping Slash `13006`).
    pub fn passive_cooldown_reset_categories(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<(i32, f32)> {
        self.matching(passivities, categories)
            .filter(|effect| effect.r#type == 76 && effect.skill_category.is_some())
            .map(|effect| (effect.value.round_ties_even() as i32, effect.prob))
            .filter(|&(category, _)| category > 0)
            .collect()
    }

    /// What `passivities` make of the costs of a skill with `categories`.
    pub fn passive_skill_costs(&self, passivities: &[i32], categories: &[i32]) -> SkillCosts {
        let mut costs = SkillCosts {
            cooldown: self.summed_shares(71, Some(0), passivities, categories),
            mp: 0,
            mp_scale: self.summed_shares(72, Some(0), passivities, categories),
            // 221 is that of skills whose charge costs HP.
            hp: self.summed_shares(73, Some(0), passivities, categories)
                * self.summed_shares(221, Some(0), passivities, categories),
            stamina: 0,
            free_mp: Vec::new(),
            no_cooldown: Vec::new(),
        };
        for effect in self.matching(passivities, categories) {
            if effect.condition != 0 {
                continue;
            }
            let whole = effect.value.round_ties_even() as i32;
            match (effect.r#type, effect.method) {
                (72, 2) => costs.mp = costs.mp.saturating_add(whole),
                (82, 2) => costs.stamina = costs.stamina.saturating_add(whole),
                (211, _) => costs.free_mp.push(effect.prob),
                (212, _) => costs.no_cooldown.push(effect.prob),
                _ => {}
            }
        }
        costs
    }

    /// The passivities that work for a skill with `categories`.
    pub(super) fn matching(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> impl Iterator<Item = &Passivity> {
        passivities
            .iter()
            .filter_map(|id| self.passivities.get(id))
            .filter(|effect| effect.value.is_finite() && effect.for_skill(categories))
    }

    /// Factor on the resistance against staggers and knockdowns while a skill runs (type 74).
    pub fn passive_skill_resistance(&self, passivities: &[i32]) -> f64 {
        self.summed_shares(74, Some(0), passivities, &[])
    }

    /// Speed multiplier of a skill with `categories` (type 218).
    pub fn passive_skill_speed(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(218, Some(0), passivities, categories)
    }

    /// HP and MP each target struck by a skill with `categories` gives back (158, 159; 186 when it
    /// dies).
    pub fn passive_hit_restores(&self, passivities: &[i32], categories: &[i32]) -> Vec<HitRestore> {
        self.matching(passivities, categories)
            .filter(|effect| {
                matches!(effect.r#type, 158 | 159 | 186) && matches!(effect.method, 2 | 3)
            })
            .filter_map(|effect| {
                Some(HitRestore {
                    passivity: effect.id,
                    hp: effect.r#type != 159,
                    method: effect.method,
                    value: effect.value as f32,
                    balanced: effect.balanced,
                    once: effect.once,
                    when: effect.on_hit()?,
                })
            })
            .collect()
    }

    /// What passivities make of the strength `own` of a class for debuffs of each property:
    /// weakening (10), periodic damage (11) and stuns (12). Nothing changes that of others.
    pub fn passive_debuff_strength(&self, passivities: &[i32], own: f64) -> [f64; 4] {
        [Some(10), Some(11), Some(12), None].map(|kind| {
            let known = passivities.iter().filter_map(|id| self.passivities.get(id));
            let counts = known.filter(|effect| {
                Some(effect.r#type) == kind && effect.condition == 0 && effect.value.is_finite()
            });
            let added: f64 = counts
                .map(|effect| match effect.method {
                    2 => effect.value,
                    3 => (effect.value - 1.0) * own,
                    _ => 0.0,
                })
                .sum();
            (own + added).max(0.0)
        })
    }

    /// HP (226) or MP (232) that each use of a skill with `categories` gives back once.
    pub fn passive_use_restores(
        &self,
        passivities: &[i32],
        categories: &[i32],
        hp: bool,
    ) -> Vec<UseRestore> {
        let kind = if hp { 226 } else { 232 };
        self.matching(passivities, categories)
            .filter(|effect| effect.r#type == kind && effect.value > 0.0)
            .filter_map(|effect| {
                let share = match (hp, effect.method) {
                    (true, 3) | (false, 2) => true,
                    (true, 2) => false,
                    _ => return None,
                };
                Some(UseRestore {
                    passivity: effect.id,
                    hp,
                    share,
                    value: effect.value,
                })
            })
            .collect()
    }

    /// What `passivities` reflect of the damage their holder takes (203).
    pub fn passive_reflections(&self, passivities: &[i32]) -> Vec<Reflection> {
        self.matching(passivities, &[])
            .filter(|effect| effect.r#type == 203 && effect.condition == 0 && effect.value > 0.0)
            .map(|effect| Reflection {
                from: effect.mob_size,
                share: effect.value as f32,
            })
            .collect()
    }

    /// The passivities among `passivities` that rescue from a fatal hit of a monster (242), each
    /// with the abnormality it brings.
    pub fn passive_rescues(&self, passivities: &[i32]) -> Vec<(i32, u32)> {
        self.matching(passivities, &[])
            .filter(|effect| effect.r#type == 242 && effect.value > 0.0)
            .map(|effect| (effect.id, effect.value as u32))
            .collect()
    }

    /// The passivities among `passivities` that give HP or MP back at intervals (51, 52).
    pub fn passive_regeneration(&self, passivities: &[i32]) -> Vec<PassiveRegeneration> {
        self.matching(passivities, &[])
            .filter(|effect| {
                matches!(effect.r#type, 51 | 52)
                    && matches!(effect.method, 2 | 3)
                    && matches!(effect.condition, 0 | 1)
                    && effect.tick_interval > 0
            })
            .map(|effect| PassiveRegeneration {
                passivity: effect.id,
                hp: effect.r#type == 51,
                method: effect.method,
                value: effect.value as f32,
                interval: effect.tick_interval,
                below: (effect.condition == 1).then_some(effect.condition_value as f32),
            })
            .collect()
    }

    /// Duration multiplier of abnormality `id` when a skill with `categories` puts it on a
    /// target or its own caster (type 163).
    pub fn passive_applied_duration(
        &self,
        passivities: &[i32],
        categories: &[i32],
        id: u32,
    ) -> f64 {
        let share = self.applied_share(163, passivities, categories, id);
        share + self.own_change(2, passivities, categories, id)
    }

    /// Multiplier of the stat changes and periodic effects of abnormality `id` when a skill with
    /// `categories` puts it on a creature (type 162). It works on the authored values, before
    /// their method: 1.1 makes 1.32 of a share of 1.2. One glyph authors method 2 and a value
    /// its text contradicts (31038), so only method 3 counts.
    pub fn passive_applied_strength(
        &self,
        passivities: &[i32],
        categories: &[i32],
        id: u32,
    ) -> f64 {
        let share = self.applied_share(162, passivities, categories, id);
        share + self.own_change(1, passivities, categories, id)
    }

    /// What a passivity that a skill with `categories` starts makes of the strength and the time
    /// of its abnormality `id` (240).
    pub fn passive_own_changes(
        &self,
        passivities: &[i32],
        categories: &[i32],
        id: u32,
    ) -> (f64, f64) {
        let change = |method| 1.0 + self.own_change(method, passivities, categories, id);
        (change(1), change(2).max(0.0))
    }

    /// The share that type 240 adds to abnormality `id` of a skill with `categories`: to its
    /// strength (method 1) or to its time (method 2, in milliseconds).
    fn own_change(&self, method: i32, passivities: &[i32], categories: &[i32], id: u32) -> f64 {
        let kind = self.abnormality_kind(id);
        let changes = self.matching(passivities, categories).filter(|effect| {
            effect.r#type == 240
                && effect.method == method
                && [0, kind].contains(&effect.abnormality_kind)
        });
        if method == 1 {
            return changes.map(|effect| effect.value - 1.0).sum();
        }
        let added: f64 = changes.map(|effect| effect.value).sum();
        let time = self.abnormality_duration(id).unwrap_or(0);
        if added == 0.0 || time == 0 || time >= i32::MAX as u64 {
            return 0.0;
        }
        added / time as f64
    }

    fn applied_share(&self, wanted: i32, passivities: &[i32], categories: &[i32], id: u32) -> f64 {
        let kind = self.abnormality_stats(id).kind;
        let share: f64 = self
            .matching(passivities, categories)
            .filter(|effect| {
                effect.r#type == wanted
                    && effect.method == 3
                    && effect.condition == 25
                    && effect.abnormality_kind != 0
                    && effect.abnormality_kind == kind
            })
            .map(|effect| effect.value - 1.0)
            .sum();
        (1.0 + share).max(0.0)
    }

    /// Duration multiplier of abnormality `id` on a character with `passivities` (type 228,
    /// method 2).
    pub fn passive_received_duration(&self, passivities: &[i32], id: u32) -> f64 {
        let received: Vec<_> = self.received_abnormalities(passivities, 2).collect();
        self.received_factor(&received, id)
    }

    /// Multiplier of the stat changes and periodic effects of abnormality `id` on a character with
    /// `passivities` (type 228, method 1).
    pub fn passive_received_strength(&self, passivities: &[i32], id: u32) -> f64 {
        let received: Vec<_> = self.received_abnormalities(passivities, 1).collect();
        self.received_factor(&received, id)
    }

    /// The cooldowns that the hits of a skill with `categories` shorten (182, 192, 195).
    pub fn passive_cooldown_cuts(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<CooldownCut> {
        self.matching(passivities, categories)
            .filter(|effect| {
                matches!(effect.r#type, 182 | 185 | 192 | 195 | 196) && effect.value > 0.0
            })
            .filter_map(|effect| {
                Some(CooldownCut {
                    passivity: effect.id,
                    category: tera_assets::passivity_cooldown_target(effect.id)?,
                    milliseconds: effect.value as u32,
                    when: effect.on_hit()?,
                    once: matches!(effect.r#type, 192 | 195),
                })
            })
            .collect()
    }

    /// What `passivities` make of the NPC a skill with `categories` summons (227): method 1
    /// raises its damage, 2 its defence and 3 its time.
    pub fn passive_summon_bonus(&self, passivities: &[i32], categories: &[i32]) -> SummonBonus {
        let rate = |method| {
            let sum: f64 = self
                .matching(passivities, categories)
                .filter(|effect| effect.r#type == 227 && effect.method == method)
                .map(|effect| effect.value)
                .sum();
            if sum > -1.0 { 1.0 + sum } else { 1.0 }
        };
        let mut abnormalities = [0; 3];
        let brings = self
            .matching(passivities, categories)
            .filter(|effect| effect.r#type == 227 && effect.method == 4);
        for (place, effect) in abnormalities.iter_mut().zip(brings) {
            *place = effect.value as u32;
        }
        SummonBonus {
            damage: rate(1),
            defence: rate(2),
            duration: rate(3),
            abnormalities,
        }
    }

    /// The passivities that change the strength (method 1), the time (method 2) or the landing
    /// chance (method 3) of abnormalities the character receives (type 228).
    pub fn received_abnormalities(
        &self,
        passivities: &[i32],
        method: i32,
    ) -> impl Iterator<Item = ReceivedAbnormality> {
        // The skill some of them name is the one that brings the abnormality; its kind says
        // the same.
        let held = passivities.iter().filter_map(|id| self.passivities.get(id));
        held.filter(move |effect| {
            effect.r#type == 228 && effect.method == method && effect.condition == 0
        })
        .map(|effect| ReceivedAbnormality {
            kind: effect.abnormality_kind,
            category: effect.abnormality_category,
            share: effect.value - 1.0,
        })
    }

    /// What `received` makes of abnormality `id`.
    pub fn received_factor(&self, received: &[ReceivedAbnormality], id: u32) -> f64 {
        let kind = self.abnormality_stats(id).kind;
        let share: f64 = received
            .iter()
            .filter(|passive| {
                (passive.kind == 0 || passive.kind == kind)
                    && (passive.category == 0
                        || tera_assets::abnormality_in_categories(id, &[passive.category]))
            })
            .map(|passive| passive.share)
            .sum();
        (1.0 + share).max(0.0)
    }

    /// Flat damage reduction while blocking (`DamageReduction`, type 109, condition 16).
    pub fn passive_block_damage_reduction(&self, passivities: &[i32]) -> i64 {
        let mut total = 0_i64;
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::DamageReduction)
                && effect.method == 2
                && effect.condition == 16
                && effect.value.is_finite()
                && effect.value > 0.0
            {
                total = total.saturating_add(effect.value.round() as i64);
            }
        }
        total
    }

    /// The passivities that scale the strikes after a perfect block, with their own factor (type
    /// 252, method 1). Its other form brings an abnormality.
    pub fn passive_strike_back<'a>(
        &'a self,
        passivities: &'a [i32],
    ) -> impl Iterator<Item = (i32, f64)> + 'a {
        let known = |&id: &i32| Some((id, self.passivities.get(&id)?));
        passivities
            .iter()
            .filter_map(known)
            .filter(|(_, effect)| effect.r#type == 252 && effect.method == 1 && effect.value > 0.0)
            .map(|(id, effect)| (id, effect.value))
    }

    /// How much longer after its start a block with a skill of `categories` is perfect, in
    /// milliseconds (type 261).
    pub fn passive_perfect_block_ms(&self, passivities: &[i32], categories: &[i32]) -> u32 {
        self.matching(passivities, categories)
            .filter(|effect| effect.r#type == 261 && effect.method == 2 && effect.value > 0.0)
            .map(|effect| effect.value as u32)
            .sum()
    }

    /// Self-abnormalities triggered when a skill with `categories` blocks an attack (type 210).
    pub fn passive_block_abnormalities(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<PassiveTrigger> {
        self.passive_abnormality_triggers(
            passivities,
            categories,
            tera_assets::effects::PassivityEffectType::BlockTrigger,
            0,
        )
    }

    /// Chained-skill hotkey prompts (`ComboHotkeyTrigger`, type 247) triggered on cast.
    pub fn passive_combo_hotkey_triggers(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<(u32, f32)> {
        self.passive_abnormality_triggers(
            passivities,
            categories,
            tera_assets::effects::PassivityEffectType::ComboHotkeyTrigger,
            0,
        )
        .into_iter()
        .map(|trigger| (trigger.abnormality, trigger.chance))
        .collect()
    }

    fn passive_abnormality_triggers(
        &self,
        passivities: &[i32],
        categories: &[i32],
        wanted: tera_assets::effects::PassivityEffectType,
        condition: i32,
    ) -> Vec<PassiveTrigger> {
        let mut out = Vec::new();
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type) == Some(wanted)
                && effect.condition == condition
                && effect.value.is_finite()
                && effect.value > 0.0
                && (condition == 25 || effect.skill_category.is_some())
                && effect.for_skill(categories)
            {
                let abn_id = effect.value.round_ties_even() as u32;
                if abn_id > 0 {
                    out.push(PassiveTrigger {
                        passivity: effect.id,
                        event: wanted,
                        abnormality: abn_id,
                        chance: effect.prob.clamp(0.0, 1.0),
                        condition: effect.condition,
                        condition_value: effect.condition_value,
                        other: effect.mob_size,
                        skill: [effect.skill_category, effect.also_category],
                        once: effect.once,
                    });
                }
            }
        }
        out
    }

    /// Class resource / stamina recovered per hit (`StaminaRecoveryOnHit`, type 183).
    pub fn passive_stamina_on_hit(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<(HitCondition, i32)> {
        self.matching(passivities, categories)
            .filter(|effect| {
                effect.r#type == 183 && effect.method == 2 && effect.skill_category.is_some()
            })
            .filter_map(|effect| Some((effect.on_hit()?, effect.value.round_ties_even() as i32)))
            .collect()
    }

    /// Critical power multiplier for specific skill categories (`CritPowerScale`, type 194).
    pub fn passive_crit_power_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        let mut mul = 1.0;
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::CritPowerScale)
                && effect.method == 3
                && effect.value.is_finite()
                && effect.value > 0.0
                && effect.skill_category.is_some()
                && effect.for_skill(categories)
            {
                mul *= effect.value;
            }
        }
        mul
    }

    /// Runemark / weak-point stacks added on hit (`RunemarkOrEdgeStack`, type 193).
    pub fn passive_weak_point_gain(
        &self,
        passivities: &[i32],
        categories: &[i32],
        target_size: Option<crate::NpcSize>,
    ) -> u32 {
        let mut gain = 0_u32;
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::RunemarkOrEdgeStack)
                && effect.value.is_finite()
                && effect.value > 0.0
                && effect
                    .mob_size
                    .is_none_or(|wanted| wanted.includes(target_size))
                && effect.skill_category.is_some()
                && effect.for_skill(categories)
            {
                gain = gain.saturating_add(effect.value.round_ties_even() as u32);
            }
        }
        gain
    }

    /// Abnormalities a hit puts on its target (`LinkedEffect`, type 156). Those of PvP gear need
    /// a player ([`PassiveTrigger::other`]).
    pub fn passive_target_abnormalities_on_hit(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<PassiveTrigger> {
        let events = [tera_assets::effects::PassivityEffectType::LinkedEffect];
        let mut triggers = self.passive_triggers(passivities, categories, &events);
        triggers.retain(|trigger| (21..=38).contains(&trigger.condition));
        triggers
    }

    /// What passivities make of the reach of a skill with `categories`: a share (77, method 3)
    /// and units on top (77 and 217, method 2). 25 units are a metre.
    pub fn passive_skill_reach(&self, passivities: &[i32], categories: &[i32]) -> SkillReach {
        let mut reach = SkillReach::default();
        for effect in self.matching(passivities, categories) {
            let named = effect.skill_category.is_some();
            if !named || effect.condition != 0 || !effect.value.is_finite() || effect.value <= 0.0 {
                continue;
            }
            match (effect.r#type, effect.method) {
                (77, 3) => reach.scale *= effect.value as f32,
                (77 | 217, 2) => reach.added += effect.value as f32,
                _ => {}
            }
        }
        reach
    }

    /// Threat multiplier for matching skill categories (`SkillThreatScale`, type 164).
    pub fn passive_skill_threat_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(164, Some(25), passivities, categories)
    }

    /// What passivities make of the healing by an own skill with `categories`: the skill's (165)
    /// and the healed character's (110) share one sum.
    pub fn passive_own_healing(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        let received = self.summed_shares(110, Some(15), passivities, categories);
        (self.passive_skill_heal_scale(passivities, categories) + received - 1.0).max(0.0)
    }

    /// The share of the healing by anybody's skill that passivities add for the healed character
    /// (110): `1 + Σ (value − 1)`. None of them names a skill.
    pub fn passive_healing_received(&self, passivities: &[i32]) -> f64 {
        self.summed_shares(110, Some(15), passivities, &[])
    }

    /// Multiplier of the heal power for skills with `categories` (169).
    pub fn passive_heal_power_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(169, Some(25), passivities, categories)
    }

    /// The share of its time that gathering with `skill` saves by talents of a race (65) and
    /// accessories (67): the sum of `1 − value`.
    pub fn passive_gathering_share(&self, passivities: &[i32], skill: Option<i32>) -> f64 {
        let known = passivities.iter().filter_map(|id| self.passivities.get(id));
        let faster = known.filter(|effect| {
            effect.method == 3
                && match effect.r#type {
                    65 => effect.condition == 42 && skill == Some(effect.condition_value as i32),
                    67 => effect.condition == 0,
                    _ => false,
                }
        });
        faster.map(|effect| 1.0 - effect.value).sum()
    }

    /// Multiplier that passivities of `kind` give something outside of fights: `1 + Σ (value − 1)`.
    pub fn passive_share(
        &self,
        passivities: &[i32],
        kind: tera_assets::effects::PassivityEffectType,
    ) -> f64 {
        self.summed_shares(kind.id(), Some(0), passivities, &[])
    }

    /// Multiplier of the time that work of `profession` takes (204): `1 + Σ (value − 1)`. Talents
    /// of a race name a profession, cards none.
    pub fn passive_crafting_time(&self, passivities: &[i32], profession: i32) -> f64 {
        let kind = tera_assets::effects::PassivityEffectType::CraftingTime.id();
        let known = passivities.iter().filter_map(|id| self.passivities.get(id));
        let faster = known.filter(|effect| {
            effect.r#type == kind
                && effect.method == 3
                && match effect.condition {
                    0 => true,
                    1 => effect.condition_value as i32 == profession,
                    _ => false,
                }
        });
        let sum: f64 = faster.map(|effect| effect.value - 1.0).sum();
        (1.0 + sum).max(0.0)
    }

    /// `1 + Σ (value − 1)` of the method 3 passivities of one type for a skill: shares of the
    /// same effect add up instead of multiplying.
    fn summed_shares(
        &self,
        kind: i32,
        condition: Option<i32>,
        passivities: &[i32],
        categories: &[i32],
    ) -> f64 {
        let sum: f64 = passivities
            .iter()
            .filter_map(|id| self.passivities.get(id))
            .filter(|effect| {
                effect.r#type == kind
                    && effect.method == 3
                    && condition.is_none_or(|wanted| effect.condition == wanted)
                    && effect.value.is_finite()
                    && effect.value > 0.0
                    && effect.for_skill(categories)
            })
            .map(|effect| effect.value - 1.0)
            .sum();
        (1.0 + sum).max(0.0)
    }

    /// What passivities add to the share that a skill keeps against several targets (type 229,
    /// method 1). Method 3 stands only in glyphs of Mindblast, which deals no damage.
    pub fn passive_target_count_bonus(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        passivities
            .iter()
            .filter_map(|id| self.passivities.get(id))
            .filter(|effect| {
                effect.r#type == 229
                    && effect.method == 1
                    && effect.value.is_finite()
                    && effect.skill_category.is_some()
                    && effect.for_skill(categories)
            })
            .map(|effect| effect.value)
            .sum()
    }

    /// Extra Edge a landed hit of matching skill categories adds (type 171, method 2).
    pub fn passive_edge_bonus(&self, passivities: &[i32], categories: &[i32]) -> i32 {
        passivities
            .iter()
            .filter_map(|id| self.passivities.get(id))
            .filter(|effect| {
                effect.r#type == 171
                    && effect.method == 2
                    && effect.value.is_finite()
                    && effect.skill_category.is_some()
                    && effect.for_skill(categories)
            })
            .map(|effect| effect.value as i32)
            .sum()
    }

    /// Multiplier of the power an Edge explosion adds to matching skill categories (type 172,
    /// method 1).
    pub fn passive_edge_explosion_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        let shares: f64 = passivities
            .iter()
            .filter_map(|id| self.passivities.get(id))
            .filter(|effect| {
                effect.r#type == 172
                    && effect.method == 1
                    && effect.value.is_finite()
                    && effect.for_skill(categories)
            })
            .map(|effect| effect.value - 1.0)
            .sum();
        (1.0 + shares).max(0.0)
    }

    /// Multiplier on the MP a landed hit of matching skill categories restores (type 213).
    pub fn passive_mp_on_hit_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(213, None, passivities, categories)
    }

    /// Multiplier on the class resource that hits of a skill give (type 231).
    pub fn passive_stamina_on_hit_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.unlimited_shares(231, 0, passivities, categories)
    }

    /// Multiplier on the class resource that a skill gives its caster by itself (type 177).
    pub fn passive_stamina_given_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.unlimited_shares(177, 25, passivities, categories)
    }

    /// [`Self::summed_shares`] without those limited to players or monsters: a gain does not
    /// know its target.
    fn unlimited_shares(
        &self,
        kind: i32,
        condition: i32,
        passivities: &[i32],
        categories: &[i32],
    ) -> f64 {
        let limited = |id: &i32| {
            let effect = self.passivities.get(id);
            effect.is_some_and(|effect| effect.mob_size.is_some())
        };
        let mut open = passivities.to_vec();
        open.retain(|id| !limited(id));
        self.summed_shares(kind, Some(condition), &open, categories)
    }

    /// Multiplier on the speed at which a skill charges (type 220).
    pub fn passive_charge_speed(
        &self,
        passivities: &[i32],
        categories: &[i32],
        holds: impl Fn(i32, f64) -> bool,
    ) -> f64 {
        let shares: f64 = self
            .matching(passivities, categories)
            .filter(|effect| effect.r#type == 220 && effect.method == 3 && effect.value > 0.0)
            .filter(|effect| holds(effect.condition, effect.condition_value))
            .map(|effect| effect.value - 1.0)
            .sum();
        (1.0 + shares).max(0.0)
    }

    /// Whether a charge with `categories` leaves its caster its full speed (type 219).
    pub fn passive_unhindered_charge(&self, passivities: &[i32], categories: &[i32]) -> bool {
        self.matching(passivities, categories)
            .any(|effect| effect.r#type == 219 && effect.skill_category.is_some())
    }

    /// Multiplier on the damage taken while a skill with `categories` runs (type 75). The first
    /// passivity for the first of its categories counts; they do not add up.
    pub fn passive_damage_while_casting(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        let of = |category: &i32| {
            let effects = passivities.iter().filter_map(|id| self.passivities.get(id));
            effects
                .filter(|effect| {
                    effect.r#type == 75
                        && effect.method == 3
                        && effect.value.is_finite()
                        && effect.value >= 0.0
                })
                .find(|effect| effect.skill_category == Some(*category))
        };
        let found = categories.iter().find_map(of);
        found.map_or(1.0, |effect| effect.value)
    }

    /// Targets added to those a skill can lock on (type 216). The client picks them.
    pub fn passive_lock_on_targets(&self, passivities: &[i32], categories: &[i32]) -> i32 {
        self.matching(passivities, categories)
            .filter(|effect| effect.r#type == 216)
            .map(|effect| effect.value.round_ties_even() as i32)
            .sum()
    }

    /// Added to the maximum of the class resource (type 26, method 2).
    pub fn passive_max_stamina(&self, passivities: &[i32]) -> i32 {
        let effects = passivities.iter().filter_map(|id| self.passivities.get(id));
        effects
            .filter(|effect| effect.r#type == 26 && effect.method == 2 && effect.condition == 0)
            .map(|effect| effect.value.round_ties_even() as i32)
            .sum()
    }

    /// The shares of the maximum MP that an attack blocked with a skill of `categories` gives
    /// back (type 210, method 2). Its other form gives an abnormality
    /// ([`Self::passive_block_abnormalities`]).
    pub fn passive_block_mp(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.matching(passivities, categories)
            .filter(|effect| effect.r#type == 210 && effect.method == 2 && effect.value > 0.0)
            .map(|effect| effect.value)
            .sum()
    }

    /// Multiplier of what overcharging adds to a skill with `categories` (type 222).
    pub fn passive_overcharge_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(222, Some(0), passivities, categories)
    }

    /// Multiplier on the damage of a fall (type 223).
    pub fn passive_fall_damage(&self, passivities: &[i32]) -> f64 {
        self.summed_shares(223, Some(0), passivities, &[])
    }

    /// Multiplier of the MP that skills give (type 166).
    pub fn passive_skill_mp_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(166, Some(25), passivities, categories)
    }

    /// The share of HP and MP that whom a skill with `categories` raises gets up with, instead of
    /// the skill's own (type 174, method 3).
    pub fn passive_resurrection_share(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Option<f64> {
        self.matching(passivities, categories)
            .filter(|effect| effect.r#type == 174 && effect.method == 3 && effect.condition == 25)
            .map(|effect| effect.value.clamp(0.0, 1.0))
            .reduce(f64::max)
    }

    /// Heal multiplier for matching skill categories (`SkillHealScale`, type 165).
    pub fn passive_skill_heal_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(165, Some(25), passivities, categories)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_add_to_what_shortens_work() {
        use tera_assets::effects::PassivityEffectType as Effect;
        let mut catalog = RuntimeCatalog::default();
        // The talent of humans for processing, a card for all professions, two for plants and
        // ore, and two for fishing.
        for (id, kind, value, condition, of) in [
            (1, 204, 0.9, 1, 22.0),
            (2, 204, 0.97, 0, 0.0),
            (3, 65, 0.954, 42, 1.0),
            (4, 65, 0.928, 42, 2.0),
            (5, 258, 0.95, 0, 0.0),
            (6, 258, 0.97, 0, 0.0),
        ] {
            let mut effect = passive(id, kind, 3, value, condition, None);
            effect.condition_value = of;
            catalog.passivities.insert(id, effect);
        }
        let all = [1, 2, 3, 4, 5, 6];
        for (made, wanted) in [
            (catalog.passive_crafting_time(&all, 22), 0.87),
            (catalog.passive_crafting_time(&all, 5), 0.97),
            (catalog.passive_gathering_share(&all, Some(1)), 0.046),
            (catalog.passive_gathering_share(&all, Some(2)), 0.072),
            (catalog.passive_share(&all, Effect::BiteTime), 0.92),
            (catalog.passive_share(&all, Effect::PolishingExpGain), 1.0),
        ] {
            assert!((made - wanted).abs() < 1e-6, "{made} is not {wanted}");
        }
    }

    /// A bonus against one species is no stat of its own, which would count against everybody.
    #[test]
    fn bonuses_against_a_species_stay_out_of_the_stats() {
        let mut catalog = RuntimeCatalog::default();
        for (id, kind, condition, species) in [
            (1, 1005, 0, 8),
            (2, 1005, 0, 0),
            (3, 1101, 25, 8),
            (4, 1101, 25, 0),
        ] {
            let effect = Passivity {
                id,
                r#type: kind,
                method: 2,
                value: 0.5,
                condition,
                species,
                ..Default::default()
            };
            catalog.passivities.insert(id, effect);
        }
        let stats = [1, 2, 3, 4].map(|id| catalog.passive_stat_effect(id, 60).is_some());
        assert_eq!(stats, [false, true, false, false]);
        let against = [1, 2, 3, 4].map(|id| catalog.conditional_passive(id).map(|it| it.species));
        assert_eq!(against, [Some(8), None, Some(8), None]);
    }

    fn passive(
        id: i32,
        r#type: i32,
        method: i32,
        value: f32,
        condition: i32,
        skill_category: Option<i32>,
    ) -> Passivity {
        Passivity {
            id,
            r#type,
            method,
            value: f64::from(value),
            condition,
            condition_value: 0.0,
            skill_category,
            prob: 1.0,
            ..Passivity::default()
        }
    }

    #[test]
    fn jewels_and_races_change_the_odds_of_debuffs() {
        let mut catalog = RuntimeCatalog::default();
        // Cruel, twice, and an Aman's talent against periodic damage.
        for (id, kind, method, value) in [
            (1, 10, 3, 1.05),
            (2, 10, 3, 1.05),
            (3, 12, 2, 5.0),
            (19_401, 15, 2, 10.0),
        ] {
            let effect = passive(id, kind, method, value, 0, None);
            catalog.passivities.insert(id, effect);
        }
        let near = |value: f64, wanted: f64| assert!((value - wanted).abs() < 1e-4, "{value}");
        let [weakening, periodic, stun, other] = catalog.passive_debuff_strength(&[1, 2, 3], 100.0);
        near(weakening, 110.0);
        near(periodic, 100.0);
        near(stun, 105.0);
        near(other, 100.0);
        let resist = catalog.passive_stat_effect(19_401, 1).unwrap();
        assert_eq!((resist.kind, resist.method, resist.value), (15, 2, 10.0));
    }

    #[test]
    fn talents_save_time_for_their_own_kind_of_node() {
        let mut catalog = RuntimeCatalog::default();
        // A Popori's plants, an Aman's ore and an accessory.
        for (id, kind, value, condition, skill) in [
            (19_500, 65, 0.85, 42, 1.0),
            (19_402, 65, 0.85, 42, 2.0),
            (3_000_455, 67, 0.95, 0, 0.0),
        ] {
            let mut effect = passive(id, kind, 3, value, condition, None);
            effect.condition_value = skill;
            catalog.passivities.insert(id, effect);
        }
        let all = [19_500, 19_402, 3_000_455];
        let saves = |skill| catalog.passive_gathering_share(&all, skill);
        for (skill, wanted) in [
            (Some(1), 0.2),
            (Some(2), 0.2),
            (Some(4), 0.05),
            (None, 0.05),
        ] {
            assert!((saves(skill) - wanted).abs() < 1e-6, "{skill:?}");
        }
    }

    #[test]
    fn a_use_of_a_skill_gives_a_share_back() {
        let mut catalog = RuntimeCatalog::default();
        // Texts of the client: 0.4% of all HP, 0.6% of all MP.
        for (id, kind, method, value) in [(420_010, 226, 3, 0.004), (410_040, 232, 2, 0.006)] {
            let effect = passive(id, kind, method, value, i32::from(kind == 226), Some(9999));
            catalog.passivities.insert(id, effect);
        }
        let gives = |hp, categories: &[i32]| {
            let restores = catalog.passive_use_restores(&[420_010, 410_040], categories, hp);
            let amounts = restores.iter().map(|restore| restore.amount(100_000));
            amounts.collect::<Vec<_>>()
        };
        assert_eq!(gives(true, &[9999]), [400]);
        assert_eq!(gives(false, &[9999]), [600]);
    }

    #[test]
    fn own_skills_change_the_time_and_strength_of_a_kind() {
        let mut catalog = RuntimeCatalog::default();
        let changes = [
            (1, 1, 1.02, 13, None),
            (2, 2, 1_000.0, 13, None),
            (3, 2, 500.0, 14, None),
            (4, 2, 400.0, 13, Some(701)),
        ];
        for (id, method, value, kind, also_category) in changes {
            let mut change = passive(id, 240, method, 0.0, 0, Some(700));
            change.value = value;
            change.abnormality_kind = kind;
            change.also_category = also_category;
            catalog.passivities.insert(id, change);
        }
        let entry = r#"{"Id":9,"Kind":13,"DurationMs":10000}"#;
        let entry: AbnormalityEntry = serde_json::from_str(entry).unwrap();
        catalog.abnormalities.insert(9, entry);
        let near = |value: (f64, f64), wanted: (f64, f64)| {
            let far = (value.0 - wanted.0).abs() + (value.1 - wanted.1).abs();
            assert!(far < 1e-9, "{value:?}");
        };
        let ids = [1, 2, 3, 4];
        near(catalog.passive_own_changes(&ids, &[700], 9), (1.02, 1.1));
        near(
            catalog.passive_own_changes(&ids, &[700, 701], 9),
            (1.02, 1.14),
        );
        near(catalog.passive_own_changes(&ids, &[701], 9), (1.0, 1.0));
        assert!((catalog.passive_applied_duration(&ids, &[700], 9) - 1.1).abs() < 1e-9);
    }

    #[test]
    fn edge_glyphs_add_their_shares() {
        let mut catalog = RuntimeCatalog::default();
        for effect in [
            passive(21080, 172, 1, 1.25, 25, Some(1030)),
            passive(21105, 172, 1, 1.3, 25, Some(1030)),
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        let scale = |glyphs, categories| catalog.passive_edge_explosion_scale(glyphs, categories);
        assert!((scale(&[21080, 21105], &[1030, 161]) - 1.55).abs() < 1e-6);
        assert!((scale(&[21080], &[1030, 161]) - 1.25).abs() < 1e-6);
        assert_eq!(scale(&[21080, 21105], &[1041]), 1.0);
    }

    #[test]
    fn resolves_combat_trigger_and_block_passivities() {
        let mut catalog = RuntimeCatalog::default();
        catalog
            .passivities
            .insert(1, passive(1, 109, 2, 650.0, 16, None));
        catalog
            .passivities
            .insert(2, passive(2, 209, 4, 21010.0, 0, Some(1002)));
        catalog
            .passivities
            .insert(3, passive(3, 157, 4, 21160.0, 25, Some(1010)));
        catalog
            .passivities
            .insert(4, passive(4, 183, 2, 5.0, 25, Some(13013)));
        catalog
            .passivities
            .insert(5, passive(5, 179, 3, 100.0, 25, Some(3099)));
        catalog
            .passivities
            .insert(6, passive(6, 194, 3, 0.9, 25, Some(13011)));
        catalog
            .passivities
            .insert(7, passive(7, 193, 1, 1.0, 33, Some(761)));
        let ids = [1, 2, 3, 4, 5, 6, 7];
        let brought = |triggers: Vec<PassiveTrigger>| -> Vec<_> {
            triggers
                .iter()
                .map(|trigger| (trigger.passivity, trigger.abnormality, trigger.chance))
                .collect()
        };

        assert_eq!(catalog.passive_block_damage_reduction(&ids), 650);
        assert_eq!(
            brought(catalog.passive_skill_abnormality_triggers(&ids, &[1002])),
            [(2, 21010, 1.0)]
        );
        assert_eq!(
            brought(catalog.passive_on_hit_abnormalities(&ids, &[1010])),
            [(3, 21160, 1.0)]
        );
        catalog
            .passivities
            .insert(8, passive(8, 157, 4, 10_153_052.0, 25, None));
        assert_eq!(
            brought(catalog.passive_on_hit_abnormalities(&[8], &[1010])),
            [(8, 10_153_052, 1.0)],
            "no category: every landed hit"
        );
        let mut pvp = passive(15, 157, 4, 11_125.0, 25, None);
        pvp.mob_size = Some(crate::PassiveTarget::Player);
        catalog.passivities.insert(15, pvp);
        let pvp = catalog.passive_on_hit_abnormalities(&[15], &[])[0];
        assert!(pvp.meets(None) && !pvp.meets(Some(crate::NpcSize::Small)));
        let stamina = catalog.passive_stamina_on_hit(&ids, &[13013]);
        assert_eq!(stamina.iter().map(|(_, amount)| amount).sum::<i32>(), 5);
        assert_eq!(
            catalog.conditional_passive(5).map(|p| (p.kind, p.method)),
            Some((179, 3))
        );
        assert!((catalog.passive_crit_power_scale(&ids, &[13011]) - 0.9).abs() < 1e-6);
        assert_eq!(
            catalog.passive_weak_point_gain(&ids, &[761], Some(crate::NpcSize::Medium)),
            1
        );

        catalog
            .passivities
            .insert(8, passive(8, 77, 3, 1.25, 0, Some(8047)));
        catalog
            .passivities
            .insert(9, passive(9, 156, 4, 21120.0, 25, Some(1001)));
        catalog
            .passivities
            .insert(10, passive(10, 164, 3, 2.0, 25, Some(1017)));
        catalog
            .passivities
            .insert(11, passive(11, 165, 3, 1.2, 25, Some(7018)));
        catalog
            .passivities
            .insert(12, passive(12, 167, 2, 1.35, 26, None));
        let more = [8, 9, 10, 11, 12];
        assert!((catalog.passive_skill_reach(&more, &[8047]).scale - 1.25).abs() < 1e-6);
        assert_eq!(
            brought(catalog.passive_target_abnormalities_on_hit(&more, &[1001])),
            [(9, 21120, 1.0)]
        );
        // Stagnant Tide is meant for players alone.
        let mut tide = passive(14, 156, 4, 18_806.0, 25, None);
        tide.mob_size = Some(crate::PassiveTarget::Player);
        catalog.passivities.insert(14, tide);
        let tide = catalog.passive_target_abnormalities_on_hit(&[14], &[]);
        assert_eq!(
            (
                tide[0].meets(Some(crate::NpcSize::Large)),
                tide[0].meets(None)
            ),
            (false, true)
        );
        assert!((catalog.passive_skill_threat_scale(&more, &[1017]) - 2.0).abs() < 1e-6);
        assert!((catalog.passive_skill_heal_scale(&more, &[7018]) - 1.2).abs() < 1e-6);
        // "Healing skills affecting you increase by ..." joins the healer's 20%: x1.286.
        catalog
            .passivities
            .insert(14, passive(14, 110, 3, 1.086, 15, None));
        assert!((catalog.passive_own_healing(&[14], &[7018]) - 1.086).abs() < 1e-6);
        assert!((catalog.passive_own_healing(&[11, 14], &[7018]) - 1.286).abs() < 1e-6);
        assert_eq!(catalog.conditional_passive(12).map(|p| p.kind), Some(167));
        // 25009 gives a tenth more MP.
        catalog
            .passivities
            .insert(14, passive(14, 166, 3, 1.1, 25, Some(5005)));
        assert!((catalog.passive_skill_mp_scale(&[14], &[5005]) - 1.1).abs() < 1e-6);
        assert!((catalog.passive_skill_mp_scale(&[14], &[7018]) - 1.0).abs() < 1e-6);
        // 28079: whom Resurrect raises gets up with everything.
        catalog
            .passivities
            .insert(14, passive(14, 174, 3, 1.0, 25, Some(7012)));
        let share = |category| catalog.passive_resurrection_share(&[11, 14], &[category]);
        assert_eq!((share(7012), share(7018)), (Some(1.0), None));
        // Two shares of the same effect add up: 1 + 1.0 + 0.5.
        catalog
            .passivities
            .insert(13, passive(13, 164, 3, 1.5, 25, Some(1017)));
        assert!((catalog.passive_skill_threat_scale(&[10, 13], &[1017]) - 2.5).abs() < 1e-6);
    }

    #[test]
    fn glyphs_change_costs_speed_and_what_hits_give_back() {
        let mut catalog = RuntimeCatalog::default();
        let mut add = |effect: Passivity| {
            catalog.passivities.insert(effect.id, effect);
        };
        add(passive(1, 71, 3, 0.8, 0, Some(1013)));
        // A cooldown share without a category works for every skill, and shares add up.
        add(passive(2, 71, 3, 0.9, 0, None));
        add(passive(3, 72, 2, -88.0, 0, Some(1013)));
        add(passive(4, 73, 3, 0.5, 0, Some(1013)));
        add(passive(5, 82, 2, -100.0, 0, Some(1013)));
        add(Passivity {
            prob: 0.25,
            ..passive(6, 212, 0, 0.0, 0, Some(1013))
        });
        add(Passivity {
            prob: 0.35,
            ..passive(7, 211, 0, 0.0, 0, Some(2010))
        });
        add(passive(8, 218, 3, 1.3, 0, Some(1013)));
        add(Passivity {
            balanced: true,
            ..passive(9, 158, 3, 1.005, 25, Some(1013))
        });
        add(passive(10, 159, 2, 100.0, 25, Some(1013)));
        add(passive(11, 72, 3, 1.2, 0, Some(1013)));
        add(passive(12, 72, 3, 1.2, 0, Some(1)));
        let ids: Vec<i32> = (1..=12).collect();
        let costs = catalog.passive_skill_costs(&ids, &[1013]);
        assert!((costs.cooldown - 0.7).abs() < 1e-6);
        assert!((costs.hp - 0.5).abs() < 1e-6);
        assert_eq!((costs.mp, costs.stamina), (-88, -100));
        assert!((costs.mp_scale - 1.2).abs() < 1e-6);
        assert_eq!(costs.mp_cost(188), 120);
        assert_eq!(costs.mp_cost(194), 127, "the fraction is dropped");
        assert_eq!((costs.no_cooldown, costs.free_mp), (vec![0.25], vec![]));
        assert!((catalog.passive_skill_costs(&ids, &[1]).cooldown - 0.9).abs() < 1e-6);
        assert!((catalog.passive_skill_speed(&ids, &[1013]) - 1.3).abs() < 1e-6);
        let restores = catalog.passive_hit_restores(&ids, &[1013]);
        // "Recovers 0.5% of total HP per successful hit", shared by the struck targets.
        assert_eq!(restores[0].amount(100_000, 1), 500);
        assert_eq!(restores[0].amount(100_000, 4), 125);
        assert_eq!(restores[1].amount(3_000, 4), 100);
    }

    #[test]
    fn glyphs_change_reach_charging_resources_and_blocks() {
        let mut catalog = RuntimeCatalog::default();
        for effect in [
            passive(1, 77, 3, 1.2, 0, Some(8047)),
            // "Increases range by 3 m."
            passive(2, 217, 2, 75.0, 0, Some(8047)),
            passive(3, 77, 2, 50.0, 0, Some(8047)),
            passive(4, 220, 3, 1.3, 0, Some(1013)),
            passive(5, 231, 3, 1.5, 0, Some(1013)),
            passive(6, 26, 2, 500.0, 0, None),
            passive(7, 210, 2, 0.03, 0, Some(9)),
            passive(8, 210, 4, 201_811.0, 0, Some(9)),
            passive(9, 221, 3, 0.5, 0, Some(1013)),
            passive(10, 178, 3, 1.1, 25, Some(1013)),
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        let ids: Vec<i32> = (1..=10).collect();
        let reach = catalog.passive_skill_reach(&ids, &[8047]);
        assert!((reach.of(100.0) - 245.0).abs() < 1e-3);
        // What reaches nowhere still does not.
        assert_eq!(reach.of(0.0), 0.0);
        assert_eq!(
            catalog.passive_skill_reach(&ids, &[1]),
            SkillReach::default()
        );
        let near = |value: f64, wanted: f64| assert!((value - wanted).abs() < 1e-6, "{value}");
        near(
            catalog.passive_charge_speed(&ids, &[1013], |condition, _| condition == 0),
            1.3,
        );
        near(catalog.passive_charge_speed(&ids, &[1], |_, _| true), 1.0);
        near(catalog.passive_stamina_on_hit_scale(&ids, &[1013]), 1.5);
        // While a skill runs, the first row for the first category counts.
        for effect in [
            passive(20, 75, 3, 0.5, 0, Some(3002)),
            passive(21, 75, 3, 0.7, 0, Some(3002)),
            passive(22, 219, 0, 0.0, 0, Some(4003)),
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        near(
            catalog.passive_damage_while_casting(&[20, 21], &[14, 3002]),
            0.5,
        );
        near(catalog.passive_damage_while_casting(&[20, 21], &[14]), 1.0);
        assert!(catalog.passive_unhindered_charge(&[22], &[4003]));
        assert!(!catalog.passive_unhindered_charge(&[22], &[6003]));
        // A class passive doubles it against players only.
        let mut duel = passive(11, 231, 3, 2.0, 0, Some(1013));
        duel.mob_size = Some(crate::PassiveTarget::Player);
        catalog.passivities.insert(11, duel);
        near(catalog.passive_stamina_on_hit_scale(&[5, 11], &[1013]), 1.5);
        catalog
            .passivities
            .insert(12, passive(12, 177, 3, 1.2, 25, Some(2016)));
        near(
            catalog.passive_stamina_given_scale(&[5, 12], &[2016, 1013]),
            1.2,
        );
        assert_eq!(catalog.passive_max_stamina(&ids), 500);
        near(catalog.passive_block_mp(&ids, &[9]), 0.03);
        near(catalog.passive_block_mp(&ids, &[1]), 0.0);
        // A longer perfect block, and one that strikes back harder; the other form of the latter
        // gives an abnormality.
        for effect in [
            passive(30, 261, 2, 200.0, 0, Some(2002)),
            passive(31, 252, 1, 1.0, 25, None),
            passive(32, 252, 4, 201_820.0, 0, None),
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        let blocks = [30, 31, 32];
        assert_eq!(catalog.passive_perfect_block_ms(&blocks, &[2002]), 200);
        assert_eq!(catalog.passive_perfect_block_ms(&blocks, &[92_002]), 0);
        let back: Vec<_> = catalog.passive_strike_back(&blocks).collect();
        assert_eq!(back, [(31, 1.0)]);
        let given = catalog.passive_block_abnormalities(&ids, &[9]);
        let given: Vec<_> = given.iter().map(|trigger| trigger.abnormality).collect();
        assert_eq!(given, [201_811]);
        near(catalog.passive_skill_costs(&ids, &[1013]).hp, 0.5);
        assert_eq!(catalog.conditional_passive(10).map(|p| p.kind), Some(178));
    }

    #[test]
    fn periodic_passivities_give_shares_and_flat_amounts() {
        let mut catalog = RuntimeCatalog::default();
        let every = |seconds, effect: Passivity| Passivity {
            tick_interval: seconds,
            ..effect
        };
        for effect in [
            // "Recovers 1.2% of total HP every 5 seconds", "Replenishes 18 MP per 5".
            every(5, passive(420_070, 51, 3, 0.012, 0, None)),
            every(5, passive(40_180, 52, 2, 18.0, 0, None)),
            every(5, passive(3, 52, 3, 0.065, 0, None)),
            // Without an interval, or with a condition of another type, nothing happens.
            passive(4, 51, 2, 10.0, 0, None),
            every(5, passive(5, 51, 2, 10.0, 25, None)),
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        let parts = catalog.passive_regeneration(&[420_070, 40_180, 3, 4, 5]);
        let amounts: Vec<_> = parts
            .iter()
            .map(|part| (part.hp, part.interval, part.amount(100_000)))
            .collect();
        assert_eq!(
            amounts,
            [(true, 5, 1_200), (false, 5, 18), (false, 5, 6_500)]
        );
    }

    /// Nearly all critical resistance on gear has the condition "when hit" (15).
    #[test]
    fn critical_resistance_counts_when_hit_and_nothing_else_does() {
        let mut catalog = RuntimeCatalog::default();
        for effect in [
            passive(1, 7, 2, 30.0, 15, None),
            passive(2, 6, 2, 30.0, 15, None),
            passive(3, 7, 2, 30.0, 16, None),
            passive(4, 7, 2, 30.0, 15, Some(1030)),
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        let worn = catalog.passive_stat_effect(1, 1).unwrap();
        assert_eq!((worn.kind, worn.method, worn.value), (7, 2, 30.0));
        for id in [2, 3, 4] {
            assert!(catalog.passive_stat_effect(id, 1).is_none(), "{id}");
        }
    }

    #[test]
    fn polishing_passivities_follow_levels_and_replacements() {
        let mut catalog = RuntimeCatalog::default();
        for effect in [
            Passivity {
                condition_value: 65.0,
                ..passive(1, 3, 2, 20.0, 3, None)
            },
            Passivity {
                condition_value: 65.0,
                ..passive(2, 3, 2, 20.0, 2, None)
            },
            Passivity {
                prob: 0.15,
                ..passive(3, 161, 2, 2.0, 25, Some(1040))
            },
            Passivity {
                replaced_skills: vec![180_101],
                replacement_skill: Some(180_141),
                banned_category: Some(92014),
                ..passive(5, 3, 3, 1.0, 0, None)
            },
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        catalog.index_replacements();
        let works = |id, level| catalog.passive_stat_effect(id, level).is_some();
        assert_eq!((works(1, 64), works(1, 65)), (false, true));
        assert_eq!((works(2, 65), works(2, 66)), (true, false));
        // Skill power reads its value as a share whatever the method says.
        let power = catalog.conditional_passive(3).unwrap();
        assert_eq!((power.value, power.prob), (2.0, 0.15));
        assert_eq!(catalog.replacement_passivities(180_141), [5]);
        assert!(catalog.replacement_passivities(180_101).is_empty());
        assert_eq!(
            catalog.replaced_skills(5).collect::<Vec<_>>(),
            [180_101, 180_141]
        );
        assert!(catalog.passive_skill_ban(&[5], &[92014]));
        assert!(!catalog.passive_skill_ban(&[1, 2], &[92014]));
    }

    #[test]
    fn passivities_stretch_abnormalities_of_their_kind() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("abnormalities.json"),
            r#"[{"Id":1,"DurationMs":10000,"Kind":22406},{"Id":2,"DurationMs":10000,"Kind":19}]"#,
        )
        .unwrap();
        let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        for effect in [
            Passivity {
                abnormality_kind: 22406,
                ..passive(1, 163, 3, 1.5, 25, Some(1022))
            },
            Passivity {
                abnormality_kind: 19,
                ..passive(2, 228, 2, 1.4, 0, None)
            },
            Passivity {
                abnormality_kind: 22406,
                ..passive(3, 162, 3, 1.1, 25, Some(1022))
            },
            Passivity {
                abnormality_kind: 22406,
                ..passive(4, 162, 2, 0.2, 25, Some(1022))
            },
            Passivity {
                abnormality_kind: 19,
                ..passive(5, 228, 1, 0.7, 0, None)
            },
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        let applied = |skill, id| catalog.passive_applied_duration(&[1, 2], &[skill], id);
        assert!((applied(1022, 1) - 1.5).abs() < 1e-6);
        assert_eq!((applied(1022, 2), applied(1, 1)), (1.0, 1.0));
        let received = |id| catalog.passive_received_duration(&[1, 2], id);
        assert!((received(2) - 1.4).abs() < 1e-6);
        assert_eq!(received(1), 1.0);
        // Strength follows the same filters; a flat value counts for nothing.
        let applied = |skill, id| catalog.passive_applied_strength(&[1, 3, 4], &[skill], id);
        assert!((applied(1022, 1) - 1.1).abs() < 1e-6);
        assert_eq!((applied(1022, 2), applied(1, 1)), (1.0, 1.0));
        let received = |id| catalog.passive_received_strength(&[2, 5], id);
        assert!((received(2) - 0.7).abs() < 1e-6);
        assert_eq!(received(1), 1.0);
    }

    #[test]
    fn hits_shorten_cooldowns_and_glyphs_strengthen_summons() {
        let mut catalog = RuntimeCatalog::default();
        for effect in [
            // Measured Slice takes 2 s off Punishing Blow; a passivity without a known target.
            passive(13_050, 182, 3, 2_000.0, 25, Some(3023)),
            passive(9, 182, 2, 2_000.0, 25, Some(3023)),
            passive(27_046, 227, 1, 0.25, 0, Some(8033)),
            passive(27_047, 227, 2, 0.25, 0, Some(8033)),
            passive(27_048, 227, 3, 0.25, 0, Some(8033)),
            passive(27_069, 227, 3, 0.35, 0, Some(8033)),
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        let ids = [13_050, 9, 27_046, 27_047, 27_048, 27_069];
        let cuts = catalog.passive_cooldown_cuts(&ids, &[3023]);
        assert_eq!(cuts.len(), 1);
        assert_eq!((cuts[0].category, cuts[0].milliseconds), (3026, 2_000));
        assert_eq!(catalog.passive_cooldown_cuts(&ids, &[3003]), []);
        let thrall = catalog.passive_summon_bonus(&ids, &[8033]);
        assert!((thrall.damage - 1.25).abs() < 1e-6 && (thrall.defence - 1.25).abs() < 1e-6);
        assert!((thrall.duration - 1.6).abs() < 1e-6);
        assert_eq!(catalog.passive_summon_bonus(&ids, &[8025]).damage, 1.0);
    }
}
