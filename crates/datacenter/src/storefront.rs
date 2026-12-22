// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashSet, io};

use crate::{ActorTemplate, distance_squared, interactions::valid_position};
use serde::Deserialize;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Storefront {
    #[serde(alias = "name")]
    pub name: String,
    #[serde(alias = "zoneId")]
    pub zone_id: i32,
    #[serde(alias = "position")]
    pub position: [f32; 3],
    #[serde(alias = "radius")]
    radius: f32,
    #[serde(alias = "offers")]
    offers: Vec<Offer>,
    #[serde(alias = "npc", default)]
    pub npc: Option<ActorTemplate>,
    #[serde(alias = "dialogueTextId", default)]
    dialogue_text_id: u32,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Offer {
    #[serde(alias = "itemId")]
    item_id: u32,
    #[serde(alias = "buyPrice", default)]
    buy_price: u32,
    #[serde(alias = "sellPrice", default)]
    sell_price: u32,
}

impl Storefront {
    pub(crate) fn validate(&self) -> io::Result<()> {
        let mut ids = HashSet::new();
        if self.name.trim().is_empty()
            || self.name.encode_utf16().count() > 64
            || self.zone_id <= 0
            || !self.radius.is_finite()
            || !(0.0..=1_000_000.0).contains(&self.radius)
            || self.radius == 0.0
            || !valid_position(self.position)
            || self.npc.is_some_and(|npc| !npc.valid())
            || self.offers.is_empty()
            || self.offers.iter().any(|offer| {
                offer.item_id == 0
                    || (offer.buy_price == 0 && offer.sell_price == 0)
                    || !ids.insert(offer.item_id)
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid storefront rule",
            ));
        }
        Ok(())
    }

    pub(crate) fn distance_in_range(&self, zone_id: i32, xyz: [f32; 3]) -> Option<f32> {
        if zone_id != self.zone_id {
            return None;
        }
        let squared_distance = distance_squared(self.position, xyz);
        (squared_distance <= self.radius.powi(2)).then_some(squared_distance)
    }

    pub fn in_range(&self, zone_id: i32, xyz: [f32; 3]) -> bool {
        self.distance_in_range(zone_id, xyz).is_some()
    }

    /// What the merchant asks for `item`, or pays for it. It never pays more than it asks: a few
    /// goods are authored the other way round and would be free money.
    pub fn price(&self, item: u32, buying: bool) -> Option<u32> {
        let offer = self.offers.iter().find(|offer| offer.item_id == item)?;
        let price = if buying {
            offer.buy_price
        } else if offer.buy_price == 0 {
            offer.sell_price
        } else {
            offer.sell_price.min(offer.buy_price)
        };
        (price != 0).then_some(price)
    }

    pub fn dialogue_text_id(&self) -> u32 {
        self.dialogue_text_id
    }

    pub fn offers(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.offers
            .iter()
            .filter(|offer| offer.buy_price > 0)
            .map(|offer| (offer.item_id, offer.buy_price))
    }

    /// Builds the storefront of a world merchant from its configured goods
    /// (`services/merchant_items.tsv`), or `None` when it has none.
    pub fn for_merchant_goods(
        name: String,
        zone_id: i32,
        position: [f32; 3],
        goods: &[tera_assets::MerchantItem],
    ) -> Option<Self> {
        let mut seen = HashSet::new();
        let offers: Vec<_> = goods
            .iter()
            .filter(|good| good.item_id != 0 && good.buy_price > 0 && seen.insert(good.item_id))
            .map(|good| Offer {
                item_id: good.item_id,
                buy_price: good.buy_price,
                sell_price: good.sell_price,
            })
            .collect();
        (!offers.is_empty()).then_some(Self {
            name,
            zone_id,
            position,
            radius: 350.0,
            offers,
            npc: None,
            dialogue_text_id: 1,
        })
    }

    /// Builds a runtime storefront for a world merchant NPC without configured goods, backed by
    /// `shop_items.json`.
    pub fn for_world_merchant(
        name: String,
        zone_id: i32,
        position: [f32; 3],
        items: &[crate::ShopCatalogItem],
    ) -> Self {
        let mut seen = HashSet::new();
        let mut ordered: Vec<&crate::ShopCatalogItem> = items
            .iter()
            .filter(|item| item.template_id != 0 && item.price > 0)
            .collect();
        ordered.sort_by_key(|item| {
            if item.shop_category == "Consumables" {
                0u8
            } else {
                1u8
            }
        });
        let offers = ordered
            .into_iter()
            .filter(|item| seen.insert(item.template_id))
            .map(|item| Offer {
                item_id: item.template_id,
                buy_price: item.price,
                sell_price: (item.price / 4).max(1),
            })
            .collect();
        Self {
            name,
            zone_id,
            position,
            radius: 350.0,
            offers,
            npc: None,
            dialogue_text_id: 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn no_merchant_pays_more_than_it_asks() {
        let shop = |goods: &[tera_assets::MerchantItem]| {
            Storefront::for_merchant_goods("Shop".into(), 5, [0.0; 3], goods)
        };
        // Authored as 9,346 to buy and 10,000 to sell.
        let shards = shop(tera_assets::merchant_items(219, 7010)).unwrap();
        assert_eq!(shards.price(71468, true), Some(9_346));
        assert_eq!(shards.price(71468, false), Some(9_346));
        // Nowhere, and at no other merchant either.
        let (mut asked, mut paid) = (HashMap::new(), HashMap::new());
        let table = include_str!("../../../assets/game/services/merchant_items.tsv");
        for row in table.lines().skip(1) {
            let row: Vec<u32> = row
                .split('\t')
                .map(|value| value.parse().unwrap())
                .collect();
            let good = tera_assets::MerchantItem {
                item_id: row[2],
                buy_price: row[3],
                sell_price: row[4],
            };
            let shop = shop(&[good]).unwrap();
            let ask = asked.entry(good.item_id).or_insert(u32::MAX);
            *ask = shop.price(good.item_id, true).unwrap().min(*ask);
            let pay = paid.entry(good.item_id).or_insert(0);
            *pay = shop.price(good.item_id, false).unwrap_or(0).max(*pay);
        }
        assert!(asked.len() > 300);
        for (item, pays) in paid {
            assert!(pays <= asked[&item], "item {item}");
        }
    }
}
