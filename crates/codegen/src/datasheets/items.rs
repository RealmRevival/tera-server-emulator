// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::Path,
};

use super::{Table, attr, invalid, number, parse, read, tsv};

/// Equipment level of each item that names an `itemLevelId`: the base level of its
/// `EquipmentItemLevelData` entry, the level each enchant step adds and the steps that add a
/// different amount. GF strips both the item reference and the level table, so its own `level`
/// attribute is not the equipment level the character sheet shows.
pub(super) fn item_levels(directory: &Path) -> io::Result<Table> {
    let levels = read(directory, "EquipmentItemLevelData.xml")?;
    let levels = parse(&levels)?;
    let mut by_id = BTreeMap::new();
    for node in levels
        .root_element()
        .descendants()
        .filter(|node| node.has_tag_name("ItemLevel"))
    {
        let id: u32 = attr(node, "id")?
            .parse()
            .map_err(|_| invalid("ItemLevel id is not a number"))?;
        let mut per_enchant = "0".to_owned();
        let mut steps = Vec::new();
        for add in node.children().filter(|n| n.has_tag_name("AddPerEnchant")) {
            match add.attribute("enchantStep") {
                Some(step) => steps.push(format!("{}:{}", step.trim(), number(add, "value")?)),
                None => per_enchant = number(add, "value")?,
            }
        }
        let base = number(node, "defaultItemLevel")?;
        let steps = if steps.is_empty() {
            "-".to_owned()
        } else {
            steps.join(",")
        };
        by_id.insert(id, [base, per_enchant, steps]);
    }
    let items = read(directory, "ItemTemplate.xml")?;
    let items = parse(&items)?;
    let mut rows = BTreeMap::new();
    for node in items
        .root_element()
        .descendants()
        .filter(|node| node.has_tag_name("Item"))
    {
        let Some(level_id) = node
            .attribute("itemLevelId")
            .and_then(|id| id.trim().parse::<u32>().ok())
        else {
            continue;
        };
        let Some(level) = by_id.get(&level_id) else {
            continue;
        };
        let id: u32 = attr(node, "id")?
            .parse()
            .map_err(|_| invalid("Item id is not a number"))?;
        rows.insert(id, level.clone());
    }
    Ok(Table {
        path: tera_assets::tables::ITEM_LEVELS.path,
        content: tsv(
            &["item_id", "item_level", "per_enchant", "enchant_steps"],
            rows.into_iter()
                .map(|(id, [base, per, steps])| vec![id.to_string(), base, per, steps]),
        ),
    })
}

/// The goods each world merchant sells, in shop order: `VillagerMenu` names the `Merchant`
/// menu of an NPC, `BuyMenuList` its item lists and `BuyList` their items. The price is the
/// item's `buyPrice` times the list's `priceRevision`; `sell_price` is what the merchant pays
/// back. GF keeps none of these server sheets, so world merchants would otherwise offer every
/// priced item.
pub(super) fn merchant_items(directory: &Path) -> io::Result<Table> {
    let prices = item_prices(directory)?;
    let lists = read(directory, "BuyList.xml")?;
    let lists = parse(&lists)?;
    let mut items_by_list: HashMap<&str, Vec<(u32, u64)>> = HashMap::new();
    for list in lists
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("List"))
    {
        let entries = items_by_list.entry(attr(list, "id")?).or_default();
        for item in list.children().filter(|n| n.has_tag_name("Item")) {
            let id: u32 = attr(item, "itemId")?
                .parse()
                .map_err(|_| invalid("BuyList itemId is not a number"))?;
            let revision: u64 = item
                .attribute("priceRevision")
                .and_then(|value| value.trim().parse().ok())
                .unwrap_or(1);
            entries.push((id, revision));
        }
    }
    let menus = read(directory, "BuyMenuList.xml")?;
    let menus = parse(&menus)?;
    let mut lists_by_menu: HashMap<&str, Vec<&str>> = HashMap::new();
    for menu in menus
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("Menu"))
    {
        let lists = lists_by_menu.entry(attr(menu, "id")?).or_default();
        for list in menu.children().filter(|n| n.has_tag_name("ItemList")) {
            lists.push(attr(list, "id")?);
        }
    }
    let villagers = read(&directory.join("VillagerData"), "VillagerMenu.xml")?;
    let villagers = parse(&villagers)?;
    let mut rows = BTreeMap::new();
    for villager in villagers
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("Villager"))
    {
        let Some((zone, template)) = attr(villager, "id")?.split_once(',') else {
            continue;
        };
        let (Ok(zone), Ok(template)) = (zone.trim().parse::<u32>(), template.trim().parse::<u32>())
        else {
            continue;
        };
        let mut goods = Vec::new();
        let mut seen = HashSet::new();
        for menu in villager
            .children()
            .filter(|n| n.has_tag_name("Menu") && n.attribute("type") == Some("Merchant"))
        {
            let lists = lists_by_menu
                .get(attr(menu, "id")?)
                .map_or(&[][..], Vec::as_slice);
            for list in lists {
                for &(item, revision) in items_by_list.get(list).map_or(&[][..], Vec::as_slice) {
                    let Some(&(buy, sell)) = prices.get(&item) else {
                        continue;
                    };
                    if buy > 0 && seen.insert(item) {
                        goods.push([
                            item.to_string(),
                            (buy * revision).to_string(),
                            sell.to_string(),
                        ]);
                    }
                }
            }
        }
        if !goods.is_empty() {
            rows.insert((zone, template), goods);
        }
    }
    Ok(Table {
        path: tera_assets::tables::MERCHANT_ITEMS.path,
        content: tsv(
            &[
                "hunting_zone_id",
                "template_id",
                "item_id",
                "buy_price",
                "sell_price",
            ],
            rows.into_iter().flat_map(|((zone, template), goods)| {
                goods.into_iter().map(move |[item, buy, sell]| {
                    vec![zone.to_string(), template.to_string(), item, buy, sell]
                })
            }),
        ),
    })
}

/// `ItemTemplate` `buyPrice` and `sellPrice` by item.
fn item_prices(directory: &Path) -> io::Result<HashMap<u32, (u64, u64)>> {
    let items = read(directory, "ItemTemplate.xml")?;
    let items = parse(&items)?;
    let price = |node: roxmltree::Node, name| {
        node.attribute(name)
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };
    items
        .root_element()
        .descendants()
        .filter(|node| node.has_tag_name("Item"))
        .map(|node| {
            let id = attr(node, "id")?
                .parse()
                .map_err(|_| invalid("Item id is not a number"))?;
            Ok((id, (price(node, "buyPrice"), price(node, "sellPrice"))))
        })
        .collect()
}
