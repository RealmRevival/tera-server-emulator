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
    /// category, on a creature stat (types 1-4 and 6-9) with method 1, 2 or 3.
    pub fn passive_stat_effect(&self, id: i32) -> Option<crate::StatEffect> {
        let effect = self.passivities.get(&id)?;
        (effect.condition == 0
            && effect.skill_category.is_none()
            && matches!(effect.r#type, 1..=4 | 6..=9)
            && (1..=3).contains(&effect.method)
            && effect.value.is_finite())
        .then_some(crate::StatEffect {
            kind: effect.r#type as u16,
            method: effect.method as u8,
            value: effect.value,
        })
    }

    /// Passivity `id` when it scales damage under a condition: damage taken (102), damage
    /// dealt (152) or skill power (161), authored as a share (method 3).
    pub fn conditional_passive(&self, id: i32) -> Option<crate::ConditionalPassive> {
        let effect = self.passivities.get(&id)?;
        (matches!(effect.r#type, 102 | 152 | 161)
            && effect.method == 3
            && effect.value.is_finite()
            && effect.value > 0.0)
            .then_some(crate::ConditionalPassive {
                kind: effect.r#type as u16,
                value: effect.value,
                condition: effect.condition,
                condition_value: effect.condition_value,
                mob_size: effect.mob_size,
                skill_category: effect.skill_category.filter(|&c| c != 9999),
            })
    }

    pub fn passive_run_speed(&self, skill_id: u64) -> i32 {
        i32::try_from(skill_id)
            .ok()
            .and_then(|id| self.passivities.get(&id))
            .filter(|effect| {
                effect.condition == 0
                    && effect.skill_category.is_none()
                    && tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                        == Some(tera_assets::effects::PassivityEffectType::RunSpeed)
                    && effect.method == 2
            })
            .map_or(0, |effect| effect.value.round_ties_even() as i32)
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
}
