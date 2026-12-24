// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::BTreeMap, io};

use crate::{
    BookLevel, BookReward, Card, CardSet, CardSystem, Document, Fusion, FusionKind, Season,
};

use super::{fields, option_changes::item_ids, quests::Node, rows, sheets};

/// The IDs below `node` in elements called `name`, attribute `key`.
fn listed<T: std::str::FromStr>(node: Node<'_>, name: &str, key: &str) -> io::Result<Vec<T>> {
    let mut found = Vec::new();
    for child in node.children()? {
        if child.name()? == name {
            found.extend(child.number::<T>(key)?);
        }
    }
    Ok(found)
}

pub(super) fn card_system(doc: &Document) -> io::Result<CardSystem> {
    let mut system = CardSystem::default();
    rows(doc, "ItemData", |row| {
        let (item, card) = (row.number("id"), row.integer("linkCardId", 0));
        if card > 0 && row.text("combatItemType") == "COLLECTION_CARD" {
            system.fragments.entry(item).or_insert(card);
        }
    })?;
    let mut cards = BTreeMap::new();
    for sheet in sheets(doc, "CardTemplateData")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            let id = row.integer("id", 0);
            let passive = Node::new(doc, entry).child("CardPassive")?;
            cards.entry(id).or_insert(Card {
                id,
                level: row.integer("level", 0),
                property: row.integer("property", 0),
                category: row.integer("category", 0),
                needed: row.integer("needAmountForActivation", 1).max(1),
                cost: row.integer("cost", 0),
                points: row.integer("collectionBookPoint", 0),
                superior: row.number("superiorCardItemId"),
                passivities: listed(passive, "Passivity", "id")?,
            });
        }
    }
    cards.remove(&0);
    system.cards = cards.into_values().collect();
    for sheet in sheets(doc, "CardCombineList")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            let node = Node::new(doc, entry);
            let ranks = listed(node, "BonusPassivity", "allCardMinLevel")?;
            let bonuses = listed(node, "BonusPassivity", "id")?;
            system.sets.push(CardSet {
                id: row.integer("id", 0),
                categories: item_ids(&row, "cardCategory")
                    .into_iter()
                    .filter_map(|id| id.try_into().ok())
                    .collect(),
                passivities: listed(node, "BasePassivity", "id")?,
                bonuses: ranks.into_iter().zip(bonuses).collect(),
            });
        }
    }
    collection_book(doc, &mut system)?;
    presets(doc, &mut system)?;
    fusions(doc, &mut system)?;
    Ok(system)
}

fn collection_book(doc: &Document, system: &mut CardSystem) -> io::Result<()> {
    for sheet in sheets(doc, "CollectionBook")? {
        for book in doc.children(sheet)? {
            if fields(doc, Some(book))?.text("type") != "card" {
                continue;
            }
            for part in doc.children(book)? {
                for entry in doc.children(part)? {
                    let row = fields(doc, Some(entry))?;
                    match doc.name(entry)?.as_str() {
                        "LevelData" => system.levels.push(BookLevel {
                            points: row.integer("needPoint", 0),
                            most_cost: row.integer("maxCost", 0),
                            most_cards: row.integer("equipableCardAmount", 0),
                            most_alike: row.integer("duplicateEquipableCardPropertyAmount", 0),
                            most_sets: row.integer("combineListSelectAmount", 0),
                        }),
                        "RewardData" => system.rewards.push(BookReward {
                            id: row.integer("id", 0),
                            points: row.integer("needPoint", 0),
                            item: row.number("rewardItemId"),
                            amount: row.number("amount"),
                        }),
                        _ => {}
                    }
                }
            }
        }
    }
    system.levels.sort_by_key(|level| level.points);
    Ok(())
}

fn presets(doc: &Document, system: &mut CardSystem) -> io::Result<()> {
    for sheet in sheets(doc, "PresetSlotExpend")? {
        for list in doc.children(sheet)? {
            let row = fields(doc, Some(list))?;
            if row.text("type") != "card" {
                continue;
            }
            system.most_presets = row.integer("maxSlotAmount", 1);
            let mut costs = BTreeMap::new();
            for step in doc.children(list)? {
                let step = fields(doc, Some(step))?;
                if step.text("type") == "money" {
                    let owned = step.integer("currentSlotAmount", 0);
                    costs.insert(owned, i64::from(step.integer("needAmount", 0)));
                }
            }
            // Nobody gets past a step that has no price.
            system.preset_costs = (1..).map_while(|owned| costs.remove(&owned)).collect();
        }
    }
    Ok(())
}

fn fusions(doc: &Document, system: &mut CardSystem) -> io::Result<()> {
    let mut tables: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let mut seasons: BTreeMap<u32, Vec<Season>> = BTreeMap::new();
    for sheet in sheets(doc, "CardCompose")? {
        // The entries name each other, whatever their order.
        for entry in doc.children(sheet)? {
            let (row, node) = (fields(doc, Some(entry))?, Node::new(doc, entry));
            match doc.name(entry)?.as_str() {
                "ItemTable" => {
                    // A second row of an item is the one the client shows as a jackpot.
                    let mut items: Vec<u32> = listed(node, "Item", "templateId")?;
                    items.sort_unstable();
                    items.dedup();
                    tables.insert(row.number("id"), items);
                }
                "NonComposable" => system.unfusable = listed(node, "Item", "templateId")?,
                "Mileage" => {
                    system.mileage.full = row.integer("rewardMileage", 0);
                    system.mileage.item = row.number("rewardItemId");
                    system.mileage.amount = row.number("amount");
                }
                _ => {}
            }
        }
        for entry in doc.children(sheet)? {
            if doc.name(entry)? != "SeasonInfo" {
                continue;
            }
            for group in doc.children(entry)? {
                let id = fields(doc, Some(group))?.number("id");
                for season in doc.children(group)? {
                    let row = fields(doc, Some(season))?;
                    let table = tables.get(&row.number("itemTableId"));
                    seasons.entry(id).or_default().push(Season {
                        order: row.integer("orderId", 0),
                        success: table.cloned().unwrap_or_default(),
                        favoured: item_ids(&row, "seasonCardItemId"),
                    });
                }
            }
        }
        for entry in doc.children(sheet)? {
            if doc.name(entry)? != "CardComposeData" {
                continue;
            }
            let (row, node) = (fields(doc, Some(entry))?, Node::new(doc, entry));
            let kind = match row.text("type") {
                "random" => FusionKind::Random,
                "same" => FusionKind::Same,
                "season" => FusionKind::Season,
                _ => continue,
            };
            let gold = node.child("Material")?.child("Gold")?;
            let table = |name: &str| -> io::Result<_> {
                let id = node.child(name)?.number::<u32>("itemTableId")?;
                Ok(id
                    .and_then(|id| tables.get(&id))
                    .cloned()
                    .unwrap_or_default())
            };
            let group = node.child("SuccessResult")?.number("seasonGroupListId")?;
            system.fusions.push(Fusion {
                id: row.integer("id", 0),
                kind,
                level: row.integer("requiredCardLevel", 0),
                kinds: row.number("cardKindAmount"),
                each: row.number("eachCardAmount"),
                money: gold.number("money")?.unwrap_or_default(),
                mileage: row.integer("failMileagePerCard", 0),
                failure: table("FailResult")?,
                success: table("SuccessResult")?,
                seasons: group.and_then(|id| seasons.remove(&id)).unwrap_or_default(),
            });
        }
    }
    Ok(())
}
