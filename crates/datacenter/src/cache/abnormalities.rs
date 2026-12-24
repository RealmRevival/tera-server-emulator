// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormalities: their catalog entries, effects and lookups.

use super::*;
use std::time::Duration;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
#[serde(default)]
pub struct AbnormalityStats {
    pub(crate) id: u32,
    duration_ms: i64,
    pub attack_speed_bonus: i32,
    /// Damage the abnormality absorbs before HP drops (`AbnormalityEffect` type 227).
    pub shield: i64,
    /// Damage it absorbs for MP, after a shield (type 228).
    pub barrier: Option<Barrier>,
    /// A creature carries one abnormality of each kind; zero stands for a kind of its own.
    pub kind: i32,
    /// Decides between abnormalities of the same kind.
    pub level: i32,
    /// Which strength and resistance decide whether it lands: 1 weakening, 2 periodic damage,
    /// 3 stuns and other loss of control, 4 others.
    pub property: u8,
    /// The highest number is dropped first when a creature carries too many.
    pub priority: i32,
    /// It has no time limit.
    pub infinite: bool,
    /// It survives the death of its holder.
    pub kept_on_death: bool,
}

/// A pool that takes damage and costs its holder MP.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct Barrier {
    pub pool: i64,
    /// MP for each point of damage.
    pub mp_rate: f64,
}

/// An abnormality that begins once enough stacks of another have gathered (type 248).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub struct AbnormalityStackTrigger {
    pub abnormality_id: u32,
    pub threshold: u32,
    /// 1 takes all stacks but one, 2 takes one, others leave them.
    #[serde(default)]
    pub method: u8,
}

impl AbnormalityStackTrigger {
    /// Stacks of the counter after it triggered with `stacks`, on beginning or on a refresh.
    pub fn stacks_left(&self, stacks: u32, begins: bool) -> u32 {
        match self.method {
            1 => stacks.min(1),
            2 if !begins && stacks > 1 => stacks - 1,
            _ => stacks,
        }
    }
}

/// An abnormality that comes with another one and is renewed with it (type 264).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub struct Companion {
    pub abnormality_id: u32,
    /// It ends with its owner instead of running out on its own.
    #[serde(default)]
    pub ends_with_owner: bool,
}

/// Which end of an abnormality starts its follow-up.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum FollowUpTime {
    /// It ran out by itself.
    #[default]
    Expiry,
    /// A condition cancelled it.
    Cancel,
    AnyEnd,
}

/// An abnormality that begins when another one ends (type 223).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "PascalCase")]
pub struct FollowUp {
    pub abnormality_id: u32,
    #[serde(default)]
    pub after: FollowUpTime,
    /// It also begins on a dead holder (method 1).
    #[serde(default)]
    pub always: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AbnormalityEntry {
    #[serde(default)]
    by_skill_category: Vec<i32>,
    #[serde(flatten)]
    pub(crate) stats: AbnormalityStats,
    #[serde(default)]
    is_buff: bool,
    #[serde(default)]
    immunity: u32,
    #[serde(default)]
    stat_effects: Vec<StatEffect>,
    #[serde(default)]
    skill_effects: Vec<SkillEffect>,
    #[serde(default)]
    ticks: Vec<AbnormalityTick>,
    #[serde(default)]
    tooltip_values: Vec<AbnormalityTooltipValue>,
    #[serde(default)]
    follow_ups: Vec<FollowUp>,
    #[serde(default)]
    companions: Vec<Companion>,
    #[serde(default)]
    stack_triggers: Vec<AbnormalityStackTrigger>,
    #[serde(default)]
    hp_on_end: Option<HpChange>,
    #[serde(default)]
    hp_at_once: Option<HpChange>,
    #[serde(default)]
    cooldown_scale: Option<f32>,
    #[serde(default)]
    charge_speed: Option<f32>,
    #[serde(default)]
    weak_arc: Option<f32>,
    #[serde(default)]
    stamina_on_begin: i32,
    #[serde(default)]
    stamina_share_on_begin: f32,
    #[serde(default)]
    cooldown_resets: Vec<i32>,
    #[serde(default)]
    blocks_skills: bool,
    #[serde(default)]
    block_scale: Option<f32>,
    #[serde(default)]
    rebirth: Option<Rebirth>,
    #[serde(default)]
    auras: Vec<Aura>,
    #[serde(default)]
    pulses: Vec<Aura>,
    #[serde(default)]
    cleanses: Option<i32>,
    #[serde(default)]
    stamina_on_end: Option<StaminaOnEnd>,
}

/// Class resource an abnormality gives when it ends (type 262).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct StaminaOnEnd {
    pub value: f32,
    /// The value is a share of the maximum.
    pub share: bool,
}

/// What an abnormality gives to the party around its holder (type 226).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct Aura {
    pub abnormality_id: u32,
    pub radius: f32,
    /// Seconds between two looks at who stands in it.
    pub interval: u32,
    /// The holder has it too.
    #[serde(default)]
    pub own: bool,
}

/// The resurrection an abnormality offers its holder on death (type 229).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct Rebirth {
    /// Of the maximum HP.
    pub share: f32,
    /// MP come back by the same share; without it none do.
    #[serde(default)]
    pub mp: bool,
}

/// An HP change an abnormality makes when it runs out (`AbnormalityEffect` type 221): method
/// 1 sets HP, 2 adds `value`, 3 adds `value − 1` times the current HP or the maximum.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct HpChange {
    pub method: u8,
    pub value: f64,
    /// Method 3 takes its share of the maximum, once per stack, instead of the current HP.
    #[serde(default)]
    pub of_maximum: bool,
}

impl HpChange {
    /// The signed change at `hp` of `max` with `stacks` stacks. HP is never set to zero.
    pub fn amount(&self, hp: i64, max: i64, stacks: u32) -> i64 {
        let change = match self.method {
            1 if self.value > 0.0 => self.value.min(max as f64) - hp as f64,
            1 => 0.0,
            2 => self.value,
            _ if self.of_maximum => max as f64 * (self.value - 1.0) * f64::from(stacks),
            _ => hp as f64 * (self.value - 1.0),
        };
        change.round() as i64
    }
}

/// The share of a stat of the caster that an effect adds to its value. The client data leaves
/// it out (`combat/abnormality_stat_links.tsv`).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct StatLink {
    pub source_type: u16,
    pub ratio: f32,
}

/// One authored stat change (`AbnormalityEffect` or passivity `type`, `method`, `value`).
///
/// Methods, in application order: `1` sets the stat, `2` adds to
/// it, `3` adds a share of a base (so percentages add up rather than compound), `4` multiplies
/// the result.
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

impl StatEffect {
    /// The effect with `strength` times its value, which counts before the method: 1.1 makes
    /// 1.32 of a share of 1.2. What it draws from its caster stays.
    pub fn strengthened(self, strength: f64) -> Self {
        Self {
            value: (f64::from(self.value) * strength) as f32,
            ..self
        }
    }
}

/// An abnormality effect read when its holder uses a skill, deals a hit or is hit, instead of
/// changing a stat: damage taken (`AbnormalityEffect` type 104), healing received (105),
/// damage dealt (162), critical chance (167) and MP cost (230).
///
/// It works only for skills that carry every category of its abnormality.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct SkillEffect {
    #[serde(rename = "Type")]
    pub kind: u16,
    pub method: u8,
    pub value: f32,
    /// Creatures on the other side of the hit it is limited to; `None` for everyone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<crate::PassiveTarget>,
    /// Bounds of the healing received so far (105), of the factor rolled per hit (162), or of the
    /// number of targets that counts (253).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[f32; 2]>,
    /// What each further target adds to the value (253).
    #[serde(default, skip_serializing_if = "crate::combat::is_zero_f32")]
    pub step: f32,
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
    /// Milliseconds between changes, at least one second.
    pub interval_ms: u32,
    /// Fraction of the maximum when `percent`, otherwise a flat amount. Negative drains.
    pub value: f32,
    pub percent: bool,
    /// Bounds of the change of one stack, where they are known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<[f64; 2]>,
}

impl AbnormalityTick {
    /// Time between two changes; creatures without an authored one change once a second.
    pub fn interval(&self) -> Duration {
        Duration::from_millis(match self.interval_ms {
            0 => 1_000,
            interval => u64::from(interval),
        })
    }

    /// Time from the beginning of an abnormality that lasts `lasts` to its first change. One
    /// shorter than the one-second beat still changes once, when it ends.
    pub fn first_after(&self, lasts: Duration) -> Duration {
        let interval = self.interval();
        if interval <= Duration::from_secs(1) {
            interval.min(lasts)
        } else {
            interval
        }
    }

    /// The same tick with HP and MP changes `strength` times as strong. The bounds stay.
    pub fn strengthened(self, strength: f64) -> Self {
        match self.resource {
            TickResource::Hp | TickResource::Mp => Self {
                value: (f64::from(self.value) * strength) as f32,
                ..self
            },
            TickResource::Stamina => self,
        }
    }

    /// The signed change this tick applies to a resource with maximum `max`.
    pub fn amount(&self, max: i64, stacks: u32) -> i64 {
        let mut change = f64::from(self.value);
        if self.percent {
            change *= max as f64;
        }
        if let Some([least, most]) = self.limits {
            change = change.max(least).min(most);
        }
        (change * f64::from(stacks)).round() as i64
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

    /// The kind of abnormality `id`; `0` for a kind of its own.
    pub fn abnormality_kind(&self, id: u32) -> i32 {
        self.abnormality_stats(id).kind
    }

    /// Stat changes of abnormality `id` (see [`crate::StatEffect`]).
    pub fn abnormality_stat_effects(&self, id: u32) -> &[crate::StatEffect] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.stat_effects.as_slice())
    }

    /// What abnormality `id` does to skills and hits (see [`crate::SkillEffect`]).
    pub fn abnormality_skill_effects(&self, id: u32) -> &[crate::SkillEffect] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.skill_effects.as_slice())
    }

    /// The skill categories abnormality `id` names.
    pub fn abnormality_categories(&self, id: u32) -> &[i32] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.by_skill_category.as_slice())
    }

    /// Bit mask of the immunities abnormality `id` gives (effect 245, `method`).
    pub fn abnormality_immunity(&self, id: u32) -> u32 {
        self.abnormalities
            .get(&id)
            .map_or(0, |entry| entry.immunity)
    }

    pub fn abnormality_is_buff(&self, id: u32) -> bool {
        self.abnormalities
            .get(&id)
            .is_some_and(|entry| entry.is_buff)
    }

    /// What abnormality `id` offers its holder on death (effect 229).
    pub fn abnormality_rebirth(&self, id: u32) -> Option<tera_assets::Resurrection> {
        let rebirth = self.abnormalities.get(&id)?.rebirth?;
        let share = f64::from(rebirth.share);
        Some(tera_assets::Resurrection {
            hp: share,
            mp: if rebirth.mp { share } else { 0.0 },
        })
    }

    /// Whether `removal` takes `id` off, or a stack of it.
    pub fn abnormality_removed(&self, id: u32, removal: tera_assets::Removal) -> bool {
        use tera_assets::Removal;
        match removal {
            Removal::Kind { kind, level } => self
                .abnormalities
                .get(&id)
                .is_some_and(|entry| entry.stats.kind == kind && entry.stats.level <= level),
            Removal::Whole(removed) | Removal::Stack(removed) => id == removed,
            Removal::Buffs { level } => {
                let entry = self.abnormalities.get(&id);
                entry.is_some_and(|entry| entry.is_buff && entry.stats.level <= level)
                    && !tera_assets::uncleansable(id)
            }
        }
    }

    /// Whether `cleanse` takes `id` off.
    pub fn abnormality_cleansed(&self, id: u32, cleanse: &tera_assets::Cleanse) -> bool {
        self.abnormalities.get(&id).is_some_and(|entry| {
            cleanse
                .level
                .is_some_and(|level| entry.stats.level <= level)
                && if cleanse.kinds.is_empty() {
                    !entry.is_buff && !tera_assets::uncleansable(id)
                } else {
                    cleanse.kinds.contains(&entry.stats.kind)
                }
        })
    }

    /// What abnormality `id` gives to the party around its holder (effect 226).
    pub fn abnormality_auras(&self, id: u32) -> &[Aura] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.auras.as_slice())
    }

    /// The abnormality that whoever puts abnormality `id` on somebody gets itself (effect 352).
    pub fn abnormality_for_caster(&self, id: u32) -> Option<u32> {
        let own = self
            .abnormality_effect_value(id, tera_assets::effects::AbnormalityEffectType::ForCaster)?;
        (own > 0.0).then_some(own as u32)
    }

    /// The category of the skills for which abnormality `id` opens a weak side on a monster
    /// (effect 357), and how many degrees wide that is.
    pub fn abnormality_weak_direction(&self, id: u32) -> Option<(i32, f32)> {
        let effect = tera_assets::effects::AbnormalityEffectType::WeakDirection;
        let category = self.abnormality_effect_value(id, effect)? as i32;
        Some((category, self.abnormalities.get(&id)?.weak_arc?))
    }

    /// How much of the health a creature with abnormality `id` loses counts for the points of a
    /// Guardian Legion mission (effect 325).
    pub fn abnormality_mission_rate(&self, id: u32) -> Option<f64> {
        const MISSION_RATE: u32 = 325;
        let mut values = self.abnormality_tooltip_values(id).iter();
        let found = values.find(|value| value.effect_type == MISSION_RATE);
        found.map(|value| f64::from(value.value))
    }

    /// The first value that abnormality `id` has for `effect`.
    pub fn abnormality_effect_value(
        &self,
        id: u32,
        effect: tera_assets::effects::AbnormalityEffectType,
    ) -> Option<f32> {
        let mut values = self.abnormality_tooltip_values(id).iter();
        let found = values.find(|value| value.effect_type == effect.id() as u32);
        found.map(|value| value.value)
    }

    /// Whether abnormality `id` takes control of its holder: a stun (effect 211) or one of the
    /// effects 212, 246 (forced reaction) and 340.
    pub fn abnormality_takes_control(&self, id: u32) -> bool {
        self.abnormality_tooltip_values(id)
            .iter()
            .any(|value| matches!(value.effect_type, 211 | 212 | 246 | 340))
    }

    /// Abnormalities that begin when `id` ends (effect 223).
    pub fn abnormality_follow_ups(&self, id: u32) -> &[FollowUp] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.follow_ups.as_slice())
    }

    /// Abnormalities that begin once `id` has gathered enough stacks (effect 248).
    pub fn abnormality_stack_triggers(&self, id: u32) -> &[AbnormalityStackTrigger] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.stack_triggers.as_slice())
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

    /// Multiplier of abnormality `id` on the speed at which a skill with `categories` charges.
    pub fn abnormality_charge_speed(&self, id: u32, categories: &[i32]) -> f64 {
        let Some(entry) = self.abnormalities.get(&id) else {
            return 1.0;
        };
        let covered = entry.by_skill_category.is_empty()
            || entry
                .by_skill_category
                .iter()
                .any(|category| *category == 9999 || categories.contains(category));
        entry
            .charge_speed
            .filter(|_| covered)
            .map_or(1.0, f64::from)
    }

    /// The skill categories whose cooldowns abnormality `id` ends when it begins.
    pub fn abnormality_cooldown_resets(&self, id: u32) -> &[i32] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| &entry.cooldown_resets)
    }

    /// The class resource abnormality `id` gives when it begins or is renewed to somebody who can
    /// hold `most`.
    pub fn abnormality_stamina_on_begin(&self, id: u32, most: i32) -> i32 {
        self.abnormalities.get(&id).map_or(0, |entry| {
            let share = f64::from(entry.stamina_share_on_begin) * f64::from(most);
            entry.stamina_on_begin + share.round() as i32
        })
    }

    /// The class resource abnormality `id` gives with its end to somebody who can hold `most`.
    pub fn abnormality_stamina_on_end(&self, id: u32, most: i32) -> i32 {
        let gain = self
            .abnormalities
            .get(&id)
            .and_then(|entry| entry.stamina_on_end);
        gain.map_or(0, |gain| {
            let most = if gain.share { most as f32 } else { 1.0 };
            (gain.value * most).round() as i32
        })
    }

    /// What abnormality `id` gives the party around its holder at every beat (64, 66, 67). It
    /// lasts as long as it does, wherever the holder goes.
    pub fn abnormality_pulses(&self, id: u32) -> &[Aura] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.pulses.as_slice())
    }

    /// The highest level of debuffs that abnormality `id` takes off its holder (290).
    pub fn abnormality_cleanses(&self, id: u32) -> Option<i32> {
        self.abnormalities.get(&id)?.cleanses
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

    /// Multiplier abnormality `id` puts on its carrier's block value (effect 113), and the
    /// categories of the attacks it counts against; none mean every attack.
    pub fn abnormality_block_scale(&self, id: u32) -> Option<(f32, &[i32])> {
        let entry = self.abnormalities.get(&id)?;
        Some((entry.block_scale?, &entry.by_skill_category))
    }

    /// HP change abnormality `id` makes when it finishes (effect 221).
    pub fn abnormality_hp_on_end(&self, id: u32) -> Option<crate::HpChange> {
        self.abnormalities
            .get(&id)
            .and_then(|entry| entry.hp_on_end)
    }

    /// HP change abnormality `id` makes when it begins or is renewed (effect 260).
    pub fn abnormality_hp_at_once(&self, id: u32) -> Option<crate::HpChange> {
        self.abnormalities
            .get(&id)
            .and_then(|entry| entry.hp_at_once)
    }

    /// Abnormalities that come with `id` (effect 264).
    pub fn abnormality_companions(&self, id: u32) -> &[Companion] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.companions.as_slice())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_final_hp_share_refers_to_the_maximum_or_the_current_hp() {
        let heal = |of_maximum| HpChange {
            method: 3,
            value: 1.15,
            of_maximum,
        };
        assert_eq!(heal(true).amount(40_000, 100_000, 1), 15_000);
        assert_eq!(heal(true).amount(40_000, 100_000, 2), 30_000);
        assert_eq!(heal(false).amount(40_000, 100_000, 2), 6_000);
        let set = |value| HpChange {
            method: 1,
            value,
            of_maximum: false,
        };
        assert_eq!(set(100.0).amount(40_000, 100_000, 1), -39_900);
        assert_eq!(set(0.0).amount(40_000, 100_000, 1), 0);
    }

    #[test]
    fn periodic_changes_are_bounded_per_stack() {
        let tick = |percent, value, limits| AbnormalityTick {
            resource: TickResource::Hp,
            interval_ms: 1_000,
            value,
            percent,
            limits,
        };
        assert_eq!(tick(true, -0.016, None).amount(100_000, 1), -1_600);
        let bounded = tick(true, -0.016, Some([-1_000_000.0, 0.0]));
        assert_eq!(bounded.amount(100_000, 3), -4_800);
        assert_eq!(bounded.amount(1_000_000_000, 3), -3_000_000);
        assert_eq!(tick(false, 500.0, Some([0.0, 0.0])).amount(100, 1), 0);
    }
}
