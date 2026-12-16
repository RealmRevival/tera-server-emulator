// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn check(
    directory: &Path,
    manifest: &Manifest,
    findings: &mut Vec<MissingReference>,
) -> io::Result<Keys> {
    let metadata: ItemCatalog = read_json(directory, ITEM_METADATA_FILE)?;
    count(
        "item categories",
        manifest.item_categories,
        metadata.categories.len(),
    )?;
    count(
        "item levels",
        manifest.equipment_levels,
        metadata.equipment.len(),
    )?;
    count(
        "item cooldowns",
        manifest.item_cooldowns,
        metadata.cooldowns.len(),
    )?;
    let equipment = Table {
        directory,
        name: "equipment_stats.json",
        expected: manifest.equipment_stats,
    };
    let mut known_items: Keys = metadata.categories.keys().copied().map(id).collect();
    let mut equipment_ids = Keys::new();
    for row in equipment.json::<EquipmentStats>()? {
        equipment.unique(&mut equipment_ids, id(row.item_id))?;
        known_items.insert(id(row.item_id));
        if metadata.equipment.get(&row.item_id) != Some(&row.item_level)
            || metadata.cooldowns.get(&row.item_id).copied().unwrap_or(0) != row.cool_time_sec
        {
            return Err(invalid(format!(
                "{}: item {} disagrees with {ITEM_METADATA_FILE}",
                equipment.name, row.item_id
            )));
        }
    }
    known_items.extend(
        Table {
            directory,
            name: "item_use.json",
            expected: manifest.item_use,
        }
        .ids("TemplateId")?,
    );
    let shop = Table {
        directory,
        name: "shop_items.json",
        expected: manifest.shop_items,
    };
    for key in shop.ids("TemplateId")? {
        reference(
            findings,
            (shop.name, key, "TemplateId"),
            ("item index", key, &known_items),
        );
    }
    Ok(known_items)
}
