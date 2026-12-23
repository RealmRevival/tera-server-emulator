// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities and crests: their catalog entries and lookups.

use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Crest {
    pub(crate) id: i32,
    character_class: i32,
    required_level: i32,
    cost_points: i32,
    passivity_id: i32,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Passivity {
    pub(crate) id: i32,
    pub(crate) r#type: i32,
    pub(crate) method: i32,
    pub(crate) value: f32,
    #[serde(default)]
    pub(crate) kind: i32,
    pub(crate) condition: i32,
    #[serde(default)]
    pub(crate) condition_value: f32,
    #[serde(default)]
    pub(crate) mob_size: Option<crate::PassiveTarget>,
    #[serde(default)]
    pub(crate) needed_abnormality: Option<u32>,
    #[serde(default)]
    pub(crate) abnormality_kind: i32,
    #[serde(default)]
    pub(crate) abnormality_category: i32,
    #[serde(default)]
    pub(crate) balanced: bool,
    #[serde(default)]
    pub(crate) once: bool,
    #[serde(default)]
    pub(crate) skill_category: Option<i32>,
    #[serde(default = "default_prob")]
    pub(crate) prob: f32,
}

fn default_prob() -> f32 {
    1.0
}

/// A passivity that changes damage or critical hits only when its condition holds
/// (`Passive@condition`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConditionalPassive {
    /// `103` reactions taken, `153` reactions caused, `154` landing of own abnormalities, `102`
    /// damage taken, `152` damage dealt, `161` skill power, `155` critical chance, `179`
    /// critical chance against airborne targets, `167` critical power, `113` PvP defence, `176`
    /// PvP attack.
    pub kind: u16,
    /// `2` adds the value, `3` is a share (`value − 1`).
    pub method: u8,
    pub value: f32,
    pub condition: i32,
    pub condition_value: f32,
    pub mob_size: Option<crate::PassiveTarget>,
    /// The skill category the effect is limited to, when any (`9999` and `0` mean any).
    pub skill_category: Option<i32>,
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
    /// Multiplier of an HP cost that is a share of the maximum (73).
    pub hp: f64,
    /// Added to the stamina cost (82).
    pub stamina: i32,
    /// Chances to pay no MP (211); each passivity rolls for itself.
    pub free_mp: Vec<f32>,
    /// Chances to start no cooldown (212).
    pub no_cooldown: Vec<f32>,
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
}

impl HitRestore {
    /// What one struck target of `targets` gives a character with `max` HP or MP.
    pub fn amount(&self, max: i64, targets: u32) -> i64 {
        let value = f64::from(self.value);
        let mut amount = if self.method == 3 {
            // The authored decimals, without the error single precision adds.
            max as f64 * ((value - 1.0) * 1e6).round() / 1e6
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

    /// The stat change passivity `id` always applies: unconditional, not limited to a skill
    /// category, on a creature stat (types 1-9, 17-19, 168 and 1001-1010) with method 1, 2 or 3.
    ///
    /// The returned `kind` is in abnormality numbering, which the stat engine reads: passive
    /// run speed (5) stays 5, combat speed (17) becomes 25 and peace speed (18) becomes 27,
    /// mapping to the same stats. Heal power (168) is authored with
    /// condition 25 (on cast) and always feeds the character's heal stat.
    pub fn passive_stat_effect(&self, id: i32) -> Option<crate::StatEffect> {
        let effect = self.passivities.get(&id)?;
        let kind = match effect.r#type {
            kind @ (1..=9 | 19 | 20 | 21 | 168 | 1001..=1010) => kind,
            17 => 25,
            18 => 27,
            25 => 24,
            _ => return None,
        };
        let condition_ok =
            effect.condition == 0 || (effect.r#type == 168 && effect.condition == 25);
        (condition_ok
            && effect.skill_category.is_none()
            && (1..=3).contains(&effect.method)
            && effect.value.is_finite())
        .then_some(crate::StatEffect {
            kind: kind as u16,
            method: effect.method as u8,
            value: effect.value,
            stat_link: None,
        })
    }

    /// The abnormality the owner of passivity `id` has to carry for it to work, such as a
    /// Warrior stance.
    pub fn passivity_needs(&self, id: i32) -> Option<u32> {
        self.passivities.get(&id)?.needed_abnormality
    }

    /// Passivity `id` when it changes damage or critical hits under a condition: damage taken
    /// (102), damage dealt (152) or skill power (161) as a share (method 3), critical chance
    /// (155, 179) and the chance of reactions (103 taken, 153 dealt) and of the character's own
    /// abnormalities (154) added (method 2) or as a share, critical power (167, method 2), or PvP defence
    /// and attack points (113 and 176, method 2; the server ignores their method 3).
    pub fn conditional_passive(&self, id: i32) -> Option<crate::ConditionalPassive> {
        let effect = self.passivities.get(&id)?;
        let valid = match effect.r#type {
            102 | 152 | 161 => effect.method == 3,
            113 | 176 => effect.method == 2,
            103 | 153 | 154 | 155 | 179 => matches!(effect.method, 2 | 3),
            167 => effect.method == 2,
            _ => false,
        };
        (valid && effect.value.is_finite() && effect.value > 0.0).then_some(
            crate::ConditionalPassive {
                kind: effect.r#type as u16,
                method: effect.method as u8,
                value: effect.value,
                condition: effect.condition,
                condition_value: effect.condition_value,
                mob_size: effect.mob_size,
                skill_category: effect.skill_category.filter(|&c| c != 9999),
            },
        )
    }

    /// Skill categories whose cooldown should be reset when casting a skill with `categories`
    /// (`SkillCooldownReset`, e.g. Valkyrie `94002`: Slash 4th hit resets Leaping Slash `13006`).
    pub fn passive_cooldown_reset_categories(
        &self,
        granted_passives: &[u64],
        categories: &[i32],
    ) -> Vec<i32> {
        let mut reset = Vec::new();
        for &skill_id in granted_passives {
            let Ok(id) = i32::try_from(skill_id) else {
                continue;
            };
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::SkillCooldownReset)
                && effect
                    .skill_category
                    .is_some_and(|category| categories.contains(&category))
            {
                let target_category = effect.value.round_ties_even() as i32;
                if target_category > 0 && !reset.contains(&target_category) {
                    reset.push(target_category);
                }
            }
        }
        reset
    }

    /// Passivities of the active crests the character can use: its class, its level, and
    /// within the crest points of that level, in activation order.
    /// The glyphs of a class (zero-based class ID), in ID order.
    pub fn class_crests(&self, character_class: i32) -> Vec<i32> {
        let mut ids: Vec<i32> = self
            .crests
            .values()
            .filter(|crest| crest.character_class == character_class)
            .map(|crest| crest.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    pub fn crest_passivities(&self, ids: &[i32], character_class: i32, level: i32) -> Vec<i32> {
        let mut available = self.crest_points.range(..=level).next_back().map_or_else(
            || if self.crest_points.is_empty() { 55 } else { 0 },
            |(_, &points)| points,
        );
        let mut passivities = Vec::new();
        for crest in ids.iter().filter_map(|id| self.crests.get(id)) {
            if crest.character_class != character_class
                || crest.required_level > level
                || crest.cost_points <= 0
                || crest.cost_points > available
            {
                continue;
            }
            available -= crest.cost_points;
            passivities.push(crest.passivity_id);
        }
        passivities
    }

    /// What `passivities` make of the costs of a skill with `categories`.
    pub fn passive_skill_costs(&self, passivities: &[i32], categories: &[i32]) -> SkillCosts {
        let mut costs = SkillCosts {
            cooldown: self.summed_shares(71, Some(0), passivities, categories),
            mp: 0,
            hp: self.summed_shares(73, Some(0), passivities, categories),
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
    fn matching(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> impl Iterator<Item = &Passivity> {
        passivities
            .iter()
            .filter_map(|id| self.passivities.get(id))
            .filter(|effect| {
                effect.value.is_finite()
                    && effect
                        .skill_category
                        .is_none_or(|cat| cat == 9999 || categories.contains(&cat))
            })
    }

    /// Factor on the resistance against staggers and knockdowns while a skill runs (type 74).
    pub fn passive_skill_resistance(&self, passivities: &[i32]) -> f64 {
        self.summed_shares(74, Some(0), passivities, &[])
    }

    /// Speed multiplier of a skill with `categories` (type 218).
    pub fn passive_skill_speed(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(218, Some(0), passivities, categories)
    }

    /// HP and MP each target struck by a skill with `categories` gives back (158, 159).
    pub fn passive_hit_restores(&self, passivities: &[i32], categories: &[i32]) -> Vec<HitRestore> {
        self.matching(passivities, categories)
            .filter(|effect| {
                matches!(effect.r#type, 158 | 159)
                    && matches!(effect.method, 2 | 3)
                    && effect.condition == 25
            })
            .map(|effect| HitRestore {
                passivity: effect.id,
                hp: effect.r#type == 158,
                method: effect.method,
                value: effect.value,
                balanced: effect.balanced,
                once: effect.once,
            })
            .collect()
    }

    /// Duration multiplier of abnormality `id` when a skill with `categories` puts it on a
    /// target (type 163).
    pub fn passive_applied_duration(
        &self,
        passivities: &[i32],
        categories: &[i32],
        id: u32,
    ) -> f64 {
        let kind = self.abnormality_stats(id).kind;
        let share: f64 = self
            .matching(passivities, categories)
            .filter(|effect| {
                effect.r#type == 163
                    && effect.method == 3
                    && effect.condition == 25
                    && effect.abnormality_kind != 0
                    && effect.abnormality_kind == kind
            })
            .map(|effect| f64::from(effect.value) - 1.0)
            .sum();
        (1.0 + share).max(0.0)
    }

    /// Duration multiplier of abnormality `id` on a character with `passivities` (type 228,
    /// method 2).
    pub fn passive_received_duration(&self, passivities: &[i32], id: u32) -> f64 {
        let received: Vec<_> = self.received_abnormalities(passivities, 2).collect();
        self.received_factor(&received, id)
    }

    /// The passivities that change the time (method 2) or the landing chance (method 3) of
    /// abnormalities the character receives (type 228).
    pub fn received_abnormalities(
        &self,
        passivities: &[i32],
        method: i32,
    ) -> impl Iterator<Item = ReceivedAbnormality> {
        self.matching(passivities, &[])
            .filter(move |effect| {
                effect.r#type == 228 && effect.method == method && effect.condition == 0
            })
            .map(|effect| ReceivedAbnormality {
                kind: effect.abnormality_kind,
                category: effect.abnormality_category,
                share: f64::from(effect.value) - 1.0,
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

    /// Self-abnormalities triggered when casting a skill (`SkillAbnormalityTrigger`, type 209).
    pub fn passive_skill_abnormality_triggers(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<(u32, f32)> {
        self.passive_abnormality_triggers(
            passivities,
            categories,
            tera_assets::effects::PassivityEffectType::SkillAbnormalityTrigger,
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
    }

    /// Self-abnormalities triggered when landing a hit on a monster (`ApplyAbnormalityOnHit`,
    /// type 157). Without a skill category every landed hit triggers them. Those of PvP crystals
    /// and gear need a player as the target.
    pub fn passive_on_hit_abnormalities(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<(u32, f32)> {
        let against_players = |id: &i32| {
            self.passivities
                .get(id)
                .is_some_and(|effect| effect.mob_size == Some(crate::PassiveTarget::Player))
        };
        let passivities: Vec<_> = passivities
            .iter()
            .copied()
            .filter(|id| !against_players(id))
            .collect();
        self.passive_abnormality_triggers(
            &passivities,
            categories,
            tera_assets::effects::PassivityEffectType::ApplyAbnormalityOnHit,
            25,
        )
    }

    fn passive_abnormality_triggers(
        &self,
        passivities: &[i32],
        categories: &[i32],
        wanted: tera_assets::effects::PassivityEffectType,
        condition: i32,
    ) -> Vec<(u32, f32)> {
        let mut out = Vec::new();
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type) == Some(wanted)
                && effect.condition == condition
                && effect.value.is_finite()
                && effect.value > 0.0
                && effect.skill_category.map_or(condition == 25, |cat| {
                    cat == 9999 || categories.contains(&cat)
                })
            {
                let abn_id = effect.value.round_ties_even() as u32;
                if abn_id > 0 {
                    out.push((abn_id, effect.prob.clamp(0.0, 1.0)));
                }
            }
        }
        out
    }

    /// Class resource / stamina recovered per hit (`StaminaRecoveryOnHit`, type 183).
    pub fn passive_stamina_on_hit(&self, passivities: &[i32], categories: &[i32]) -> i32 {
        let mut total = 0_i32;
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::StaminaRecoveryOnHit)
                && effect.method == 2
                && effect.condition == 25
                && effect.value.is_finite()
                && effect
                    .skill_category
                    .is_some_and(|cat| cat == 9999 || categories.contains(&cat))
            {
                total = total.saturating_add(effect.value.round_ties_even() as i32);
            }
        }
        total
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
                && effect
                    .skill_category
                    .is_some_and(|cat| cat == 9999 || categories.contains(&cat))
            {
                mul *= f64::from(effect.value);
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
                && effect
                    .skill_category
                    .is_some_and(|cat| cat == 9999 || categories.contains(&cat))
            {
                gain = gain.saturating_add(effect.value.round_ties_even() as u32);
            }
        }
        gain
    }

    /// Abnormalities a hit puts on its target of `size`, a player without one (`LinkedEffect`,
    /// type 156). Those of PvP gear need a player.
    pub fn passive_target_abnormalities_on_hit(
        &self,
        passivities: &[i32],
        categories: &[i32],
        size: Option<crate::NpcSize>,
    ) -> Vec<(u32, f32)> {
        let meant = |id: &i32| {
            self.passivities
                .get(id)
                .is_some_and(|effect| effect.mob_size.is_none_or(|wanted| wanted.includes(size)))
        };
        let passivities: Vec<_> = passivities.iter().copied().filter(meant).collect();
        self.passive_abnormality_triggers(
            &passivities,
            categories,
            tera_assets::effects::PassivityEffectType::LinkedEffect,
            25,
        )
    }

    /// Skill reach/range multiplier (`SkillRangeScale`, type 77).
    pub fn passive_skill_range_scale(&self, passivities: &[i32], categories: &[i32]) -> f32 {
        let mut mul = 1.0_f32;
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::SkillRangeScale)
                && effect.method == 3
                && effect.condition == 0
                && effect.value.is_finite()
                && effect.value > 0.0
                && effect
                    .skill_category
                    .is_some_and(|cat| cat == 9999 || categories.contains(&cat))
            {
                mul *= effect.value;
            }
        }
        mul
    }

    /// Threat multiplier for matching skill categories (`SkillThreatScale`, type 164).
    pub fn passive_skill_threat_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(164, Some(25), passivities, categories)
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
                    && effect
                        .skill_category
                        .is_none_or(|cat| cat == 9999 || categories.contains(&cat))
            })
            .map(|effect| f64::from(effect.value) - 1.0)
            .sum();
        (1.0 + sum).max(0.0)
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
                    && effect
                        .skill_category
                        .is_some_and(|cat| cat == 9999 || categories.contains(&cat))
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
                    && effect
                        .skill_category
                        .is_none_or(|cat| cat == 9999 || categories.contains(&cat))
            })
            .map(|effect| f64::from(effect.value) - 1.0)
            .sum();
        (1.0 + shares).max(0.0)
    }

    /// Multiplier on the MP a landed hit of matching skill categories restores (type 213).
    pub fn passive_mp_on_hit_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(213, None, passivities, categories)
    }

    /// Multiplier of the MP that skills give (type 166).
    pub fn passive_skill_mp_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(166, Some(25), passivities, categories)
    }

    /// Heal multiplier for matching skill categories (`SkillHealScale`, type 165).
    pub fn passive_skill_heal_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        self.summed_shares(165, Some(25), passivities, categories)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            value,
            condition,
            condition_value: 0.0,
            skill_category,
            prob: 1.0,
            ..Passivity::default()
        }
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

        assert_eq!(catalog.passive_block_damage_reduction(&ids), 650);
        assert_eq!(
            catalog.passive_skill_abnormality_triggers(&ids, &[1002]),
            vec![(21010, 1.0)]
        );
        assert_eq!(
            catalog.passive_on_hit_abnormalities(&ids, &[1010]),
            vec![(21160, 1.0)]
        );
        catalog
            .passivities
            .insert(8, passive(8, 157, 4, 10_153_052.0, 25, None));
        assert_eq!(
            catalog.passive_on_hit_abnormalities(&[8], &[1010]),
            vec![(10_153_052, 1.0)],
            "no category: every landed hit"
        );
        let mut pvp = passive(15, 157, 4, 11_125.0, 25, None);
        pvp.mob_size = Some(crate::PassiveTarget::Player);
        catalog.passivities.insert(15, pvp);
        assert!(catalog.passive_on_hit_abnormalities(&[15], &[]).is_empty());
        assert_eq!(catalog.passive_stamina_on_hit(&ids, &[13013]), 5);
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
        assert!((catalog.passive_skill_range_scale(&more, &[8047]) - 1.25).abs() < 1e-6);
        assert_eq!(
            catalog.passive_target_abnormalities_on_hit(&more, &[1001], None),
            vec![(21120, 1.0)]
        );
        // Stagnant Tide is meant for players alone.
        let mut tide = passive(14, 156, 4, 18_806.0, 25, None);
        tide.mob_size = Some(crate::PassiveTarget::Player);
        catalog.passivities.insert(14, tide);
        let brought = |size| {
            catalog
                .passive_target_abnormalities_on_hit(&[14], &[], size)
                .len()
        };
        assert_eq!(
            (brought(Some(crate::NpcSize::Large)), brought(None)),
            (0, 1)
        );
        assert!((catalog.passive_skill_threat_scale(&more, &[1017]) - 2.0).abs() < 1e-6);
        assert!((catalog.passive_skill_heal_scale(&more, &[7018]) - 1.2).abs() < 1e-6);
        assert_eq!(catalog.conditional_passive(12).map(|p| p.kind), Some(167));
        // 25009 gives a tenth more MP.
        catalog
            .passivities
            .insert(14, passive(14, 166, 3, 1.1, 25, Some(5005)));
        assert!((catalog.passive_skill_mp_scale(&[14], &[5005]) - 1.1).abs() < 1e-6);
        assert!((catalog.passive_skill_mp_scale(&[14], &[7018]) - 1.0).abs() < 1e-6);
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
        let ids: Vec<i32> = (1..=10).collect();
        let costs = catalog.passive_skill_costs(&ids, &[1013]);
        assert!((costs.cooldown - 0.7).abs() < 1e-6);
        assert!((costs.hp - 0.5).abs() < 1e-6);
        assert_eq!((costs.mp, costs.stamina), (-88, -100));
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
        ] {
            catalog.passivities.insert(effect.id, effect);
        }
        let applied = |skill, id| catalog.passive_applied_duration(&[1, 2], &[skill], id);
        assert!((applied(1022, 1) - 1.5).abs() < 1e-6);
        assert_eq!((applied(1022, 2), applied(1, 1)), (1.0, 1.0));
        let received = |id| catalog.passive_received_duration(&[1, 2], id);
        assert!((received(2) - 1.4).abs() < 1e-6);
        assert_eq!(received(1), 1.0);
    }
}
