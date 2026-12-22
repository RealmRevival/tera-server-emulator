// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Entry rules of a dungeon continent (`services/dungeons.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DungeonRule {
    pub continent_id: i32,
    /// Entries a character gets per day; zero is unlimited.
    pub daily_limit: u32,
    pub min_level: i32,
    pub min_item_level: i32,
}

/// Every dungeon with entry rules, by continent.
pub fn dungeon_rules() -> &'static [DungeonRule] {
    static TABLE: OnceLock<Vec<DungeonRule>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::DUNGEONS)
            .map(|row| DungeonRule {
                continent_id: row.get(0),
                daily_limit: row.get(1),
                min_level: row.get(2),
                min_item_level: row.get(3),
            })
            .collect()
    })
}

/// The entry rules of `continent_id`, if it is a dungeon with any.
pub fn dungeon_rule(continent_id: i32) -> Option<DungeonRule> {
    dungeon_rules()
        .iter()
        .find(|rule| rule.continent_id == continent_id)
        .copied()
}

/// A kill that clears a dungeon (`services/dungeon_clears.tsv`): any of a dungeon's rows clears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DungeonClear {
    pub continent_id: i32,
    pub hunting_zone_id: u16,
    pub template_id: u32,
    pub kill_count: u32,
}

/// Every dungeon clear condition.
pub fn dungeon_clears() -> &'static [DungeonClear] {
    static TABLE: OnceLock<Vec<DungeonClear>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::DUNGEON_CLEARS)
            .map(|row| DungeonClear {
                continent_id: row.get(0),
                hunting_zone_id: row.get(1),
                template_id: row.get(2),
                kill_count: row.get(3),
            })
            .collect()
    })
}

/// The clear condition of `continent_id` that kills of the NPC meet, if any.
pub fn dungeon_clear(
    continent_id: i32,
    hunting_zone_id: u16,
    template_id: u32,
) -> Option<DungeonClear> {
    dungeon_clears()
        .iter()
        .find(|clear| {
            clear.continent_id == continent_id
                && clear.hunting_zone_id == hunting_zone_id
                && clear.template_id == template_id
        })
        .copied()
}

/// A flight a Pegasus NPC offers (`services/pegasus_routes.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PegasusRoute {
    /// The list of routes this one belongs to; an NPC offers one list.
    pub menu: i32,
    pub route: i32,
    /// `PegasusPaths` path of the client.
    pub path: i32,
    pub fee: i64,
    pub min_level: i32,
    /// `StrSheet_Region` names of both ends.
    pub start_region: i32,
    pub destination_region: i32,
    /// The flight starts without the client's map.
    pub direct: bool,
}

/// Every Pegasus route, menu by menu.
pub fn pegasus_routes() -> &'static [PegasusRoute] {
    static TABLE: OnceLock<Vec<PegasusRoute>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::PEGASUS_ROUTES)
            .map(|row| PegasusRoute {
                menu: row.get(0),
                route: row.get(1),
                path: row.get(2),
                fee: row.get(3),
                min_level: row.get(4),
                start_region: row.get(5),
                destination_region: row.get(6),
                direct: row.get::<u8>(7) != 0,
            })
            .collect()
    })
}

/// Whether a travel item stays in the bag when it is used
/// (`services/reusable_travel_items.tsv`), like the timed Village Atlas.
pub fn is_reusable_travel_item(item: u32) -> bool {
    static TABLE: OnceLock<std::collections::HashSet<u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::REUSABLE_TRAVEL_ITEMS)
                .map(|row| row.get(0))
                .collect()
        })
        .contains(&item)
}

/// An item that evolves into another (`progression/equipment_evolution.tsv`), always with success.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evolution {
    pub result_id: u32,
    pub result_enchant: u32,
    /// Only items bound to their owner evolve.
    pub bound_only: bool,
    pub price: i64,
    /// Items consumed, with their amounts.
    pub materials: Vec<(u32, u32)>,
}

/// What `item_id` at `enchant` evolves into, if anything.
pub fn evolution(item_id: u32, enchant: u32) -> Option<&'static Evolution> {
    static TABLE: OnceLock<HashMap<(u32, u32), Evolution>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::EQUIPMENT_EVOLUTION)
                .map(|row| {
                    let materials: String = row.get(6);
                    let evolution = Evolution {
                        result_id: row.get(2),
                        result_enchant: row.get(3),
                        bound_only: row.get::<u8>(4) != 0,
                        price: row.get(5),
                        materials: materials
                            .split(',')
                            .filter_map(|entry| {
                                let (item, amount) = entry.split_once(':')?;
                                Some((item.parse().ok()?, amount.parse().ok()?))
                            })
                            .collect(),
                    };
                    ((row.get(0), row.get(1)), evolution)
                })
                .collect()
        })
        .get(&(item_id, enchant))
}

/// One item a world merchant sells (`services/merchant_items.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MerchantItem {
    pub item_id: u32,
    pub buy_price: u32,
    /// What the merchant pays back; zero when the item cannot be sold.
    pub sell_price: u32,
}

/// Goods of the world merchant `hunting_zone_id:template_id`, in shop order. Empty for NPCs
/// without a configured merchant menu.
pub fn merchant_items(hunting_zone_id: u16, template_id: u32) -> &'static [MerchantItem] {
    static TABLE: OnceLock<HashMap<(u16, u32), Vec<MerchantItem>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<(u16, u32), Vec<MerchantItem>> = HashMap::new();
            for row in rows(crate::tables::MERCHANT_ITEMS) {
                table
                    .entry((row.get(0), row.get(1)))
                    .or_default()
                    .push(MerchantItem {
                        item_id: row.get(2),
                        buy_price: row.get(3),
                        sell_price: row.get(4),
                    });
            }
            table
        })
        .get(&(hunting_zone_id, template_id))
        .map_or(&[], Vec::as_slice)
}
