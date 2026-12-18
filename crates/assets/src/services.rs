// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::HashMap;
use std::sync::OnceLock;

/// One item a world merchant sells (`services/merchant_items.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MerchantItem {
    pub item_id: u32,
    pub buy_price: u32,
    /// What the merchant pays back; zero when the item cannot be sold.
    pub sell_price: u32,
}

/// Goods of the world merchant `hunting_zone_id:template_id`, in shop order. Empty for NPCs
/// without a historical merchant menu.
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
