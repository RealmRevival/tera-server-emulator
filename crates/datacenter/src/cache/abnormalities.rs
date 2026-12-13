// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormalities: their catalog entries, effects and lookups.

use super::*;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
#[serde(default)]
pub struct AbnormalityStats {
    pub(crate) id: u32,
    duration_ms: i64,
    pub attack_speed_bonus: i32,
    pub stack_trigger: Option<AbnormalityStackTrigger>,
    /// Damage the abnormality absorbs before HP drops (`AbnormalityEffect` type 227).
    pub shield: i64,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AbnormalityStackTrigger {
    pub abnormality_id: u32,
    pub threshold: u32,
    pub no_refresh: bool,
    #[serde(default)]
    pub remaining_stacks: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AbnormalityEntry {
    #[serde(default)]
    by_skill_category: Vec<i32>,
    #[serde(flatten)]
    pub(crate) stats: AbnormalityStats,
    #[serde(default)]
    stat_effects: Vec<StatEffect>,
    #[serde(default)]
    ticks: Vec<AbnormalityTick>,
    #[serde(default)]
    tooltip_values: Vec<AbnormalityTooltipValue>,
    #[serde(default)]
    then_apply: Vec<u32>,
    #[serde(default)]
    ends_with: Vec<u32>,
    #[serde(default)]
    hp_on_end: Option<HpChange>,
    #[serde(default)]
    cooldown_scale: Option<f32>,
    #[serde(default)]
    blocks_skills: bool,
}

/// An HP change an abnormality makes when it finishes (`AbnormalityEffect` type 221): method
/// 1 sets HP, 2 adds `value`, 3 adds `value − 1` times the maximum.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct HpChange {
    pub method: u8,
    pub value: f64,
}

impl HpChange {
    /// HP after the change, between zero and `max`.
    pub fn apply(&self, hp: i64, max: i64) -> i64 {
        let next = match self.method {
            1 => self.value,
            2 => hp as f64 + self.value,
            _ => hp as f64 + max as f64 * (self.value - 1.0),
        };
        (next.round() as i64).clamp(0, max)
    }
}

/// Dynamic stat scaling from the caster's stat (`AbnormalityEffect/StatLink`, GF 110+).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct StatLink {
    pub source_type: u16,
    pub ratio: f32,
    #[serde(default)]
    pub min: f32,
    #[serde(default)]
    pub max: f32,
}

/// One authored stat change (`AbnormalityEffect` or passivity `type`, `method`, `value`).
///
/// Methods, in the order the historical server applies them: `1` sets the stat, `2` adds to
/// it, `3` adds a share of the stat as it stands after methods 1 and 2 (so percentages add up
/// rather than compound), `4` multiplies the result.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct StatEffect {
    #[serde(rename = "Type")]
    pub kind: u16,
    pub method: u8,
    pub value: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stat_link: Option<StatLink>,
}

/// Resource a periodic abnormality effect changes (`AbnormalityEffect` types 51, 52 and 53).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum TickResource {
    Hp,
    Mp,
    Stamina,
}

/// One periodic HP or MP change of an abnormality.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct AbnormalityTick {
    pub resource: TickResource,
    /// Milliseconds between changes; zero changes once when the abnormality begins.
    pub interval_ms: u32,
    /// Fraction of the maximum when `percent`, otherwise a flat amount. Negative drains.
    pub value: f32,
    pub percent: bool,
}

impl AbnormalityTick {
    /// The signed change this tick applies to a resource with maximum `max`.
    pub fn amount(&self, max: i64) -> i64 {
        if self.percent {
            (max as f64 * f64::from(self.value)).round() as i64
        } else {
            f64::from(self.value).round() as i64
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AbnormalityTooltipValue {
    pub effect_type: u32,
    pub value: f32,
}

impl RuntimeCatalog {
    pub fn abnormality_duration(&self, id: u32) -> Option<u64> {
        self.abnormalities
            .get(&id)
            .and_then(|effect| u64::try_from(effect.stats.duration_ms).ok())
            .filter(|&duration| duration > 0)
    }

    /// Global stats omit bonuses limited to a particular skill family.
    pub fn attack_speed_for(&self, id: u32, categories: &[i32]) -> i32 {
        let Some(entry) = self.abnormalities.get(&id) else {
            return 0;
        };
        if entry.by_skill_category.is_empty()
            || entry
                .by_skill_category
                .iter()
                .any(|c| categories.contains(c))
        {
            entry.stats.attack_speed_bonus
        } else {
            0
        }
    }

    pub fn abnormality_stats(&self, id: u32) -> AbnormalityStats {
        self.abnormalities
            .get(&id)
            .map_or_else(AbnormalityStats::default, |entry| entry.stats)
    }

    /// Stat changes of abnormality `id` (see [`crate::StatEffect`]).
    pub fn abnormality_stat_effects(&self, id: u32) -> &[crate::StatEffect] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.stat_effects.as_slice())
    }

    /// Abnormalities applied when `id` expires (effect 223).
    pub fn abnormality_then_apply(&self, id: u32) -> &[u32] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.then_apply.as_slice())
    }

    /// Cooldown multiplier abnormality `id` applies to a skill with `categories` (effect 208);
    /// an abnormality without categories, or with `9999`, covers every skill.
    pub fn abnormality_cooldown_scale(&self, id: u32, categories: &[i32]) -> f64 {
        let Some(entry) = self.abnormalities.get(&id) else {
            return 1.0;
        };
        let Some(scale) = entry.cooldown_scale else {
            return 1.0;
        };
        let covered = entry.by_skill_category.is_empty()
            || entry
                .by_skill_category
                .iter()
                .any(|category| *category == 9999 || categories.contains(category));
        if covered { f64::from(scale) } else { 1.0 }
    }

    /// Whether abnormality `id` forbids a skill with `categories` (effect 210): the skills of
    /// its `bySkillCategory`, or every skill when it names none or `9999`.
    pub fn abnormality_blocks_skill(&self, id: u32, categories: &[i32]) -> bool {
        self.abnormalities.get(&id).is_some_and(|entry| {
            entry.blocks_skills
                && (entry.by_skill_category.is_empty()
                    || entry
                        .by_skill_category
                        .iter()
                        .any(|category| *category == 9999 || categories.contains(category)))
        })
    }

    /// HP change abnormality `id` makes when it finishes (effect 221).
    pub fn abnormality_hp_on_end(&self, id: u32) -> Option<crate::HpChange> {
        self.abnormalities
            .get(&id)
            .and_then(|entry| entry.hp_on_end)
    }

    /// Abnormalities that end together with `id` (effect 264).
    pub fn abnormality_ends_with(&self, id: u32) -> &[u32] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.ends_with.as_slice())
    }

    /// Periodic HP and MP changes of abnormality `id`.
    pub fn abnormality_ticks(&self, id: u32) -> &[crate::AbnormalityTick] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.ticks.as_slice())
    }

    pub fn abnormality_tooltip_values(&self, id: u32) -> &[AbnormalityTooltipValue] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| &entry.tooltip_values)
    }

    /// Whether abnormality `id` authors an effect of type `effect`.
    pub fn abnormality_has_effect(
        &self,
        id: u32,
        effect: tera_assets::effects::AbnormalityEffectType,
    ) -> bool {
        self.abnormality_tooltip_values(id)
            .iter()
            .any(|value| value.effect_type == effect.id() as u32)
    }
}
