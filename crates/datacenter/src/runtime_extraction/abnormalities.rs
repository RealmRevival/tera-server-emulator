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

use super::{fields, rows, sheets};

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
    kind: i32,
    level: i32,
    #[serde(skip_serializing_if = "crate::combat::is_zero_u8")]
    property: u8,
    priority: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    infinite: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    kept_on_death: bool,
    /// Abnormalities that begin at a stack count (type 248).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stack_triggers: Vec<crate::AbnormalityStackTrigger>,
    #[serde(skip_serializing_if = "is_zero_i64")]
    shield: i64,
    /// What absorbs damage for MP (type 228).
    #[serde(skip_serializing_if = "Option::is_none")]
    barrier: Option<crate::Barrier>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stat_effects: Vec<crate::StatEffect>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    skill_effects: Vec<crate::SkillEffect>,
    /// Immunities as a bit mask (type 245, `method`).
    #[serde(skip_serializing_if = "is_zero_u32")]
    immunity: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ticks: Vec<AbnormalityTick>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tooltip_values: Vec<AbnormalityTooltipValue>,
    /// Abnormalities that begin when this one ends (type 223).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    follow_ups: Vec<crate::FollowUp>,
    /// Abnormalities that come with this one (type 264).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    companions: Vec<crate::Companion>,
    /// HP change when the abnormality finishes (type 221).
    #[serde(skip_serializing_if = "Option::is_none")]
    hp_on_end: Option<crate::HpChange>,
    /// HP change when the abnormality begins or is renewed (type 260).
    #[serde(skip_serializing_if = "Option::is_none")]
    hp_at_once: Option<crate::HpChange>,
    /// Cooldown multiplier of the skills in `by_skill_category` (type 208, methods 0 and 3).
    #[serde(skip_serializing_if = "Option::is_none")]
    cooldown_scale: Option<f32>,
    /// Multiplier on the speed at which the skills in `by_skill_category`, or all, charge (types
    /// 236 and 29, method 3).
    #[serde(skip_serializing_if = "Option::is_none")]
    charge_speed: Option<f32>,
    /// The width of the weak side that it opens on a monster, in degrees (type 357).
    #[serde(skip_serializing_if = "Option::is_none")]
    weak_arc: Option<f32>,
    /// Class resource the carrier gets when it begins or is renewed (type 280).
    #[serde(skip_serializing_if = "crate::combat::is_zero")]
    stamina_on_begin: i32,
    /// The same as a share of its maximum (method 3: 1.03 gives 3%).
    #[serde(skip_serializing_if = "crate::combat::is_zero_f32")]
    stamina_share_on_begin: f32,
    /// Skill categories whose cooldown ends when it begins (type 169, methods 0 and 3).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cooldown_resets: Vec<i32>,
    /// Forbids the skills in `by_skill_category`, or every skill without one (type 210).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    blocks_skills: bool,
    /// Multiplier of the carrier's block value (type 113, method 3) against skills in
    /// `by_skill_category`, or against every attack without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    block_scale: Option<f32>,
    /// What it offers its holder on death (type 229).
    #[serde(skip_serializing_if = "Option::is_none")]
    rebirth: Option<crate::Rebirth>,
    /// What it gives to the party around its holder (type 226).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    auras: Vec<crate::Aura>,
    /// What it gives the party nearby at each beat (types 64, 66 and 67).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pulses: Vec<crate::Aura>,
    /// The highest level of debuffs it takes off its holder (type 290, method 2).
    #[serde(skip_serializing_if = "Option::is_none")]
    cleanses: Option<i32>,
    /// The class resource it gives when it ends (type 262).
    #[serde(skip_serializing_if = "Option::is_none")]
    stamina_on_end: Option<crate::StaminaOnEnd>,
}

/// Duration sent for an abnormality without a time limit.
const UNLIMITED_MS: i64 = i32::MAX as i64;

/// The abnormality an effect value names, unless it is `own` or none.
fn linked(value: &str, own: i32) -> Option<u32> {
    let target = value.trim().parse::<u32>().ok()?;
    (target > 0 && target != own as u32).then_some(target)
}

pub(super) fn abnormalities(doc: &Document) -> io::Result<Vec<Abnormality>> {
    let mut effects = BTreeMap::new();
    let mut unlimited = HashSet::new();
    let mut unknown_companions = Vec::new();
    // The effect does not say how wide the side is, but the client has a picture for one width.
    let mut weak_arc = None;
    rows(doc, "DirectionalWeakPointEffectData", |row| {
        weak_arc = weak_arc.or(Some(row.integer("range", 0) as f32).filter(|&range| range > 0.0));
    })?;
    for sheet in sheets(doc, "Abnormality")? {
        for entry in doc.children(sheet)? {
            let attrs = fields(doc, Some(entry))?;
            let id = attrs.integer("id", 0);
            if id <= 0 {
                continue;
            }
            let duration = attrs.integer("time", 0);
            let infinite = attrs.authored_flag("infinity");
            let duration_ms = if infinite {
                UNLIMITED_MS
            } else if duration > 0 {
                i64::from(duration)
            } else {
                60_000
            };
            if infinite {
                unlimited.insert(id as u32);
            }
            let mut abnormality = Abnormality {
                id,
                duration_ms,
                is_buff: attrs.authored_flag("isBuff"),
                kind: attrs.integer("kind", 0),
                level: attrs.integer("level", 0),
                property: attrs.integer("property", 0).clamp(0, 4) as u8,
                priority: attrs.integer("priority", 0),
                infinite,
                kept_on_death: attrs.authored_flag("notCareDeath")
                    || attrs.authored_flag("canHold"),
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
                    if kind == Effect::WeakDirection.id() {
                        abnormality.weak_arc = weak_arc;
                    }
                    if kind == Effect::Restraint.id() {
                        abnormality.blocks_skills = true;
                    }
                    if kind == Effect::Immunity.id() {
                        abnormality.immunity |=
                            u32::try_from(attrs.integer("method", 0)).unwrap_or(0);
                    }
                    if kind == Effect::SkillCooldown.id()
                        && matches!(attrs.integer("method", 0), 0 | 3)
                        && value.is_finite()
                        && value > 0.0
                    {
                        abnormality.cooldown_scale =
                            Some(abnormality.cooldown_scale.unwrap_or(1.0) * value);
                    }
                    let method = attrs.integer("method", 0);
                    if (kind == Effect::SkillChargeSpeed.id() || kind == Effect::ChargeBoost.id())
                        && method == 3
                        && value.is_finite()
                        && value > 0.0
                    {
                        let speed = abnormality.charge_speed.unwrap_or(1.0);
                        abnormality.charge_speed = Some(speed * value);
                    }
                    if kind == Effect::LinkedCooldownReset.id()
                        && matches!(method, 0 | 3)
                        && value >= 1.0
                    {
                        abnormality
                            .cooldown_resets
                            .push(value.round_ties_even() as i32);
                    }
                    if kind == Effect::StaminaAtOnce.id() && method == 2 && value.is_finite() {
                        abnormality.stamina_on_begin += value.round_ties_even() as i32;
                    }
                    if kind == Effect::StaminaOnEnd.id()
                        && matches!(method, 2 | 3)
                        && value.is_finite()
                    {
                        abnormality.stamina_on_end = Some(crate::StaminaOnEnd {
                            value,
                            share: method == 3,
                        });
                    }
                    if kind == Effect::Cleanse.id() && method == 2 && value > 0.0 {
                        abnormality.cleanses = Some(value as i32);
                    }
                    if kind == Effect::StaminaGain.id() && value.is_finite() {
                        if method == 3 {
                            abnormality.stamina_share_on_begin += value - 1.0;
                        } else {
                            abnormality.stamina_on_begin += value.round_ties_even() as i32;
                        }
                    }
                    if kind == Effect::BlockValue.id()
                        && attrs.integer("method", 0) == 3
                        && value.is_finite()
                    {
                        abnormality.block_scale = Some(
                            abnormality
                                .block_scale
                                .map_or(value, |scale| scale + value - 1.0),
                        );
                    }
                    if kind == Effect::Rebirth.id() && value.is_finite() && value > 0.0 {
                        abnormality.rebirth = Some(crate::Rebirth {
                            share: value.min(1.0),
                            mp: attrs.integer("method", 0) == 1,
                        });
                    }
                    if kind == Effect::HpChange.id()
                        && let method @ 1..=3 = attrs.integer("method", 0)
                        && let Ok(value) = attrs.text("value").trim().parse::<f64>()
                        && value.is_finite()
                    {
                        abnormality.hp_on_end = Some(crate::HpChange {
                            method: method as u8,
                            value,
                            of_maximum: variation(id, kind, value) == Some(1.0),
                        });
                    }
                    if kind == Effect::HpAtOnce.id()
                        && matches!(method, 2 | 3)
                        && let Ok(value) = attrs.text("value").trim().parse::<f64>()
                        && value.is_finite()
                    {
                        abnormality.hp_at_once = Some(crate::HpChange {
                            method: method as u8,
                            value,
                            of_maximum: true,
                        });
                    }
                    if let Some(target) = linked(attrs.text("value"), id) {
                        let variation = variation(id, kind, f64::from(target));
                        let method = attrs.integer("method", 0);
                        match Effect::from_id(kind) {
                            // Variation 2 waits for a signal no known event gives.
                            Some(Effect::ApplyAbnormality) if variation != Some(2.0) => {
                                abnormality.follow_ups.push(crate::FollowUp {
                                    abnormality_id: target,
                                    after: match variation {
                                        None | Some(0.0) => crate::FollowUpTime::Expiry,
                                        Some(3.0) => crate::FollowUpTime::Cancel,
                                        Some(_) => crate::FollowUpTime::AnyEnd,
                                    },
                                    always: method == 1,
                                });
                            }
                            Some(Effect::Companion) => {
                                if variation.is_none() {
                                    unknown_companions.push((id, target));
                                }
                                abnormality.companions.push(crate::Companion {
                                    abnormality_id: target,
                                    ends_with_owner: variation == Some(1.0),
                                });
                            }
                            // Method 2 is for friends who were recruited. The radius is not in
                            // the client data.
                            Some(Effect::PartyAura) if method != 2 => {
                                if let Some(radius) = variation {
                                    abnormality.auras.push(crate::Aura {
                                        abnormality_id: target,
                                        radius: radius as f32,
                                        interval: attrs.integer("tickInterval", 1).max(1) as u32,
                                        own: matches!(method, 1 | 4),
                                    });
                                }
                            }
                            Some(Effect::PartyPulse | Effect::AlliesPulse | Effect::GroupPulse) => {
                                if let Some(radius) = variation.filter(|&radius| radius > 0.0) {
                                    abnormality.pulses.push(crate::Aura {
                                        abnormality_id: target,
                                        radius: radius as f32,
                                        interval: attrs.integer("tickInterval", 1).max(1) as u32,
                                        own: true,
                                    });
                                }
                            }
                            Some(Effect::StackTrigger) => {
                                let threshold =
                                    tera_assets::abnormality_stack_trigger(id as u32, target);
                                abnormality
                                    .stack_triggers
                                    .extend(threshold.map(|threshold| {
                                        crate::AbnormalityStackTrigger {
                                            abnormality_id: target,
                                            threshold,
                                            method: method.clamp(0, 2) as u8,
                                        }
                                    }));
                            }
                            _ => {}
                        }
                    }
                    if value.is_finite() {
                        abnormality.accumulate(
                            kind,
                            attrs.integer("method", 0),
                            value,
                            attrs.integer("tickInterval", 0),
                        );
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
            // One without an effect the server knows still runs its time: skills, areas and the
            // AI of monsters ask for it, and the client shows it.
            effects.insert(id, abnormality);
        }
    }
    // Whether a companion only the current client data has ends with its owner is unknown. It
    // runs out on its own, like one without the attribute; one without a time limit would stay
    // for good, so it ends with its owner.
    for (owner, target) in unknown_companions {
        if unlimited.contains(&target)
            && let Some(entry) = effects.get_mut(&owner)
        {
            for companion in &mut entry.companions {
                companion.ends_with_owner |= companion.abnormality_id == target;
            }
        }
    }
    Ok(effects.into_values().collect())
}

/// The curated parameter of an effect, `None` where it is unknown.
fn variation(id: i32, effect: i32, value: f64) -> Option<f64> {
    tera_assets::abnormality_effect_rule(id as u32, effect, value).map(|rule| rule.variation)
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

impl Abnormality {
    fn accumulate(&mut self, kind: i32, method: i32, value: f32, interval: i32) {
        // Effects read per skill or hit. The three multipliers mean the same under any method.
        let skill_effect = match Effect::from_id(kind) {
            Some(
                Effect::DamageTaken
                | Effect::HealReceived
                | Effect::DamageDealtMultiplier
                | Effect::RecoveryBlock,
            ) => true,
            Some(Effect::CritChance) => matches!(method, 2 | 3),
            Some(Effect::SkillMpCost) => true,
            Some(Effect::ReactionTaken) => method == 3,
            Some(Effect::HpOnHit) => matches!(method, 2 | 3),
            Some(Effect::SkillStaminaCost) => method == 2,
            Some(Effect::StrikeFromBehind) => (0..=2).contains(&method),
            Some(Effect::Undivided) => true,
            _ => false,
        };
        if skill_effect && let Ok(method) = u8::try_from(method) {
            let id = self.id.unsigned_abs();
            let by_count = (kind == Effect::Undivided.id())
                .then(|| tera_assets::abnormality_effect_rule(id, kind, f64::from(value)))
                .flatten();
            self.skill_effects.push(crate::SkillEffect {
                kind: kind as u16,
                method,
                value,
                target: match (Effect::from_id(kind), method) {
                    (Some(Effect::StrikeFromBehind), 1) => Some(crate::PassiveTarget::Monster),
                    (Some(Effect::StrikeFromBehind), 2) => Some(crate::PassiveTarget::Player),
                    _ => tera_assets::abnormality_target(id).and_then(crate::PassiveTarget::parse),
                },
                range: by_count
                    .map(|rule| rule.limits.map(|limit| limit as f32))
                    .or_else(|| tera_assets::abnormality_range(id, kind)),
                step: by_count.map_or(0.0, |rule| rule.variation as f32),
            });
            return;
        }
        // One effect for all three resistances.
        if kind == Effect::DebuffResist.id() {
            for each in [
                Effect::WeakeningResist,
                Effect::PeriodicResist,
                Effect::StunResist,
            ] {
                self.accumulate(each.id(), method, value, interval);
            }
            return;
        }
        // Creature stats (max HP and MP, power, endurance, critical factor and resist, impact,
        // balance, resistances, attack speed with 45 sharing 24's stat) run through the runtime
        // stat engine.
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
                    | Effect::WeakeningResist
                    | Effect::PeriodicResist
                    | Effect::StunResist
                    | Effect::CritPower
                    | Effect::MonsterCritPower
                    | Effect::Threat
                    | Effect::AttackSpeed
                    | Effect::AttackSpeedCut
                    | Effect::SkillMoveRate
                    | Effect::FlightSpeed
                    | Effect::MoveSpeed
                    | Effect::CombatMoveSpeed
                    | Effect::MoveSpeedPercent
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
                stat_link: tera_assets::abnormality_stat_link(self.id.unsigned_abs(), kind)
                    .map(|(source_type, ratio)| crate::StatLink { source_type, ratio }),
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
            // Flat absorb pools (`method` 0, 2 or 9).
            Some(Effect::Shield) if value > 0.0 && matches!(method, 0 | 2 | 9) => {
                self.shield = self.shield.saturating_add(value.round() as i64);
            }
            // GF does not ship what it costs; one without a known cost does nothing.
            Some(Effect::ManaBarrier) if value > 0.0 => {
                self.barrier =
                    variation(self.id, kind, f64::from(value)).map(|mp_rate| crate::Barrier {
                        pool: value.round() as i64,
                        mp_rate,
                    });
            }
            Some(
                kind @ (Effect::PeriodicHpChange
                | Effect::PeriodicMpChange
                | Effect::PeriodicStaminaChange),
            ) if value != 0.0 => {
                // `method="3"` is a fraction of the maximum, others a flat amount.
                // `tickInterval` is in seconds; zero ticks every second like one.
                self.ticks.push(AbnormalityTick {
                    resource: match kind {
                        Effect::PeriodicHpChange => TickResource::Hp,
                        Effect::PeriodicMpChange => TickResource::Mp,
                        _ => TickResource::Stamina,
                    },
                    interval_ms: interval.clamp(1, 3_600).unsigned_abs() * 1000,
                    value,
                    percent: method == 3,
                    limits: tera_assets::abnormality_effect_rule(
                        self.id as u32,
                        kind.id(),
                        f64::from(value),
                    )
                    .map(|rule| rule.limits),
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linked_debuffs_take_their_strength_from_the_curated_table() {
        let effects = |id, kind| {
            let mut abnormality = Abnormality {
                id,
                ..Default::default()
            };
            abnormality.accumulate(kind, 2, 0.0, 0);
            abnormality.stat_effects
        };
        let link = |source_type, ratio| Some(crate::StatLink { source_type, ratio });
        for (id, kind, expected) in [
            (200_302, 1003, link(1003, -0.2)),
            (200_302, 1004, link(1003, -0.2)),
            (203, 1003, link(1004, -0.2)),
            (200_930, 1003, link(1003, 0.15)),
            (200_930, 1004, None),
            (10_153_142, 1003, link(1001, -0.1)),
            (302_100, 1009, link(1001, 0.05)),
        ] {
            assert_eq!(effects(id, kind)[0].stat_link, expected, "{id} {kind}");
        }
    }
}
