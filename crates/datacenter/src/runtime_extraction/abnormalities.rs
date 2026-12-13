// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormality extraction: durations, stat effects, ticks, chains and restrictions.

use std::{
    collections::{BTreeMap, HashSet},
    io,
};

use serde::Serialize;
use tera_assets::effects::AbnormalityEffectType as Effect;

use crate::{
    Document,
    cache::{AbnormalityTick, AbnormalityTooltipValue, TickResource},
};

use super::{fields, sheets};

#[derive(Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Abnormality {
    id: i32,
    duration_ms: i64,
    is_buff: bool,
    #[serde(skip_serializing_if = "crate::combat::is_zero")]
    attack_speed_bonus: i32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    by_skill_category: Vec<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_trigger: Option<crate::AbnormalityStackTrigger>,
    #[serde(skip_serializing_if = "is_zero_i64")]
    shield: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stat_effects: Vec<crate::StatEffect>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ticks: Vec<AbnormalityTick>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tooltip_values: Vec<AbnormalityTooltipValue>,
    /// Abnormalities applied when this one expires (`AbnormalityEffect` type 223, method 0).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    then_apply: Vec<u32>,
    /// Abnormalities ended with this one (type 264, method 0).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ends_with: Vec<u32>,
    /// HP change when the abnormality finishes (type 221).
    #[serde(skip_serializing_if = "Option::is_none")]
    hp_on_end: Option<crate::HpChange>,
    /// Cooldown multiplier of the skills in `by_skill_category` (type 208, methods 0 and 3).
    #[serde(skip_serializing_if = "Option::is_none")]
    cooldown_scale: Option<f32>,
    /// Forbids the skills in `by_skill_category`, or every skill without one (type 210).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    blocks_skills: bool,
    /// A marker without effect of its own (type 241), still shown and held.
    #[serde(skip)]
    marker: bool,
}

pub(super) fn abnormalities(doc: &Document) -> io::Result<Vec<Abnormality>> {
    let mut effects = BTreeMap::new();
    let mut durations = BTreeMap::new();
    let mut chained = HashSet::new();
    for sheet in sheets(doc, "Abnormality")? {
        for entry in doc.children(sheet)? {
            let attrs = fields(doc, Some(entry))?;
            let id = attrs.integer("id", 0);
            if id <= 0 {
                continue;
            }
            let duration = attrs.integer("time", 0);
            let duration_ms = if duration > 0 {
                i64::from(duration)
            } else if attrs.authored_flag("infinity") {
                600_000
            } else {
                60_000
            };
            let mut abnormality = Abnormality {
                id,
                duration_ms,
                is_buff: attrs.authored_flag("isBuff"),
                by_skill_category: attrs
                    .text("bySkillCategory")
                    .split(',')
                    .filter_map(|s| s.trim().parse().ok())
                    .filter(|&n| n > 0)
                    .collect(),
                ..Abnormality::default()
            };
            for child in doc.children(entry)? {
                if doc.name(child)? == "AbnormalityEffect" {
                    let attrs = fields(doc, Some(child))?;
                    let kind = attrs.integer("type", 0);
                    let value = attrs.float_or_text("value");
                    if kind == Effect::Marker.id() {
                        abnormality.marker = true;
                    }
                    if kind == Effect::Restraint.id() {
                        abnormality.blocks_skills = true;
                    }
                    if kind == Effect::SkillCooldown.id()
                        && matches!(attrs.integer("method", 0), 0 | 3)
                        && value.is_finite()
                        && value > 0.0
                    {
                        abnormality.cooldown_scale =
                            Some(abnormality.cooldown_scale.unwrap_or(1.0) * value);
                    }
                    if kind == Effect::HpChange.id()
                        && let method @ 1..=3 = attrs.integer("method", 0)
                        && let Ok(value) = attrs.text("value").trim().parse::<f64>()
                        && value.is_finite()
                    {
                        abnormality.hp_on_end = Some(crate::HpChange {
                            method: method as u8,
                            value,
                        });
                    }
                    if [Effect::ApplyAbnormality.id(), Effect::EndAbnormality.id()].contains(&kind)
                        && attrs.integer("method", 0) == 0
                        && let Ok(target) = attrs.text("value").trim().parse::<u32>()
                        && target > 0
                        && target != id as u32
                    {
                        let list = if kind == Effect::ApplyAbnormality.id() {
                            &mut abnormality.then_apply
                        } else {
                            &mut abnormality.ends_with
                        };
                        if !list.contains(&target) {
                            list.push(target);
                            chained.insert(target);
                        }
                    }
                    let mut stat_link = None;
                    for sub in doc.children(child)? {
                        if doc.name(sub)? == "StatLink" {
                            let link = fields(doc, Some(sub))?;
                            let source_type = link.integer("type", 0);
                            let ratio = link.float_or_text("ratio");
                            if source_type > 0 && ratio.is_finite() && ratio != 0.0 {
                                let min = attrs.float_or_text("min");
                                let max = attrs.float_or_text("max");
                                stat_link = Some(crate::StatLink {
                                    source_type: source_type as u16,
                                    ratio,
                                    min: if min.is_finite() { min } else { 0.0 },
                                    max: if max.is_finite() { max } else { 0.0 },
                                });
                            }
                        }
                    }
                    if value.is_finite() {
                        abnormality.accumulate(
                            kind,
                            attrs.integer("method", 0),
                            value,
                            attrs.integer("tickInterval", 0),
                            stat_link,
                        );
                        if kind == Effect::StackTrigger.id()
                            && let Ok(target) = attrs.text("value").parse::<u32>()
                            && target != id as u32
                            && let Some((threshold, no_refresh)) =
                                tera_assets::abnormality_stack_trigger(id as u32, target)
                        {
                            abnormality.stack_trigger = Some(crate::AbnormalityStackTrigger {
                                abnormality_id: target,
                                threshold,
                                no_refresh,
                                remaining_stacks: match attrs.integer("method", 0) {
                                    1 => threshold.saturating_sub(1),
                                    2 => 1.min(threshold.saturating_sub(1)),
                                    _ => 0,
                                },
                            });
                        }
                    }
                    let tooltip_value = attrs.decimal("value").or_else(|| {
                        let (first, _) = attrs.text("value").split_once(',')?;
                        first.trim().parse().ok()
                    });
                    if kind > 0
                        && let Some(value) = tooltip_value.map(|value| value as f32)
                        && value.is_finite()
                    {
                        abnormality.tooltip_values.push(AbnormalityTooltipValue {
                            effect_type: kind as u32,
                            value,
                        });
                    }
                }
            }
            let has_runtime_effect = abnormality.is_buff
                || [abnormality.attack_speed_bonus]
                    .iter()
                    .any(|&value| value != 0)
                || !abnormality.stat_effects.is_empty()
                || !abnormality.ticks.is_empty()
                || !abnormality.then_apply.is_empty()
                || !abnormality.ends_with.is_empty()
                || abnormality.hp_on_end.is_some()
                || abnormality.cooldown_scale.is_some()
                || abnormality.blocks_skills
                || abnormality.marker
                || abnormality.shield > 0;
            durations.insert(id as u32, abnormality.duration_ms);
            if has_runtime_effect || !abnormality.tooltip_values.is_empty() {
                if !has_runtime_effect {
                    abnormality.duration_ms = 0;
                }
                effects.insert(id, abnormality);
            }
        }
    }
    // A chained abnormality keeps its duration even when nothing else about it runs.
    for target in chained {
        let Some(&duration_ms) = durations.get(&target) else {
            continue;
        };
        let entry = effects.entry(target as i32).or_insert_with(|| Abnormality {
            id: target as i32,
            ..Abnormality::default()
        });
        if entry.duration_ms == 0 {
            entry.duration_ms = duration_ms;
        }
    }
    Ok(effects.into_values().collect())
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

impl Abnormality {
    fn accumulate(
        &mut self,
        kind: i32,
        method: i32,
        value: f32,
        interval: i32,
        stat_link: Option<crate::StatLink>,
    ) {
        // Creature stats (max HP and MP, power, endurance, critical factor and resist, impact,
        // balance, attack speed with 45 sharing 24's stat, damage taken and dealt) run through
        // the runtime stat engine.
        if matches!(
            Effect::from_id(kind),
            Some(
                Effect::MaxHp
                    | Effect::MaxMp
                    | Effect::Power
                    | Effect::Endurance
                    | Effect::CritFactor
                    | Effect::CritResist
                    | Effect::ImpactFactor
                    | Effect::BalanceFactor
                    | Effect::CritPower
                    | Effect::Threat
                    | Effect::AttackSpeed
                    | Effect::AttackSpeedCut
                    | Effect::SkillMoveRate
                    | Effect::MoveSpeed
                    | Effect::CombatMoveSpeed
                    | Effect::MoveSpeedPercent
                    | Effect::DamageTaken
                    | Effect::HealReceived
                    | Effect::DamageDealtMultiplier
                    | Effect::PhysicalAttack
                    | Effect::MagicalAttack
                    | Effect::PhysicalDefence
                    | Effect::MagicalDefence
                    | Effect::PhysicalCritPower
                    | Effect::MagicalCritPower
                    | Effect::PhysicalPiercing
                    | Effect::MagicalPiercing
                    | Effect::PhysicalIgnoreDefence
                    | Effect::MagicalIgnoreDefence
            )
        ) && (1..=4).contains(&method)
        {
            self.stat_effects.push(crate::StatEffect {
                kind: kind as u16,
                method: method as u8,
                value,
                stat_link,
            });
            return;
        }
        let bonus = |factor| {
            let value = if method == 3 {
                (value - 1.0) * factor
            } else {
                value
            };
            value.round_ties_even() as i32
        };
        match Effect::from_id(kind) {
            Some(Effect::SkillAttackSpeed) if method == 3 => {
                self.attack_speed_bonus = self.attack_speed_bonus.saturating_add(bonus(100.0));
            }
            // Flat absorb pools (`method` 0 or 2); the historical sheets author no percentages.
            Some(Effect::Shield) if value > 0.0 && matches!(method, 0 | 2) => {
                self.shield = self.shield.saturating_add(value.round() as i64);
            }
            Some(
                kind @ (Effect::PeriodicHpChange
                | Effect::PeriodicMpChange
                | Effect::PeriodicStaminaChange),
            ) if value != 0.0 && matches!(method, 2 | 3) => {
                // `method="3"` is a fraction of the maximum, `method="2"` a flat amount;
                // `tickInterval` is in seconds and zero applies once when the effect begins.
                self.ticks.push(AbnormalityTick {
                    resource: match kind {
                        Effect::PeriodicHpChange => TickResource::Hp,
                        Effect::PeriodicMpChange => TickResource::Mp,
                        _ => TickResource::Stamina,
                    },
                    interval_ms: interval.clamp(0, 3_600).unsigned_abs() * 1000,
                    value: if method == 3 {
                        value
                    } else {
                        value.clamp(-1_000_000.0, 1_000_000.0)
                    },
                    percent: method == 3,
                });
            }
            _ => {}
        }
    }
}
