// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::Path,
};

use serde::Serialize;

use crate::{Document, cache::QuestItemAmount, export::write_json};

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
    write_table(directory, counts, "guild_rules", &guild_rules(doc)?)?;
    write_table(directory, counts, "skill_polishing", &skill_polishing(doc)?)?;
    write_table(
        directory,
        counts,
        "abnormalities",
        &super::abnormalities::abnormalities(doc)?,
    )?;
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
    #[serde(skip_serializing_if = "is_one_f32")]
    prob: f32,
}

fn is_one_f32(value: &f32) -> bool {
    (*value - 1.0).abs() < 1e-6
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
                    prob: Some(row.float_or_text("prob"))
                        .filter(|p| p.is_finite() && *p > 0.0)
                        .unwrap_or(1.0),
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

/// One price of `InventoryExpansionCost`: `Container` 0 is the bag, 1 an extra pocket;
/// `Tickets` tells ticket amounts from money.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ExpansionPrice {
    id: i32,
    container: i32,
    tickets: bool,
    cost: i64,
}

fn inventory_expansion(doc: &Document) -> io::Result<Vec<ExpansionPrice>> {
    let mut prices = Vec::new();
    for sheet in sheets(doc, "InventoryExpansionCost")? {
        for list in doc.children(sheet)? {
            let container = match fields(doc, Some(list))?.text("expansionItemType") {
                "INC_INVEN_SLOT" => 0,
                "INC_POCKET_SLOT" => 1,
                _ => continue,
            };
            for child in doc.children(list)? {
                let tickets = match doc.name(child)?.as_str() {
                    "GoldCostList" => false,
                    "TicketCostList" => true,
                    _ => continue,
                };
                for row in doc.children(child)? {
                    let attrs = fields(doc, Some(row))?;
                    // Money is authored as text, tickets as a number.
                    let cost = match attrs.integer("cost", 0) {
                        0 => attrs.text("cost").trim().parse().unwrap_or(0),
                        cost => i64::from(cost),
                    };
                    if cost > 0 {
                        prices.push(ExpansionPrice {
                            id: prices.len() as i32 + 1,
                            container,
                            tickets,
                            cost,
                        });
                    }
                }
            }
        }
    }
    Ok(prices)
}

/// One number of `GuildConfig`. `Rule` is the level or money a founder needs, the experience
/// that reaches guild level `Step`, or the accounts that make a guild of size `Step`.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct GuildRule {
    id: i32,
    rule: &'static str,
    step: i32,
    value: i64,
}

fn guild_rules(doc: &Document) -> io::Result<Vec<GuildRule>> {
    let mut rules = Vec::new();
    let mut add = |rule, step, value| {
        rules.push(GuildRule {
            id: rules.len() as i32 + 1,
            rule,
            step,
            value,
        });
    };
    // Money is authored as text, everything else as a number.
    let number = |attrs: &super::Attributes, name: &str| match attrs.integer(name, 0) {
        0 => attrs.text(name).trim().parse().unwrap_or(0),
        value => i64::from(value),
    };
    for sheet in sheets(doc, "GuildConfig")? {
        for list in doc.children(sheet)? {
            let (rule, step, value) = match doc.name(list)?.as_str() {
                "CreateGuild" => {
                    let attrs = fields(doc, Some(list))?;
                    add("FounderLevel", 0, number(&attrs, "requiredCharLevel"));
                    add("FounderMoney", 0, number(&attrs, "requiredMoney"));
                    continue;
                }
                "GuildLevelTable" => ("LevelExp", "level", "guildExpNeeded"),
                "GuildSizeTable" => ("SizeAccounts", "rank", "accountNumOver"),
                _ => continue,
            };
            for row in doc.children(list)? {
                let attrs = fields(doc, Some(row))?;
                add(rule, attrs.integer(step, 0), number(&attrs, value));
            }
        }
    }
    Ok(rules)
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
