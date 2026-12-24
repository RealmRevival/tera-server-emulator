// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

use crate::{
    Document,
    cache::{OptionChanges, OptionToken, TokenGroup, TokenKind},
};

use super::{fields, first_child, sheets};

/// Item IDs of a list attribute. A single one is stored as a number.
pub(super) fn item_ids(row: &super::Attributes, name: &str) -> Vec<u32> {
    let single = Some(row.number(name)).filter(|&id| id > 0);
    let listed = row
        .text(name)
        .split(',')
        .filter_map(|id| id.trim().parse().ok());
    match single {
        Some(id) => vec![id],
        None => listed.filter(|&id| id > 0).collect(),
    }
}

pub(super) fn option_changes(doc: &Document) -> io::Result<OptionChanges> {
    let mut tokens = BTreeMap::new();
    let mut token_items = BTreeSet::new();
    for sheet in sheets(doc, "RandomOptionChangeData")? {
        for entry in doc.children(sheet)? {
            let row = fields(doc, Some(entry))?;
            let item = row.number("templateId");
            if item == 0 {
                continue;
            }
            token_items.insert(item);
            let Some(kind) = TokenKind::parse(row.text("itemType")) else {
                continue;
            };
            let mut groups = Vec::new();
            for group in doc.children(entry)? {
                let mut results = Vec::new();
                for result in doc.children(group)? {
                    let result = fields(doc, Some(result))?;
                    results.push((result.number("itemTemplateId"), result.precise("prob")));
                }
                groups.push(TokenGroup {
                    items: item_ids(&fields(doc, Some(group))?, "targetTemplateId"),
                    results,
                });
            }
            let lock = (
                row.number("lockAdditionItemId"),
                row.number("lockAdditionItemAmount"),
            );
            tokens.entry(item).or_insert(OptionToken {
                item,
                kind,
                amount: row.number("itemAmount").max(1),
                bound_only: row.flag("conditionEquip"),
                lock: Some(lock).filter(|&(item, amount)| item > 0 && amount > 0),
                groups,
            });
        }
    }
    let mut changes = OptionChanges {
        tokens: tokens.into_values().collect(),
        ..Default::default()
    };
    for sheet in sheets(doc, "UnidentifiedItemData")? {
        let row = fields(doc, first_child(doc, Some(sheet), "UnidentifyMaterial")?)?;
        changes.materials_per_line = changes
            .materials_per_line
            .max(row.number("defaultMaterialCount"));
        changes.materials.extend(item_ids(&row, "materialItemId"));
    }
    changes.materials.retain(|item| !token_items.contains(item));
    changes.materials.sort_unstable();
    changes.materials.dedup();
    Ok(changes)
}
