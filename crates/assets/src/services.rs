// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::{HashMap, HashSet};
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

/// The shop a token opens when it is used from the bag (`services/token_shops.tsv`). Everything
/// in it is paid with that token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenShop {
    pub token_id: u32,
    /// Client menu that titles the window (`MenuList`).
    pub menu_id: i32,
    pub tabs: Vec<TokenShopTab>,
}

/// One tab of a token shop, with its goods in shop order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenShopTab {
    /// `StrSheet_Npc` string that names the tab.
    pub name_id: i32,
    /// Items with their price in tokens.
    pub goods: Vec<(u32, i32)>,
}

impl TokenShop {
    /// What one `item` costs here, if the shop sells it.
    pub fn price(&self, item: u32) -> Option<i32> {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.goods)
            .find(|&&(id, _)| id == item)
            .map(|&(_, price)| price)
    }
}

fn token_shops() -> &'static HashMap<u32, TokenShop> {
    static TABLE: OnceLock<HashMap<u32, TokenShop>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table: HashMap<u32, TokenShop> = HashMap::new();
        for row in rows(crate::tables::TOKEN_SHOPS) {
            let (token_id, name_id) = (row.get(0), row.get(2));
            let shop = table.entry(token_id).or_insert_with(|| TokenShop {
                token_id,
                menu_id: row.get(1),
                tabs: Vec::new(),
            });
            let offer = (row.get(3), row.get(4));
            match shop.tabs.last_mut().filter(|tab| tab.name_id == name_id) {
                Some(tab) => tab.goods.push(offer),
                None => shop.tabs.push(TokenShopTab {
                    name_id,
                    goods: vec![offer],
                }),
            }
        }
        table
    })
}

/// The shop that using token `token_id` opens, if it has one.
pub fn token_shop(token_id: u32) -> Option<&'static TokenShop> {
    token_shops().get(&token_id)
}

/// Whether an NPC of the historical server takes `token_id` as payment
/// (`services/token_merchants.tsv`). Those shops are not modelled yet.
pub fn merchant_takes_token(token_id: u32) -> bool {
    static TABLE: OnceLock<HashSet<u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::TOKEN_MERCHANTS)
                .map(|row| row.get(0))
                .collect()
        })
        .contains(&token_id)
}
