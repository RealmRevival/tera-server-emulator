// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::Path,
};

use serde::Serialize;

use crate::{
    AbilityTransfer, CardSystem, CareSlot, CompanionAbility, CompanionFood, CompanionTemplate,
    Companions, Decomposition, Document, Element, EpSystem, FixedOutput, PolishingEffect,
    PolishingScroll, QuestNpc, SkillPolishing, cache::QuestItemAmount, export::write_json,
};

use super::{Attributes, class_index, fields, first_child, gear::GearTables, rows, sheets};

pub(crate) fn write(
    doc: &Document,
    directory: &Path,
    counts: &mut BTreeMap<&'static str, usize>,
) -> io::Result<()> {
    let crest_costs = crest_costs(doc)?;
    let gear = GearTables::read(doc)?;
    let polishing = skill_polishing(doc)?;
    let ep = super::ep::ep_system(doc)?;
    let cards = super::cards::card_system(doc)?;
    let (crests, passivities) = crests_and_passivities(doc, &gear, &polishing, &ep, &cards)?;
    write_json(&directory.join("cards.json"), &cards)?;
    counts.insert("cards", cards.cards.len());
    write_json(&directory.join("ep.json"), &ep)?;
    counts.insert("ep", ep.perks.len());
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
    write_table(directory, counts, "enchant_profiles", &gear.profiles)?;
    write_table(directory, counts, "passivity_pools", &gear.pools)?;
    write_table(directory, counts, "equipment_sets", &gear.sets)?;
    write_table(
        directory,
        counts,
        "inventory_expansion",
        &inventory_expansion(doc)?,
    )?;
    write_table(directory, counts, "decompositions", &decompositions(doc)?)?;
    let companions = companions(doc)?;
    write_json(&directory.join("companions.json"), &companions)?;
    counts.insert("companions", companions.templates.len());
    let changes = super::option_changes::option_changes(doc)?;
    write_json(&directory.join("option_changes.json"), &changes)?;
    counts.insert(
        "option_changes",
        changes.materials.len() + changes.tokens.len(),
    );
    write_table(directory, counts, "boxes", &super::boxes::boxes(doc)?)?;
    let conversions = super::conversions::conversions(doc)?;
    write_table(directory, counts, "conversions", &conversions)?;
    let cubes = super::cubes::cubes(doc)?;
    write_json(&directory.join("cubes.json"), &cubes)?;
    counts.insert("cubes", cubes.cubes.len());
    let coins = super::adventure_coins::adventure_coins(doc)?;
    write_json(&directory.join("adventure_coins.json"), &coins)?;
    counts.insert("adventure_coins", coins.levels.len());
    let interactions = super::npc_flights::npc_interactions(doc)?;
    write_table(directory, counts, "npc_interactions", &interactions)?;
    let flights = super::npc_flights::npc_flights(doc)?;
    write_table(directory, counts, "npc_flights", &flights)?;
    let reputations = super::reputations::reputations(doc)?;
    write_table(directory, counts, "reputations", &reputations)?;
    let vanguard = super::vanguard::vanguard(doc)?;
    write_json(&directory.join("vanguard.json"), &vanguard)?;
    counts.insert("vanguard", vanguard.requests.len());
    write_table(directory, counts, "guild_rules", &guild_rules(doc)?)?;
    write_table(directory, counts, "guild_perks", &guild_perks(doc)?)?;
    write_table(directory, counts, "skill_polishing", &polishing)?;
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
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    by_item: bool,
    #[serde(skip_serializing_if = "is_zero_i32")]
    grade: i32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    parent_id: i32,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Passivity {
    id: i32,
    r#type: i32,
    method: i32,
    value: f64,
    /// Of several passivities of one kind above 0 only the first works. Those of a vehicle
    /// (`vehicleLevel`) are exempt, so theirs is 0.
    #[serde(skip_serializing_if = "is_zero_i32")]
    kind: i32,
    condition: i32,
    #[serde(skip_serializing_if = "crate::combat::is_zero_f64")]
    condition_value: f64,
    /// `mobSize`: the creatures the passivity is limited to, when not `all`.
    #[serde(skip_serializing_if = "Option::is_none")]
    mob_size: Option<crate::PassiveTarget>,
    /// `targetSpeciesId`: works against this kind of creature alone.
    #[serde(skip_serializing_if = "is_zero_i32")]
    species: i32,
    /// `needHaveAbnormalId`: works only while its owner carries this abnormality.
    #[serde(skip_serializing_if = "Option::is_none")]
    needed_abnormality: Option<u32>,
    /// `abnormalityKind` and `abnormalityCategory`: the abnormalities the passivity changes.
    #[serde(skip_serializing_if = "is_zero_i32")]
    abnormality_kind: i32,
    #[serde(skip_serializing_if = "is_zero_i32")]
    abnormality_category: i32,
    /// `tickInterval`: seconds between two gains of a periodic passivity.
    #[serde(skip_serializing_if = "is_zero_i32")]
    tick_interval: i32,
    /// `balancedByTargetCount`: the struck targets share the gain.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    balanced: bool,
    /// `judgmentOnce`: works once per struck target and skill use.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    once: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    skill_category: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    also_category: Option<i32>,
    #[serde(skip_serializing_if = "is_one_f32")]
    prob: f32,
    /// `passiveTransSkillIdsFrom`: skills the client replaces with `replacement_skill`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    replaced_skills: Vec<u32>,
    /// `passiveTransSkillIdTo`.
    #[serde(skip_serializing_if = "Option::is_none")]
    replacement_skill: Option<u32>,
    /// `passivityChangeTime`: seconds until it ends on an item.
    #[serde(skip_serializing_if = "is_zero_i32")]
    lasts_s: i32,
    /// `banSkillCategory`: skills of this category cannot be used.
    #[serde(skip_serializing_if = "Option::is_none")]
    banned_category: Option<i32>,
}

fn is_zero_i32(value: &i32) -> bool {
    *value == 0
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

fn crests_and_passivities(
    doc: &Document,
    gear: &GearTables,
    polishing: &[SkillPolishing],
    ep: &EpSystem,
    cards: &CardSystem,
) -> io::Result<(Vec<Crest>, Vec<Passivity>)> {
    let mut crests = BTreeMap::new();
    let mut referenced: HashSet<_> = super::skills(doc)?
        .into_values()
        .flatten()
        .filter(|grant| !grant.is_active)
        .filter_map(|grant| i32::try_from(grant.skill_id).ok())
        .chain(gear.passivities())
        .chain(
            polishing
                .iter()
                .flat_map(|polishing| &polishing.effects)
                .flat_map(|effect| effect.passivities.iter().copied()),
        )
        .chain(
            ep.perks
                .iter()
                .flat_map(|perk| &perk.levels)
                .flat_map(|level| level.effects.iter().map(|effect| effect.passivity)),
        )
        .chain(
            cards
                .cards
                .iter()
                .flat_map(|card| card.passivities.iter().copied()),
        )
        .chain(cards.sets.iter().flat_map(|set| {
            let bonuses = set.bonuses.iter().map(|bonus| bonus.1);
            set.passivities.iter().copied().chain(bonuses)
        }))
        .chain(tera_assets::etching_effects())
        .chain(
            guild_perks(doc)?
                .iter()
                .filter(|perk| !perk.active)
                .map(|perk| perk.id),
        )
        .collect();
    // The lowest level at which an item teaches a glyph.
    let mut taught: HashMap<i32, i32> = HashMap::new();
    rows(doc, "ItemData", |row| {
        if row.text("combatItemType") == "CREST" {
            let level = row.integer("requiredLevel", 1).max(1);
            let least = taught.entry(row.integer("linkCrestId", 0)).or_insert(level);
            *least = level.min(*least);
        }
    })?;
    rows(doc, "CrestData", |row| {
        let id = row.integer("id", 0);
        if id > 0
            && let Some(character_class) = class_index(row.text("class").trim())
        {
            let passivity_id = row.integer("passivityLink", 0);
            // The class learns it by itself at this level.
            let learned = row.integer("level", 0);
            crests.insert(
                id,
                Crest {
                    id,
                    character_class,
                    required_level: if learned > 0 {
                        learned
                    } else {
                        taught.get(&id).copied().unwrap_or(1)
                    },
                    cost_points: row.integer("takePoint", 3).max(1),
                    passivity_id,
                    by_item: learned <= 0,
                    grade: row.integer("grade", 0),
                    parent_id: row.integer("parentId", 0),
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
    rows(doc, "CustomizingItems", |row| {
        referenced.extend(super::item_data::passivity_list(&row, "passivityLink"));
    })?;
    let mut passivities = BTreeMap::new();
    rows(doc, "Passivity", |row| {
        let id = row.integer("id", 0);
        let value = row.precise("value");
        let mut categories = numbers::<i32>(&row, "conditionCategory");
        categories.retain(|&category| category > 0);
        if value.is_finite() && referenced.contains(&id) {
            passivities.insert(
                id,
                Passivity {
                    id,
                    value,
                    r#type: row.integer("type", 0),
                    method: row.integer("method", 0),
                    kind: if row.integer("vehicleLevel", -1) == -1 {
                        row.integer("kind", 0)
                    } else {
                        0
                    },
                    condition: row.integer("condition", 0),
                    condition_value: row.precise("conditionValue"),
                    mob_size: crate::PassiveTarget::parse(row.text("mobSize")),
                    species: row.integer("targetSpeciesId", 0),
                    needed_abnormality: u32::try_from(row.integer("needHaveAbnormalId", 0))
                        .ok()
                        .filter(|&id| id > 0),
                    abnormality_kind: row.integer("abnormalityKind", 0),
                    abnormality_category: row.integer("abnormalityCategory", 0),
                    tick_interval: row.integer("tickInterval", 0),
                    balanced: row.authored_flag("balancedByTargetCount"),
                    once: row.authored_flag("judgmentOnce"),
                    skill_category: categories.first().copied(),
                    also_category: categories.get(1).copied(),
                    prob: Some(row.float_or_text("prob"))
                        .filter(|p| p.is_finite() && *p > 0.0)
                        .unwrap_or(1.0),
                    replaced_skills: numbers(&row, "passiveTransSkillIdsFrom"),
                    replacement_skill: Some(row.number("passiveTransSkillIdTo"))
                        .filter(|&id| id > 0),
                    lasts_s: row.integer("passivityChangeTime", 0),
                    banned_category: Some(row.integer("banSkillCategory", 0)).filter(|&id| id > 0),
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
    grade: i32,
    most_proficiency: i32,
    proficiency_gain: i32,
    production_points: i32,
    design_item_id: u32,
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
                    grade: attrs.integer("needGrade", 0),
                    most_proficiency: attrs.integer("maxSkillProf", 0),
                    proficiency_gain: attrs.integer("addOnSuccessProf", 0),
                    production_points: attrs.integer("subFatiguePoint", 0),
                    design_item_id: attrs.integer("recipeItemId", 0).max(0) as u32,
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

/// What dismantling an item gives (`DecompositionData`): the fixed outputs per enchant. The
/// client data names the random outputs without their chances and amounts.
fn decompositions(doc: &Document) -> io::Result<Vec<Decomposition>> {
    let mut found = Vec::new();
    for sheet in sheets(doc, "DecompositionData")? {
        for row in doc.children(sheet)? {
            let id = fields(doc, Some(row))?.number("id");
            if id == 0 {
                continue;
            }
            let mut fixed = Vec::new();
            for group in doc.children(row)? {
                if doc.name(group)? != "FixedOutput" {
                    continue;
                }
                // A group without an enchant is for items at +0.
                let enchant = fields(doc, Some(group))?.number("enchantStep");
                for output in doc.children(group)? {
                    let attrs = fields(doc, Some(output))?;
                    let (item_id, amount) = (attrs.number("templateId"), attrs.number("amount"));
                    if item_id > 0 && amount > 0 {
                        fixed.push(FixedOutput {
                            enchant,
                            item_id,
                            amount,
                        });
                    }
                }
            }
            found.push(Decomposition { id, fixed });
        }
    }
    Ok(found)
}

fn companions(doc: &Document) -> io::Result<Companions> {
    let mut templates = BTreeMap::new();
    rows(doc, "ServantData", |row| {
        let id = row.integer("id", 0);
        let template_id = row.number("npcTemplateId");
        if id > 0
            && template_id > 0
            && let Ok(hunting_zone_id) = u16::try_from(row.integer("huntingZoneId", 0))
        {
            let template = CompanionTemplate {
                id,
                partner: row.text("type").eq_ignore_ascii_case("Partner"),
                npc: QuestNpc {
                    hunting_zone_id,
                    template_id,
                },
                max_energy: row.integer("maxEnergy", 0).max(0),
                max_level: row.integer("maxLevel", 1).max(1),
                grade: row.integer("rareGrade", 0),
                styles: super::option_changes::item_ids(&row, "wearableStyleId")
                    .into_iter()
                    .filter_map(|style| style.try_into().ok())
                    .collect(),
                name: row.text("defaultName").to_owned(),
            };
            templates.insert(id, template);
        }
    })?;
    let mut storage = 0;
    let (mut foods, mut levels) = (Vec::new(), BTreeMap::new());
    for sheet in sheets(doc, "ServantConfig")? {
        let size = fields(doc, first_child(doc, Some(sheet), "Storage")?)?;
        storage = storage.max(size.number("initSize"));
        for (config, list, partner) in [
            ("PetConfig", "FeedItemList", false),
            ("PartnerConfig", "PresentItemList", true),
        ] {
            for row in entries(doc, sheet, [config, list])? {
                foods.push(CompanionFood {
                    item: row.number("templateId"),
                    energy: row.integer("recoveryPoint", 0),
                    partner,
                });
            }
        }
        for row in entries(doc, sheet, ["PetConfig", "PetLevel"])? {
            if row.integer("level", 0) > 0 {
                levels.insert(row.integer("level", 0), row.integer("needExp", 0));
            }
        }
    }
    foods.retain(|food| food.item > 0 && food.energy > 0);
    let mut abilities = BTreeMap::new();
    for sheet in sheets(doc, "ServantSkill")? {
        let categories = entries(doc, sheet, ["AbilityInfo", "AbilityCategory"])?;
        for row in entries(doc, sheet, ["AbilityInfo", "AbilityData"])? {
            let category_id = row.integer("categoryId", 0);
            let mut all = categories.iter();
            let category = all.find(|entry| entry.integer("id", 0) == category_id);
            let work = row.integer("type", 0);
            // The values of other abilities mean something else.
            let drinks = matches!(work, 6 | 7);
            let ability = CompanionAbility {
                potions: if drinks {
                    super::option_changes::item_ids(&row, "value1")
                } else {
                    Vec::new()
                },
                below: if drinks { row.precise("value2") } else { 0.0 },
                id: row.integer("id", 0),
                work,
                switch: category.is_some_and(|entry| entry.text("type") == "switch"),
                kind: category.map_or(0, |entry| entry.integer("kind", 0)),
                category: category_id,
                deletable: row.flag("deletable"),
                transfer: row.flag("transferable").then(|| AbilityTransfer {
                    ability: row.integer("transferId", 0),
                    price: i64::from(row.number("transferPrice")),
                }),
            };
            abilities.insert(ability.id, ability);
        }
    }
    let (mut auto_meals, mut auto_potions) = (Vec::new(), Vec::new());
    for sheet in sheets(doc, "ServantConfig")? {
        auto_meals.extend(care_slots(doc, sheet, "AutoFeedPresentAbility")?);
        auto_potions.extend(care_slots(doc, sheet, "AutoPotionAbility")?);
    }
    // The client's list names a scroll as well, which nobody eats.
    for (slot, partner) in auto_meals.iter_mut().zip([false, true]) {
        let known = |item: &u32| {
            let mut foods = foods.iter();
            foods.any(|food| food.item == *item && food.partner == partner)
        };
        slot.items.retain(known);
    }
    Ok(Companions {
        growth: super::companion_growth::growth(doc)?,
        adventures: super::companion_growth::adventures(doc)?,
        auto_meals,
        auto_potions,
        storage,
        templates: templates.into_values().collect(),
        abilities: abilities.into_values().collect(),
        foods,
        levels: levels.into_values().collect(),
    })
}

/// The places of a window for what companions use by themselves, in order.
fn care_slots(doc: &Document, sheet: Element<'_>, window: &str) -> io::Result<Vec<CareSlot>> {
    let Some(window) = first_child(doc, Some(sheet), window)? else {
        return Ok(Vec::new());
    };
    let mut slots = Vec::new();
    for slot in doc.children(window)? {
        let row = fields(doc, Some(slot))?;
        let percent = |name| (row.precise(name) * 100.0).round() as i32;
        let slot = CareSlot {
            items: super::option_changes::item_ids(&row, "templateId"),
            least: percent("min"),
            most: percent("max"),
        };
        slots.push((row.integer("index", 0), slot));
    }
    slots.sort_by_key(|&(index, _)| index);
    Ok(slots.into_iter().map(|(_, slot)| slot).collect())
}

/// The entries of the list at `path` in `sheet`.
fn entries(doc: &Document, sheet: Element<'_>, path: [&str; 2]) -> io::Result<Vec<Attributes>> {
    let mut list = Some(sheet);
    for name in path {
        list = first_child(doc, list, name)?;
    }
    let Some(list) = list else {
        return Ok(Vec::new());
    };
    let children = doc.children(list)?;
    children.map(|entry| fields(doc, Some(entry))).collect()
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

/// The skills a guild learns, by ID (`SkillGetConList`).
fn guild_perks(doc: &Document) -> io::Result<Vec<crate::GuildPerk>> {
    let mut perks = BTreeMap::new();
    rows(doc, "SkillGetConList", |row| {
        if row.text("learnType").trim() == "guild" {
            let id = row.integer("skillId", 0);
            let perk = crate::GuildPerk {
                id,
                active: row.flag("isActive"),
                level: row.integer("guildLevel", 1),
                points: i64::from(row.integer("guildPoint", 0).max(0)),
                previous: Some(row.integer("prevSkillId", 0)).filter(|&id| id > 0),
            };
            perks.insert(id, perk);
        }
    })?;
    Ok(perks.into_values().collect())
}

/// The numbers of an attribute authored as one number or a list with commas.
fn numbers<T: std::str::FromStr>(row: &super::Attributes, name: &str) -> Vec<T> {
    match row.integer(name, 0) {
        0 => row
            .text(name)
            .split(',')
            .filter_map(|part| part.trim().parse().ok())
            .collect(),
        number => number.to_string().parse().into_iter().collect(),
    }
}

/// Levels and options of `SkillPolishingEffectList`, by ID.
fn polishing_effects(doc: &Document) -> io::Result<HashMap<i32, PolishingEffect>> {
    let mut effects = HashMap::new();
    for sheet in sheets(doc, "SkillPolishingEffectList")? {
        for entry in doc.children(sheet)? {
            let attrs = fields(doc, Some(entry))?;
            let mut effect = PolishingEffect {
                id: attrs.integer("id", 0),
                level: attrs.integer("level", 0),
                ..Default::default()
            };
            for child in doc.children(entry)? {
                match doc.name(child)?.as_str() {
                    "Cost" => {
                        let attrs = fields(doc, Some(child))?;
                        effect.money = i64::from(attrs.integer("money", 0).max(0));
                        effect.points = attrs.integer("sp", 0).max(0);
                    }
                    "RequiredItemList" => {
                        for item in doc.children(child)? {
                            let attrs = fields(doc, Some(item))?;
                            let (id, amount) = (attrs.number("itemId"), attrs.integer("amount", 0));
                            if id > 0 && amount > 0 {
                                effect.items.push(QuestItemAmount {
                                    item_id: id,
                                    amount,
                                });
                            }
                        }
                    }
                    "PassiveList" => {
                        for passive in doc.children(child)? {
                            let id = fields(doc, Some(passive))?.integer("id", 0);
                            if id > 0 {
                                effect.passivities.push(id);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if effect.id > 0 {
                effects.insert(effect.id, effect);
            }
        }
    }
    Ok(effects)
}

fn skill_polishing(doc: &Document) -> io::Result<Vec<SkillPolishing>> {
    let effects = polishing_effects(doc)?;
    let mut scrolls = HashMap::<i32, Vec<PolishingScroll>>::new();
    for sheet in sheets(doc, "SkillPolishingEnchantScroll")? {
        for entry in doc.children(sheet)? {
            let attrs = fields(doc, Some(entry))?;
            let scroll = PolishingScroll {
                item_id: attrs.number("itemTemplateid"),
                needs_materials: attrs.flag("needScroll"),
            };
            for target in doc.children(entry)? {
                let id = fields(doc, Some(target))?.integer("id", 0);
                // The client names some polishings twice.
                let known = scrolls.entry(id).or_default();
                if !known.contains(&scroll) {
                    known.push(scroll);
                }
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
            let mut own = Vec::new();
            for effect in doc.children(entry)? {
                if doc.name(effect)? == "SkillPolishingEffect" {
                    let id = fields(doc, Some(effect))?.integer("dataId", 0);
                    own.extend(effects.get(&id).cloned());
                }
            }
            polishing.insert(
                id,
                SkillPolishing {
                    id,
                    character_class,
                    required_level: attrs.integer("requiredLevel", 0),
                    skill_category: attrs.integer("skillCategoryId", 0),
                    option: attrs.text("type") == "option",
                    abnormality_kinds: numbers(&attrs, "checkAbnormalityKind"),
                    effects: own,
                    scrolls: scrolls.remove(&id).unwrap_or_default(),
                },
            );
        }
    }
    Ok(polishing.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StringTable;

    #[test]
    fn dismantling_rows_keep_fixed_outputs_by_enchant() {
        let words = |rows: &[&[u32]]| -> Vec<u8> {
            rows.concat()
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect()
        };
        // Name, attributes from, attribute count, children from, child count.
        let element = |name: u32, attrs: u32, count: u32, children: u32, size: u32| {
            [name, count | size << 16, attrs << 16, 0, children << 16, 0]
        };
        let mut bytes = words(&[
            &element(0, 0, 0, 1, 1),
            &element(1, 0, 0, 2, 2),
            // Row 52: a group without an enchant. Row 53: +2 and a random group.
            &element(2, 0, 1, 4, 1),
            &element(2, 1, 1, 5, 2),
            &element(3, 0, 0, 7, 1),
            &element(3, 2, 1, 8, 1),
            &element(4, 0, 0, 9, 1),
            &element(5, 3, 2, 0, 0),
            &element(5, 5, 2, 0, 0),
            &element(5, 7, 1, 0, 0),
        ]);
        let attributes = bytes.len();
        bytes.extend(words(&[
            &[6 | 1 << 16, 52, 0],
            &[6 | 1 << 16, 53, 0],
            &[7 | 1 << 16, 2, 0],
            &[8 | 1 << 16, 98522, 0],
            &[9 | 1 << 16, 5, 0],
            &[8 | 1 << 16, 98675, 0],
            &[9 | 1 << 16, 7, 0],
            &[8 | 1 << 16, 98679, 0],
        ]));
        let names = bytes.len();
        let mut addresses = Vec::new();
        for name in [
            "DecompositionData",
            "Decomposition",
            "FixedOutput",
            "RandomOutput",
            "Output",
            "id",
            "enchantStep",
            "templateId",
            "amount",
        ] {
            let offset = ((bytes.len() - names) / 2) as u16;
            addresses.extend([0, 0]);
            addresses.extend(offset.to_le_bytes());
            bytes.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        }
        let table = bytes.len();
        bytes.extend(addresses);
        let end = bytes.len();
        let doc = Document {
            bytes,
            version: 1,
            elements: std::iter::once(0..attributes).collect(),
            attributes: std::iter::once(attributes..names).collect(),
            names: StringTable {
                segments: std::iter::once(names..table).collect(),
                addresses: table..end,
            },
            strings: StringTable {
                segments: Default::default(),
                addresses: 0..0,
            },
        };
        let rows: Vec<_> = decompositions(&doc)
            .unwrap()
            .into_iter()
            .map(|row| {
                let fixed = row.fixed.iter();
                let fixed: Vec<_> = fixed
                    .map(|output| (output.enchant, output.item_id, output.amount))
                    .collect();
                (row.id, fixed)
            })
            .collect();
        assert_eq!(rows, [(52, vec![(0, 98522, 5)]), (53, vec![(2, 98675, 7)])]);
    }
}
