// SPDX-License-Identifier: AGPL-3.0-only
//! Enhancement points from `EpData`, `EpExp` and `EpPerk`.

use std::{collections::BTreeMap, io};

use crate::{Document, EpEffect, EpLevel, EpPerk, EpPerkLevel, EpSystem};

use super::{class_index, fields, rows, sheets};

pub(super) fn ep_system(doc: &Document) -> io::Result<EpSystem> {
    let mut system = EpSystem::default();
    for sheet in sheets(doc, "EpData")? {
        let data = fields(doc, Some(sheet))?;
        system.max_level = data.integer("maxEpLevel", 0);
        system.max_points = data.integer("maxEp", 0);
        for entry in doc.children(sheet)? {
            if doc.name(entry)? == "EpPageData" {
                let pages = fields(doc, Some(entry))?;
                system.pages = pages.integer("maxPage", 1);
                system.page_cost = i64::from(pages.integer("cost", 0));
            }
        }
    }
    let mut levels = BTreeMap::new();
    rows(doc, "EpExp", |row| {
        let level = EpLevel {
            ends: i64::from(row.integer("exp", 0)),
            points: row.integer("earnEp", 0),
        };
        levels.insert(row.integer("level", -1), level);
    })?;
    // Nobody gets past the last level.
    system.levels = levels
        .range(0..=system.max_level)
        .map(|(_, level)| *level)
        .collect();
    let mut perks: BTreeMap<i32, (Option<i32>, BTreeMap<i32, EpPerkLevel>)> = BTreeMap::new();
    for sheet in sheets(doc, "EpPerk")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            let id = row.integer("id", 0);
            let class = row.text("usableClass").trim();
            let character_class = class_index(class);
            if id <= 0 || character_class.is_none() && class != "Common" {
                continue;
            }
            let (_, levels) = perks
                .entry(id)
                .or_insert_with(|| (character_class, BTreeMap::new()));
            levels.insert(row.integer("level", 0), perk_level(doc, entry)?);
        }
    }
    system.perks = perks
        .into_iter()
        .map(|(id, (character_class, levels))| {
            let complete = levels.keys().copied().eq(1..=levels.len() as i32);
            if !complete {
                let problem = format!("EP perk {id} lacks a level");
                return Err(io::Error::new(io::ErrorKind::InvalidData, problem));
            }
            Ok(EpPerk {
                id,
                character_class,
                levels: levels.into_values().collect(),
            })
        })
        .collect::<io::Result<_>>()?;
    Ok(system)
}

fn perk_level(doc: &Document, entry: crate::Element<'_>) -> io::Result<EpPerkLevel> {
    let mut level = EpPerkLevel {
        cost: fields(doc, Some(entry))?.integer("spendEp", 0),
        ..Default::default()
    };
    for part in doc.children(entry)? {
        match doc.name(part)?.as_str() {
            "Condition" => {
                let asks = fields(doc, Some(part))?;
                level.required_level = asks.integer("userLevel", 0);
                level.required_ep_level = asks.integer("epLevel", 0);
                level.required_points = asks.integer("totalEp", 0);
                for need in doc.children(part)? {
                    let need = fields(doc, Some(need))?;
                    let perk = need.integer("perkId", 0);
                    level.needs.push((perk, need.integer("perkLevel", 0)));
                }
            }
            "PassiveList" => {
                for effect in doc.children(part)? {
                    let effect = fields(doc, Some(effect))?;
                    level.effects.push(EpEffect {
                        passivity: effect.integer("id", 0),
                        value: effect.decimal("value").unwrap_or(0.0),
                        prob: effect.decimal("prob").map_or(1.0, |prob| prob as f32),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(level)
}
