// SPDX-License-Identifier: AGPL-3.0-only
//! What companions grow by, and where partners go on adventures (`ServantConfig`,
//! `ServantAdventureField`, `ServantAdventureCompensation`).

use std::{collections::BTreeMap, io};

use super::{Attributes, Document, Element, fields, first_child, sheets};
use crate::{
    AdventureReward, AdventureRewards, AdventureRun, AdventureTicket, CompanionAdventures,
    CompanionArea, CompanionGrowth, Evolution,
};

/// The children of `parent` with this name.
fn named<'a>(
    doc: &'a Document,
    parent: Option<Element<'a>>,
    name: &str,
) -> io::Result<Vec<Element<'a>>> {
    let mut found = Vec::new();
    for child in parent
        .map(|parent| doc.children(parent))
        .transpose()?
        .into_iter()
        .flatten()
    {
        if doc.name(child)? == name {
            found.push(child);
        }
    }
    Ok(found)
}

fn at<'a>(
    doc: &'a Document,
    mut parent: Option<Element<'a>>,
    path: &[&str],
) -> io::Result<Option<Element<'a>>> {
    for name in path {
        parent = first_child(doc, parent, name)?;
    }
    Ok(parent)
}

fn money(row: &Attributes, name: &str) -> i64 {
    i64::from(row.number(name))
}

pub(super) fn growth(doc: &Document) -> io::Result<CompanionGrowth> {
    let mut growth = CompanionGrowth::default();
    for sheet in sheets(doc, "ServantConfig")? {
        let sheet = Some(sheet);
        growth.most_places = fields(doc, first_child(doc, sheet, "Storage")?)?.number("maxSize");
        let evolution = at(doc, sheet, &["PetConfig", "PetEvolution"])?;
        let row = fields(doc, evolution)?;
        growth.evolution = Evolution {
            level: row.integer("needLevel", 0),
            price: money(&row, "gold"),
            materials: Vec::new(),
        };
        let materials = first_child(doc, evolution, "MaterialList")?;
        for material in named(doc, materials, "Material")? {
            let row = fields(doc, Some(material))?;
            for _ in 0..row.number("amount") {
                growth.evolution.materials.push(row.number("templateId"));
            }
        }
        let combining = fields(doc, at(doc, sheet, &["PetConfig", "PetMix"])?)?;
        growth.combining_price = money(&combining, "gold");
        let items = at(doc, sheet, &["PetConfig", "PetLevel", "PetExpItem"])?;
        for item in named(doc, items, "ItemData")? {
            let row = fields(doc, Some(item))?;
            let experience = row.integer("value", 0);
            if experience > 0 {
                growth
                    .experience
                    .insert(row.number("templateId"), experience);
            }
        }
        let promotion = at(doc, sheet, &["PartnerConfig", "PartnerMix"])?;
        let mut prices = BTreeMap::new();
        for main in named(doc, promotion, "MainCondition")? {
            let level = fields(doc, Some(main))?.integer("mainLevel", 0);
            let mut row = BTreeMap::new();
            for sub in named(doc, Some(main), "SubCondition")? {
                let entry = fields(doc, Some(sub))?;
                row.insert(entry.integer("subLevel", 0), money(&entry, "requiredMoney"));
            }
            prices.insert(level, row.into_values().collect());
        }
        growth.promotion_prices = prices.into_values().collect();
        let gifts = at(doc, sheet, &["PartnerConfig", "ConditionalSkillData"])?;
        growth.gift_voucher = fields(doc, gifts)?.number("resetItemTemplateId");
    }
    // Every bond skill has one entry for each fellowship there is.
    for sheet in sheets(doc, "ServantSkill")? {
        let skills = first_child(doc, Some(sheet), "ActiveSkillData")?;
        for skill in named(doc, skills, "ActiveSkill")? {
            for entry in named(doc, Some(skill), "SkillData")? {
                let grade = fields(doc, Some(entry))?.integer("grade", 0);
                growth.most_fellowship = growth.most_fellowship.max(grade);
            }
        }
    }
    Ok(growth)
}

pub(super) fn adventures(doc: &Document) -> io::Result<CompanionAdventures> {
    let mut all = CompanionAdventures::default();
    for sheet in sheets(doc, "ServantAdventureField")? {
        for area in named(doc, Some(sheet), "Field")? {
            let row = fields(doc, Some(area))?;
            let mut runs = Vec::new();
            for run in named(doc, Some(area), "Adventure")? {
                let row = fields(doc, Some(run))?;
                runs.push(AdventureRun {
                    grade: row.integer("servantGrade", 0),
                    least_level: row.integer("servantMinLevel", 0),
                    most_level: row.integer("servantMaxLevel", 0),
                    seconds: i64::from(row.number("defaultSuccessTime")),
                    reward: row.integer("defaultCompensation", 0),
                    great_reward: row.integer("criticalCompensation", 0),
                });
            }
            all.areas.push(CompanionArea {
                id: row.integer("id", 0),
                energy: row.integer("energyDecrease", 0),
                closed: row.flag("hideField"),
                runs,
            });
        }
    }
    for sheet in sheets(doc, "ServantAdventureCompensation")? {
        for table in named(doc, Some(sheet), "AdventureCompensation")? {
            let mut kinds = Vec::new();
            for kind in named(doc, Some(table), "Compensation")? {
                let mut bags = Vec::new();
                for bag in named(doc, Some(kind), "Itembag")? {
                    let mut items = Vec::new();
                    for item in named(doc, Some(bag), "Item")? {
                        let row = fields(doc, Some(item))?;
                        items.push(AdventureReward {
                            item: row.number("templateId"),
                            min: row.number("min"),
                            max: row.number("max"),
                        });
                    }
                    bags.push((fields(doc, Some(bag))?.precise("probability"), items));
                }
                let row = fields(doc, Some(kind))?;
                kinds.push(AdventureRewards {
                    chance: row.precise("probability"),
                    grade: row.integer("itembagGrade", 0),
                    bags,
                });
            }
            let id = fields(doc, Some(table))?.integer("id", 0);
            all.rewards.insert(id, kinds);
        }
    }
    for sheet in sheets(doc, "ServantConfig")? {
        let tickets = first_child(doc, Some(sheet), "ServantAdventureReduceTimeTicket")?;
        for ticket in named(doc, tickets, "ReduceTimeTicket")? {
            let row = fields(doc, Some(ticket))?;
            all.tickets.push(AdventureTicket {
                item: row.number("templateId"),
                seconds: i64::from(row.number("second")),
            });
        }
    }
    Ok(all)
}
