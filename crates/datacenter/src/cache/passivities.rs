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

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Passivity {
    pub(crate) id: i32,
    pub(crate) r#type: i32,
    pub(crate) method: i32,
    pub(crate) value: f32,
    pub(crate) condition: i32,
    #[serde(default)]
    pub(crate) condition_value: f32,
    #[serde(default)]
    pub(crate) mob_size: Option<crate::NpcSize>,
    #[serde(default)]
    pub(crate) skill_category: Option<i32>,
    #[serde(default = "default_prob")]
    pub(crate) prob: f32,
}

fn default_prob() -> f32 {
    1.0
}

/// A passivity that changes damage only when its condition holds (`Passive@condition`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConditionalPassive {
    /// `102` damage taken, `152` damage dealt, `161` skill power.
    pub kind: u16,
    pub value: f32,
    pub condition: i32,
    pub condition_value: f32,
    pub mob_size: Option<crate::NpcSize>,
    /// The skill category the effect is limited to, when any (`9999` and `0` mean any).
    pub skill_category: Option<i32>,
}

impl RuntimeCatalog {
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

    /// Passivity `id` when it scales damage or crit power under a condition: damage taken
    /// (102), damage dealt (152) or skill power (161) as a share (method 3), or conditional
    /// critical power (167, e.g. Focused/Bitter/Savage crystals) as a flat add (method 2).
    pub fn conditional_passive(&self, id: i32) -> Option<crate::ConditionalPassive> {
        let effect = self.passivities.get(&id)?;
        let valid = match effect.r#type {
            102 | 152 | 161 => effect.method == 3,
            167 => effect.method == 2,
            _ => false,
        };
        (valid && effect.value.is_finite() && effect.value > 0.0).then_some(
            crate::ConditionalPassive {
                kind: effect.r#type as u16,
                value: effect.value,
                condition: effect.condition,
                condition_value: effect.condition_value,
                mob_size: effect.mob_size,
                skill_category: effect.skill_category.filter(|&c| c != 9999),
            },
        )
    }

    /// Crit-rate multiplier from granted passive skills (`SkillCritRateMultiplier`, `method == 3`),
    /// e.g. Valkyrie Slash 4th hit (`94009`, category `755`, `value = 4.0` -> `5.0x` crit chance).
    pub fn passive_crit_rate_multiplier(
        &self,
        granted_passives: &[u64],
        categories: &[i32],
    ) -> f64 {
        let mut multiplier = 1.0;
        for &skill_id in granted_passives {
            let Ok(id) = i32::try_from(skill_id) else {
                continue;
            };
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::SkillCritRateMultiplier)
                && effect.method == 3
                && effect.value > 0.0
                && effect
                    .skill_category
                    .is_some_and(|category| categories.contains(&category))
            {
                multiplier *= 1.0 + f64::from(effect.value);
            }
        }
        multiplier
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

    pub fn crest_skill_modifiers(
        &self,
        ids: &[i32],
        character_class: i32,
        level: i32,
        categories: &[i32],
    ) -> (f64, i32) {
        let mut cooldown = 1.0;
        let mut mp_delta = 0_i32;
        for passivity in self.crest_passivities(ids, character_class, level) {
            let Some(effect) = self.passivities.get(&passivity).filter(|effect| {
                effect.condition == 0
                    && effect
                        .skill_category
                        .is_some_and(|id| categories.contains(&id))
            }) else {
                continue;
            };
            match (
                tera_assets::effects::PassivityEffectType::from_id(effect.r#type),
                effect.method,
            ) {
                (Some(tera_assets::effects::PassivityEffectType::SkillCooldownScale), 3)
                    if effect.value > 0.0 && effect.value <= 1.0 =>
                {
                    cooldown *= f64::from(effect.value)
                }
                (Some(tera_assets::effects::PassivityEffectType::SkillMpCostDelta), 2) => {
                    mp_delta = mp_delta.saturating_add(effect.value.round_ties_even() as i32)
                }
                _ => {}
            }
        }
        (cooldown, mp_delta)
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

    /// Self-abnormalities triggered when landing a hit (`ApplyAbnormalityOnHit`, type 157).
    /// Without a skill category every landed hit triggers them.
    pub fn passive_on_hit_abnormalities(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<(u32, f32)> {
        self.passive_abnormality_triggers(
            passivities,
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

    /// Critical chance multiplier against airborne targets (`AirTargetCritMultiplier`, type 179).
    pub fn passive_air_crit_multiplier(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        let mut mul = 1.0;
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::AirTargetCritMultiplier)
                && effect.method == 3
                && effect.value.is_finite()
                && effect.value > 0.0
                && effect
                    .skill_category
                    .is_some_and(|cat| cat == 9999 || categories.contains(&cat))
            {
                mul *= 1.0 + f64::from(effect.value);
            }
        }
        mul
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
                    .is_none_or(|wanted| target_size == Some(wanted))
                && effect
                    .skill_category
                    .is_some_and(|cat| cat == 9999 || categories.contains(&cat))
            {
                gain = gain.saturating_add(effect.value.round_ties_even() as u32);
            }
        }
        gain
    }

    /// Target abnormalities applied on hit (`LinkedEffect`, type 156).
    pub fn passive_target_abnormalities_on_hit(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<(u32, f32)> {
        self.passive_abnormality_triggers(
            passivities,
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
        let mut mul = 1.0_f64;
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::SkillThreatScale)
                && effect.method == 3
                && effect.condition == 25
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

    /// Multiplier on the MP a landed hit of matching skill categories restores (type 213).
    pub fn passive_mp_on_hit_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        passivities
            .iter()
            .filter_map(|id| self.passivities.get(id))
            .filter(|effect| {
                effect.r#type == 213
                    && effect.method == 3
                    && effect.value.is_finite()
                    && effect.value > 0.0
                    && effect
                        .skill_category
                        .is_some_and(|cat| cat == 9999 || categories.contains(&cat))
            })
            .map(|effect| f64::from(effect.value))
            .product()
    }

    /// Heal multiplier for matching skill categories (`SkillHealScale`, type 165).
    pub fn passive_skill_heal_scale(&self, passivities: &[i32], categories: &[i32]) -> f64 {
        let mut mul = 1.0_f64;
        for &id in passivities {
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::SkillHealScale)
                && effect.method == 3
                && effect.condition == 25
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
            mob_size: None,
            skill_category,
            prob: 1.0,
        }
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
        assert_eq!(catalog.passive_stamina_on_hit(&ids, &[13013]), 5);
        assert!((catalog.passive_air_crit_multiplier(&ids, &[3099]) - 101.0).abs() < 1e-6);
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
            catalog.passive_target_abnormalities_on_hit(&more, &[1001]),
            vec![(21120, 1.0)]
        );
        assert!((catalog.passive_skill_threat_scale(&more, &[1017]) - 2.0).abs() < 1e-6);
        assert!((catalog.passive_skill_heal_scale(&more, &[7018]) - 1.2).abs() < 1e-6);
        assert_eq!(catalog.conditional_passive(12).map(|p| p.kind), Some(167));
    }
}
