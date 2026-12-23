// SPDX-License-Identifier: AGPL-3.0-only
//! What merchants pay for the items of players.

use super::*;

/// What keeps the prices of the client from turning into money for nothing.
#[derive(Default)]
pub(super) struct SaleLimits {
    /// Items that players get as often as they like without paying.
    refused: HashSet<u32>,
    /// The least that any merchant asks for an item.
    asks: HashMap<u32, i64>,
}

impl RuntimeCatalog {
    /// What any merchant pays for one `item`: the client's price, but never more than a merchant
    /// asks for it. Zero is a price as well; `None` when no merchant takes the item. The client
    /// ships which items can be sold. Not taken are, as an emulator rule, items that can be had
    /// again and again for nothing: what the native store gives away, and what quests hand out
    /// anew ([`Self::hands_out_anew`]).
    pub fn merchant_pays(&self, item: u32) -> Option<i64> {
        let price = self.items.sell_price(item)?;
        let limits = self.sale_limits.get_or_init(|| self.find_sale_limits());
        (!limits.refused.contains(&item))
            .then(|| limits.asks.get(&item).map_or(price, |&ask| price.min(ask)))
    }

    /// Whether `quest` hands `item` out at its start as a present, which a character gets once.
    /// Anything else it lacks comes back whenever the quest begins anew.
    pub fn is_quest_present(&self, quest: &JournalQuest, item: u32) -> bool {
        self.items.is_tradable(item) && !quest.needs_item(item)
    }

    /// Items that `quest` hands out once more after it was abandoned, or on request. What a task
    /// only takes to give it back does not count.
    fn hands_out_anew<'a>(&'a self, quest: &'a JournalQuest) -> impl Iterator<Item = u32> + 'a {
        let at_start = quest.starting_items.iter().map(|given| given.item_id);
        let by_tasks = quest.tasks.iter().flat_map(|task| {
            let requested = tera_assets::quest_recovery_items(quest.quest_id, task.id);
            let given = task.granted_items.iter().filter(|given| {
                let same = |taken: &&QuestItemAmount| taken.item_id == given.item_id;
                let taken = task.consumed_items.iter().filter(same);
                taken.map(|taken| taken.amount).sum::<i32>() < given.amount
            });
            let given = given.map(|given| given.item_id);
            given.chain(requested.iter().map(|&(item, _)| item))
        });
        at_start
            .filter(|&item| !self.is_quest_present(quest, item))
            .chain(by_tasks)
    }

    fn find_sale_limits(&self) -> SaleLimits {
        let quests = self.quests.values();
        let refused = quests
            .flat_map(|quest| self.hands_out_anew(quest))
            .chain(self.shop_items.iter().map(|item| item.template_id))
            .collect();
        let mut asks = HashMap::new();
        let goods = tera_assets::all_merchant_items().map(|good| (good.item_id, good.buy_price));
        let configured = self.storefronts.iter().flat_map(Storefront::offers);
        for (item, price) in goods.chain(configured).filter(|&(_, price)| price > 0) {
            let ask = asks.entry(item).or_insert(i64::from(price));
            *ask = i64::from(price).min(*ask);
        }
        SaleLimits { refused, asks }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merchants_pay_the_price_of_the_client_unless_it_makes_money_from_nothing() {
        let quest = |tasks: &str, start: u32| {
            format!(
                r#"{{"QuestId":{start},"IsMission":false,"StartingItems":[{{"ItemId":{start},"Amount":1}}],"Tasks":[{tasks}]}}"#
            )
        };
        let items = serde_json::from_str(
            r#"{"equipment":{},"categories":{},"cooldowns":{},"untradable":[13],"sell_prices":
                {"1":180,"2":0,"3":70,"4":70,"5":70,"10":100,"11":100,"12":100,"13":100,"14":100,"15":100}}"#,
        )
        .unwrap();
        let store = r#"[{"TemplateId":3,"Name":"Free","Price":900}]"#;
        // 11 is a present, 12 is needed by its quest, 13 cannot be passed on, 14 comes from a task
        // that also looks at 15.
        let quests = [
            quest(
                r#"{"Id":1,"Kind":2,"Objectives":[{}],"ConsumedItems":[{"ItemId":15,"Amount":1}],
                "GrantedItems":[{"ItemId":14,"Amount":1},{"ItemId":15,"Amount":1}]}"#,
                11,
            ),
            quest(r#"{"Id":1,"Kind":2,"Objectives":[{"ItemId":12}]}"#, 12),
            quest(r#"{"Id":1,"Kind":2,"Objectives":[{}]}"#, 13),
        ];
        let shop = r#"{"Name":"Shop","ZoneId":5,"Position":[0,0,0],"Radius":9,"Offers":[
            {"ItemId":4,"BuyPrice":60},{"ItemId":5,"BuyPrice":80},{"ItemId":6,"BuyPrice":80}]}"#;
        let quests: Vec<JournalQuest> = quests
            .iter()
            .map(|quest| serde_json::from_str(quest).unwrap())
            .collect();
        let catalog = RuntimeCatalog {
            items,
            shop_items: serde_json::from_str(store).unwrap(),
            quests: quests
                .into_iter()
                .map(|quest| (quest.quest_id, quest))
                .collect(),
            storefronts: vec![serde_json::from_str(shop).unwrap()],
            ..Default::default()
        };
        let pays = |item| catalog.merchant_pays(item);
        assert_eq!(
            [pays(1), pays(2), pays(10)],
            [Some(180), Some(0), Some(100)]
        );
        // Never more than a merchant asks; nothing the client does not let players sell.
        assert_eq!(
            [pays(4), pays(5), pays(6), pays(7)],
            [Some(60), Some(70), None, None]
        );
        // The native store gives 3 away.
        assert_eq!(pays(3), None);
        assert_eq!(
            [pays(11), pays(12), pays(13), pays(14), pays(15)],
            [Some(100), None, None, None, Some(100)]
        );
    }

    /// The gold that one `item` brings on average, by whichever way brings the most: sold as it
    /// is, opened, dismantled, or spent as a token.
    fn worth(catalog: &RuntimeCatalog, item: u32, known: &mut HashMap<u32, f64>) -> f64 {
        let sold = catalog.merchant_pays(item).unwrap_or(0) as f64;
        if let Some(&worth) = known.get(&item) {
            return worth;
        }
        // Stands for the item on a way that leads back to it.
        known.insert(item, sold);
        let mut best = sold;
        for class in 0..13 {
            let opener = Opener {
                class,
                race: 0,
                gender: 0,
            };
            if let BoxContents::Known { fixed, draws } = catalog.box_contents(item, opener) {
                let mut sum = |goods: &[GoodRange]| -> f64 {
                    let value = |&(item, least, most): &GoodRange| {
                        f64::from(least + most) / 2.0 * worth(catalog, item, known)
                    };
                    goods.iter().map(value).sum()
                };
                let drawn: f64 = draws
                    .iter()
                    .map(|draw| draw.chance * sum(&draw.goods))
                    .sum();
                best = best.max(sum(&fixed) + drawn);
            }
        }
        if let Some(rule) = catalog.decomposition(item) {
            let fixed = rule
                .fixed_at(0)
                .map(|output| (output.item_id, f64::from(output.amount)));
            let random = tera_assets::dismantle_random_outputs(rule.id, 0).iter();
            let random = random.map(|output| {
                let amount = f64::from(output.min + output.max) / 2.0;
                (output.item_id, output.probability * amount)
            });
            let outputs: Vec<_> = fixed.chain(random).collect();
            let sum = outputs
                .iter()
                .map(|&(item, amount)| amount * worth(catalog, item, known));
            best = best.max(sum.sum());
        }
        if let Some(shop) = tera_assets::token_shop(item) {
            for &(good, price) in shop.tabs.iter().flat_map(|tab| &tab.goods) {
                if price > 0 {
                    best = best.max(worth(catalog, good, known) / f64::from(price));
                }
            }
        }
        known.insert(item, best);
        best
    }

    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn nothing_free_or_cheaper_turns_into_gold_in_the_client_catalog() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::from_cache(&path).unwrap();
        let sellable = &catalog.items.sell_prices;
        assert!(sellable.len() > 27_000, "{}", sellable.len());
        // A drop of a low monster, and gear, at the price of the client.
        assert_eq!(catalog.merchant_pays(369), Some(100_000_000));

        let mut known = HashMap::new();
        let limits = catalog.find_sale_limits();
        let closed: Vec<_> = limits
            .refused
            .iter()
            .filter(|item| sellable.get(item).is_some_and(|&price| price > 0))
            .collect();
        eprintln!("{} items with a price are refused", closed.len());
        let mut free: Vec<_> = catalog
            .shop_items
            .iter()
            .map(|item| ("store", item.template_id, 0))
            .collect();
        for quest in catalog.quests.values() {
            free.extend(catalog.hands_out_anew(quest).map(|item| ("quest", item, 0)));
        }
        free.extend(
            limits
                .asks
                .iter()
                .map(|(&item, &ask)| ("merchant", item, ask)),
        );
        free.sort_unstable();
        free.dedup();
        let mut machines = Vec::new();
        for (from, item, ask) in free {
            let worth = worth(&catalog, item, &mut known);
            if worth > ask as f64 {
                machines.push(format!("{from}: {item} for {ask} brings {worth}"));
            }
        }
        assert!(machines.is_empty(), "{machines:#?}");
    }
}
