// SPDX-License-Identifier: AGPL-3.0-only
//! Reputations: how many points of each a character can hold, and what the points buy.

use super::*;

/// A reputation (`ReputationSystem/NpcGuildList`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Reputation {
    pub id: i32,
    /// The heading it stands under in the reputation window.
    pub group: i32,
    /// The grade every character begins with. The server does not raise it.
    pub grade: i32,
    /// A character cannot hold more points.
    pub most_points: i32,
    /// What can be bought with its points, by item. Which shop sells it, the client data does not
    /// say (`services/point_shops.tsv`).
    #[serde(default)]
    pub goods: BTreeMap<u32, ReputationGood>,
}

/// The price of an item in points, and the grade it takes (`ReputationItem/SellItem`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ReputationGood {
    pub price: i32,
    pub grade: i32,
    /// Whether the dressing room shows it (`StyleShopItemList`).
    #[serde(default)]
    pub dressing_room: bool,
}

impl RuntimeCatalog {
    pub fn reputation(&self, id: i32) -> Option<&Reputation> {
        self.reputations.iter().find(|known| known.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the merchants sell exists in the client data, with a price that a character can hold.
    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn the_client_catalog_prices_what_merchants_sell_for_points() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::from_cache(&path).unwrap();
        let paying = [609, 616, 617].map(|id| {
            let known = catalog.reputation(id).unwrap();
            (
                known.group,
                known.grade,
                known.most_points,
                known.goods.len(),
            )
        });
        assert_eq!(
            paying,
            [
                (3, 6, 20_000, 582),
                (13, 5, 100_000, 18),
                (11, 5, 100_000, 19)
            ]
        );
        // The dressing room has costumes for half a year, at three prices.
        let vanguard = catalog.reputation(catalog.vanguard().reputation).unwrap();
        let mut costumes = BTreeMap::new();
        for (&item, good) in &vanguard.goods {
            if good.dressing_room {
                let kind = catalog.items.category(item).unwrap();
                assert!(kind.starts_with("style_"), "{item}: {kind}");
                assert!(!catalog.items.is_event_item(item), "{item}");
                assert_eq!(catalog.items.lifetime(item), Some(180 * 86_400), "{item}");
                assert!(good.grade <= vanguard.grade, "{item}");
                *costumes.entry(good.price).or_insert(0) += 1;
            }
        }
        assert_eq!(costumes.values().sum::<i32>(), 341);
        assert_eq!(
            costumes.into_keys().collect::<Vec<_>>(),
            [1_200, 2_800, 4_200]
        );
        for (zone, template) in [(183, 2058), (183, 2059), (2000, 60000), (2003, 6000)] {
            let shop = tera_assets::merchant_shop(zone, template).unwrap();
            let tera_assets::Currency::Reputation(id) = shop.currency else {
                panic!("{zone}:{template} takes no points");
            };
            let known = catalog.reputation(id).unwrap();
            for &(item, _) in shop.tabs.iter().flat_map(|tab| &tab.goods) {
                let good = known.goods[&item];
                assert!((1..=known.most_points).contains(&good.price), "{item}");
                assert!(good.grade <= known.grade, "{item}");
                assert!(!catalog.items.is_event_item(item), "{item}");
            }
        }
    }
}
