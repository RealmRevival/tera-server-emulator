// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Imports monster loot (`GoldBag` and `ItemBag`) from `CompensationData/ECompensation_*.xml`.
///
/// Returns the per-NPC rows and the shared item lists they reference: thousands of NPCs repeat
/// a few hundred lists (whole gear sets), so each distinct list is stored once in `lootBags`
/// and an NPC bag keeps only its drop chance and the list ID.
pub(super) fn import_npc_loot(
    directory: &Path,
    catalog: &RuntimeCatalog,
) -> io::Result<(Vec<Value>, Vec<Value>)> {
    const GOLD_ITEM_ID: u32 = 20_000_000;
    let comp_dir = directory.join("CompensationData");
    if !comp_dir.is_dir() {
        return Ok((Vec::new(), Vec::new()));
    }
    // Probabilities are fractions of one; keep the smallest positive chance at one basis point.
    let chance = |row: Node, field: &str| -> u32 {
        row.attribute(field)
            .and_then(|text| text.trim().parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
            .map_or(0, |value| {
                (value * 10_000.0).round().clamp(1.0, 10_000.0) as u32
            })
    };
    let amounts = |row: Node| {
        let min = integer(row, "min").max(1);
        (min, integer(row, "max").max(min))
    };
    let mut lists: HashMap<String, u32> = HashMap::new();
    let mut loot_bags = Vec::new();
    let mut intern = |items: Vec<Value>| -> u32 {
        let items = Value::Array(items);
        let next = loot_bags.len() as u32 + 1;
        let id = *lists.entry(items.to_string()).or_insert(next);
        if id == next {
            loot_bags.push(json!({ "id": id, "items": items }));
        }
        id
    };
    let mut rows = Vec::new();
    for (zone, path) in files(&comp_dir, "ECompensation_")? {
        let source = xml_text(&path)?;
        let doc = xml(&source, &path)?;
        for comp in children(doc.root_element(), "Compensation") {
            let key = (zone, integer(comp, "npcTemplateId"));
            if npc(key).is_none_or(|npc_key| catalog.combat.npc(npc_key).is_none()) {
                continue;
            }
            let mut bags = Vec::new();
            for gold in children(comp, "GoldBag") {
                let chance_bp = chance(gold, "probability");
                if chance_bp == 0 {
                    continue;
                }
                let (min, max) = amounts(gold);
                let bag = intern(vec![json!({
                    "itemId": GOLD_ITEM_ID,
                    "minAmount": min,
                    "maxAmount": max,
                    "weightBp": 10_000_u32,
                })]);
                bags.push(json!({ "chanceBp": chance_bp, "bag": bag }));
            }
            for item_bag in children(comp, "ItemBag") {
                let chance_bp = chance(item_bag, "probability");
                if chance_bp == 0 {
                    continue;
                }
                let items: Vec<Value> = children(item_bag, "Item")
                    .filter_map(|item| {
                        let item_id = integer(item, "templateId");
                        let weight_bp = chance(item, "probability");
                        let (min, max) = amounts(item);
                        (item_id > 0 && weight_bp > 0).then(|| {
                            json!({
                                "itemId": item_id,
                                "minAmount": min,
                                "maxAmount": max,
                                "weightBp": weight_bp,
                            })
                        })
                    })
                    .collect();
                if !items.is_empty() {
                    let bag = intern(items);
                    bags.push(json!({ "chanceBp": chance_bp, "bag": bag }));
                }
            }
            if !bags.is_empty() {
                rows.push(json!({ "npc": npc_json(key), "bags": bags }));
            }
        }
    }
    Ok((rows, loot_bags))
}
