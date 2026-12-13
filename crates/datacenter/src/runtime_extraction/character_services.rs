// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::Path,
};

use serde::Serialize;

use crate::{
    Document,
    cache::{AbnormalityTick, AbnormalityTooltipValue, QuestItemAmount, TickResource},
    export::write_json,
};

use super::{class_index, fields, first_child, rows, sheets};

pub(crate) fn write(
    doc: &Document,
    directory: &Path,
    counts: &mut BTreeMap<&'static str, usize>,
) -> io::Result<()> {
    let crest_costs = crest_costs(doc)?;
    let (crests, passivities) = crests_and_passivities(doc)?;
    write_json(&directory.join("crest_max_points.json"), &crest_costs)?;
    counts.insert("crest_max_points", crest_costs.len());
    write_table(directory, counts, "crests", &crests)?;
    write_table(directory, counts, "passivities", &passivities)?;
    write_table(
        directory,
        counts,
        "crafting_recipes",
        &crafting_recipes(doc)?,
    )?;
    write_table(
        directory,
        counts,
        "enchant_profiles",
        &enchant_profiles(doc)?,
    )?;
    write_table(
        directory,
        counts,
        "inventory_expansion",
        &inventory_expansion(doc)?,
    )?;
    write_table(directory, counts, "skill_polishing", &skill_polishing(doc)?)?;
    write_table(directory, counts, "abnormalities", &abnormalities(doc)?)?;
    Ok(())
}

fn write_table(
    directory: &Path,
    counts: &mut BTreeMap<&'static str, usize>,
    name: &'static str,
    rows: &[impl Serialize],
) -> io::Result<()> {
    write_json(&directory.join(format!("{name}.json")), &rows)?;
    counts.insert(name, rows.len());
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Crest {
    id: i32,
    character_class: i32,
    required_level: i32,
    cost_points: i32,
    passivity_id: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Passivity {
    id: i32,
    r#type: i32,
    method: i32,
    value: f32,
    condition: i32,
    #[serde(skip_serializing_if = "crate::combat::is_zero_f32")]
    condition_value: f32,
    /// `mobSize`: the target size the passivity is limited to, when not `all`.
    #[serde(skip_serializing_if = "Option::is_none")]
    mob_size: Option<crate::NpcSize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    skill_category: Option<i32>,
}

fn crest_costs(doc: &Document) -> io::Result<BTreeMap<i32, i32>> {
    let mut costs = BTreeMap::new();
    rows(doc, "CrestCostData", |row| {
        let level = row.integer("level", 0);
        let max = row.integer("maxLimitPoint", 0);
        if level > 0 && max > 0 {
            costs.insert(level, max);
        }
    })?;
    Ok(costs)
}

fn crests_and_passivities(doc: &Document) -> io::Result<(Vec<Crest>, Vec<Passivity>)> {
    let mut crests = BTreeMap::new();
    let mut referenced: HashSet<_> = super::skills(doc)?
        .into_values()
        .flatten()
        .filter(|grant| !grant.is_active)
        .filter_map(|grant| i32::try_from(grant.skill_id).ok())
        .collect();
    rows(doc, "CrestData", |row| {
        let id = row.integer("id", 0);
        if id > 0
            && let Some(character_class) = class_index(row.text("class").trim())
        {
            let passivity_id = row.integer("passivityLink", 0);
            crests.insert(
                id,
                Crest {
                    id,
                    character_class,
                    required_level: row.integer("level", 20).max(1),
                    cost_points: row.integer("takePoint", 3).max(1),
                    passivity_id,
                },
            );
            if passivity_id > 0 {
                referenced.insert(passivity_id);
            }
        }
    })?;
    rows(doc, "ItemData", |row| {
        referenced.extend(super::item_data::item_passivities(&row));
    })?;
    let mut passivities = BTreeMap::new();
    rows(doc, "Passivity", |row| {
        let id = row.integer("id", 0);
        let value = row.float_or_text("value");
        if value.is_finite() && referenced.contains(&id) {
            passivities.insert(
                id,
                Passivity {
                    id,
                    value,
                    r#type: row.integer("type", 0),
                    method: row.integer("method", 0),
                    condition: row.integer("condition", 0),
                    condition_value: Some(row.float_or_text("conditionValue"))
                        .filter(|value| value.is_finite())
                        .unwrap_or(0.0),
                    mob_size: match row.text("mobSize").trim() {
                        "" | "all" => None,
                        size => Some(crate::NpcSize::parse(size)),
                    },
                    skill_category: row
                        .text("conditionCategory")
                        .trim()
                        .parse::<i32>()
                        .ok()
                        .filter(|&id| id > 0),
                },
            );
        }
    })?;
    Ok((
        crests.into_values().collect(),
        passivities.into_values().collect(),
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Recipe {
    id: i32,
    category_id: i32,
    result_item_id: u32,
    result_count: i32,
    critical_item_id: u32,
    critical_count: i32,
    required_skill_id: i32,
    required_proficiency: i32,
    materials: Vec<QuestItemAmount>,
}

fn crafting_recipes(doc: &Document) -> io::Result<Vec<Recipe>> {
    let mut recipes = BTreeMap::new();
    for sheet_name in ["ItemProduceRecipe", "ItemExtractRecipe"] {
        for sheet in sheets(doc, sheet_name)? {
            for entry in doc.children(sheet)? {
                let attrs = fields(doc, Some(entry))?;
                let id = attrs.integer("id", 0);
                if id <= 0 {
                    continue;
                }
                let mut recipe = Recipe {
                    id,
                    category_id: attrs.integer("categoryId", 0),
                    result_item_id: 0,
                    result_count: 1,
                    critical_item_id: 0,
                    critical_count: 0,
                    required_skill_id: attrs.integer("needSkillId", 0),
                    required_proficiency: attrs.integer("needSkillProf", 0),
                    materials: Vec::new(),
                };
                for child in doc.children(entry)? {
                    match doc.name(child)?.as_str() {
                        "Result" => {
                            let attrs = fields(doc, Some(child))?;
                            recipe.result_item_id = attrs.integer("id", 0).max(0) as u32;
                            recipe.result_count = attrs.integer("count", 1).max(1);
                            recipe.critical_item_id =
                                attrs.integer("criticalItemId", 0).max(0) as u32;
                            recipe.critical_count = attrs.integer("criticalItemCount", 0).max(0);
                        }
                        "Materials" => {
                            for material in doc.children(child)? {
                                let attrs = fields(doc, Some(material))?;
                                let id = attrs.integer("id", 0);
                                if id > 0 {
                                    recipe.materials.push(QuestItemAmount {
                                        item_id: id as u32,
                                        amount: attrs.integer("count", 1).max(1),
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if recipe.result_item_id > 0 && !recipe.materials.is_empty() {
                    recipes.insert(id, recipe);
                }
            }
        }
    }
    Ok(recipes.into_values().collect())
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct EnchantProfile {
    id: i32,
    attack_rate: f32,
    defense_rate: f32,
    impact_rate: f32,
    balance_rate: f32,
}

fn enchant_profiles(doc: &Document) -> io::Result<Vec<EnchantProfile>> {
    let mut profiles = BTreeMap::new();
    for sheet in sheets(doc, "EquipmentEnchantData")? {
        for group in doc.children(sheet)? {
            for enchant in doc.children(group)? {
                let id = fields(doc, Some(enchant))?.integer("id", 0);
                if id <= 0 {
                    continue;
                }
                let mut profile = EnchantProfile {
                    id,
                    attack_rate: 1.03,
                    defense_rate: 1.03,
                    impact_rate: 1.03,
                    balance_rate: 1.03,
                };
                for stat in doc.children(enchant)? {
                    if doc.name(stat)? != "BasicStat" {
                        continue;
                    }
                    let attrs = fields(doc, Some(stat))?;
                    let rate = attrs.float("rate", 1.03);
                    if rate.is_finite() && rate > 0.0 {
                        match attrs.text("kind").to_ascii_lowercase().as_str() {
                            "attack" => profile.attack_rate = rate,
                            "defense" => profile.defense_rate = rate,
                            "impact" => profile.impact_rate = rate,
                            "balance" => profile.balance_rate = rate,
                            _ => {}
                        }
                    }
                }
                profiles.insert(id, profile);
            }
        }
    }
    Ok(profiles.into_values().collect())
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct InventoryTier {
    step: i32,
    gold_cost: i64,
}

fn inventory_expansion(doc: &Document) -> io::Result<Vec<InventoryTier>> {
    let mut tiers = Vec::new();
    for sheet in sheets(doc, "InventoryExpansionCost")? {
        for list in doc.children(sheet)? {
            if !fields(doc, Some(list))?
                .text("expansionItemType")
                .eq_ignore_ascii_case("INC_INVEN_SLOT")
            {
                continue;
            }
            let mut step = 0;
            for child in doc.children(list)? {
                if doc.name(child)? != "GoldCostList" {
                    continue;
                }
                for cost in doc.children(child)? {
                    let attrs = fields(doc, Some(cost))?;
                    let gold = attrs.integer("cost", 0);
                    let gold_cost = if gold > 0 {
                        i64::from(gold)
                    } else {
                        attrs.text("cost").trim().parse().unwrap_or(0)
                    };
                    if gold_cost > 0 {
                        step += 1;
                        tiers.push(InventoryTier { step, gold_cost });
                    }
                }
            }
        }
    }
    Ok(tiers)
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct SkillPolishing {
    id: i32,
    character_class: i32,
    required_level: i32,
    required_skill_id: i32,
    effect_data_id: i32,
    gold_cost: i64,
    sp_cost: i32,
}

fn skill_polishing(doc: &Document) -> io::Result<Vec<SkillPolishing>> {
    let mut costs = HashMap::new();
    for sheet in sheets(doc, "SkillPolishingEffectList")? {
        for entry in doc.children(sheet)? {
            let id = fields(doc, Some(entry))?.integer("id", 0);
            if id > 0
                && !costs.contains_key(&id)
                && let Some(cost) = first_child(doc, Some(entry), "Cost")?
            {
                let attrs = fields(doc, Some(cost))?;
                costs.insert(
                    id,
                    (
                        i64::from(attrs.integer("money", 0).max(0)),
                        attrs.integer("sp", 1).max(0),
                    ),
                );
            }
        }
    }
    let mut polishing = BTreeMap::new();
    for sheet in sheets(doc, "SkillPolishingList")? {
        for entry in doc.children(sheet)? {
            let attrs = fields(doc, Some(entry))?;
            let id = attrs.integer("id", 0);
            let Some(character_class) =
                class_index(attrs.text("usableClass").trim()).filter(|_| id > 0)
            else {
                continue;
            };
            let mut effect_data_id = 0;
            for effect in doc.children(entry)? {
                if doc.name(effect)? == "SkillPolishingEffect" {
                    effect_data_id = fields(doc, Some(effect))?.integer("dataId", 0);
                    if effect_data_id > 0 {
                        break;
                    }
                }
            }
            let (gold_cost, sp_cost) = costs.get(&effect_data_id).copied().unwrap_or_default();
            polishing.insert(
                id,
                SkillPolishing {
                    id,
                    character_class,
                    effect_data_id,
                    gold_cost,
                    sp_cost,
                    required_level: attrs.integer("requiredLevel", 66).max(1),
                    required_skill_id: attrs.integer("requiredSkillId", 0),
                },
            );
        }
    }
    Ok(polishing.into_values().collect())
}

#[derive(Default, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Abnormality {
    id: i32,
    duration_ms: i64,
    is_buff: bool,
    speed_bonus: i32,
    combat_speed_bonus: i32,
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

fn abnormalities(doc: &Document) -> io::Result<Vec<Abnormality>> {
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
                    if kind == 241 {
                        abnormality.marker = true;
                    }
                    if kind == 210 {
                        abnormality.blocks_skills = true;
                    }
                    if kind == 208
                        && matches!(attrs.integer("method", 0), 0 | 3)
                        && value.is_finite()
                        && value > 0.0
                    {
                        abnormality.cooldown_scale =
                            Some(abnormality.cooldown_scale.unwrap_or(1.0) * value);
                    }
                    if kind == 221
                        && let method @ 1..=3 = attrs.integer("method", 0)
                        && let Ok(value) = attrs.text("value").trim().parse::<f64>()
                        && value.is_finite()
                    {
                        abnormality.hp_on_end = Some(crate::HpChange {
                            method: method as u8,
                            value,
                        });
                    }
                    if matches!(kind, 223 | 264)
                        && attrs.integer("method", 0) == 0
                        && let Ok(target) = attrs.text("value").trim().parse::<u32>()
                        && target > 0
                        && target != id as u32
                    {
                        let list = if kind == 223 {
                            &mut abnormality.then_apply
                        } else {
                            &mut abnormality.ends_with
                        };
                        if !list.contains(&target) {
                            list.push(target);
                            chained.insert(target);
                        }
                    }
                    if value.is_finite() {
                        abnormality.accumulate(
                            kind,
                            attrs.integer("method", 0),
                            value,
                            attrs.integer("tickInterval", 0),
                        );
                        if kind == tera_assets::effects::AbnormalityEffectType::StackTrigger.id()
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
                || [
                    abnormality.speed_bonus,
                    abnormality.combat_speed_bonus,
                    abnormality.attack_speed_bonus,
                ]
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
                abnormality.speed_bonus = abnormality.speed_bonus.clamp(-150, 300);
                abnormality.combat_speed_bonus = abnormality.combat_speed_bonus.clamp(-150, 300);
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
    fn accumulate(&mut self, kind: i32, method: i32, value: f32, interval: i32) {
        // Creature stats (max HP and MP, power, endurance, critical factor and resist, impact,
        // balance, attack speed with 45 sharing 24's stat, damage taken and dealt) run through
        // the runtime stat engine.
        if matches!(kind, 1..=4 | 6..=9 | 24 | 28 | 45 | 104 | 162) && (1..=4).contains(&method) {
            self.stat_effects.push(crate::StatEffect {
                kind: kind as u16,
                method: method as u8,
                value,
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
        match tera_assets::effects::AbnormalityEffectType::from_id(kind) {
            Some(
                tera_assets::effects::AbnormalityEffectType::MoveSpeed
                | tera_assets::effects::AbnormalityEffectType::MoveSpeedPercent,
            ) => self.speed_bonus = self.speed_bonus.wrapping_add(bonus(150.0)),
            Some(tera_assets::effects::AbnormalityEffectType::CombatMoveSpeed) if method == 2 => {
                self.combat_speed_bonus = self.combat_speed_bonus.saturating_add(bonus(150.0));
            }
            Some(tera_assets::effects::AbnormalityEffectType::SkillAttackSpeed) if method == 3 => {
                self.attack_speed_bonus = self.attack_speed_bonus.saturating_add(bonus(100.0));
            }
            // Flat absorb pools (`method` 0 or 2); the historical sheets author no percentages.
            Some(tera_assets::effects::AbnormalityEffectType::Shield)
                if value > 0.0 && matches!(method, 0 | 2) =>
            {
                self.shield = self.shield.saturating_add(value.round() as i64);
            }
            Some(
                kind @ (tera_assets::effects::AbnormalityEffectType::PeriodicHpChange
                | tera_assets::effects::AbnormalityEffectType::PeriodicMpChange),
            ) if value != 0.0 && matches!(method, 2 | 3) => {
                // `method="3"` is a fraction of the maximum, `method="2"` a flat amount;
                // `tickInterval` is in seconds and zero applies once when the effect begins.
                self.ticks.push(AbnormalityTick {
                    resource: if kind
                        == tera_assets::effects::AbnormalityEffectType::PeriodicHpChange
                    {
                        TickResource::Hp
                    } else {
                        TickResource::Mp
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
