// SPDX-License-Identifier: AGPL-3.0-only
use tera_datacenter::NpcLootBag;
/// Rolls the historical monster loot: each bag drops on its own chance (basis points) and then
/// yields one item picked by weight, with an amount uniform in its range.
pub(crate) fn roll_loot_bags(
    bags: &[NpcLootBag],
    mut rand: impl FnMut() -> u64,
) -> Vec<(u32, i32)> {
    let mut drops = Vec::new();
    for bag in bags {
        if bag.items.is_empty() || (rand() % 10_000) as u32 >= bag.chance_bp {
            continue;
        }
        let total: u64 = bag
            .items
            .iter()
            .map(|item| u64::from(item.weight_bp.max(1)))
            .sum();
        let mut pick = rand() % total;
        let Some(item) = bag.items.iter().find(|item| {
            let weight = u64::from(item.weight_bp.max(1));
            if pick < weight {
                return true;
            }
            pick -= weight;
            false
        }) else {
            continue;
        };
        if item.item_id == 0 || item.min_amount <= 0 || item.max_amount < item.min_amount {
            continue;
        }
        let span = (item.max_amount - item.min_amount + 1) as u64;
        drops.push((item.item_id, item.min_amount + (rand() % span) as i32));
    }
    drops
}

#[cfg(test)]
mod tests {
    use super::super::GOLD_ITEM_ID;
    use super::*;
    use std::collections::HashSet;

    fn bag(chance_bp: u32, items: &[(u32, i32, i32, u32)]) -> NpcLootBag {
        NpcLootBag {
            chance_bp,
            items: items
                .iter()
                .map(
                    |&(item_id, min_amount, max_amount, weight_bp)| tera_datacenter::NpcLootItem {
                        item_id,
                        min_amount,
                        max_amount,
                        weight_bp,
                    },
                )
                .collect(),
        }
    }

    #[test]
    fn loot_bags_roll_chance_weight_and_amount() {
        let bags = [
            bag(500, &[(GOLD_ITEM_ID, 100, 110, 10_000)]),
            bag(10_000, &[(8001, 1, 1, 3_000), (6551, 2, 4, 7_000)]),
            bag(0, &[(99, 1, 1, 10_000)]),
        ];
        // Gold: chance roll 499 < 500 drops, amount 100 + 7 % 11. Bag 2: weight 3_000 picks the
        // second item, amount 2 + 5 % 3. The zero-chance bag never drops.
        let mut rolls = [499, 0, 7, 9_999, 3_000, 5, 0].into_iter();
        let drops = roll_loot_bags(&bags, || rolls.next().unwrap());
        assert_eq!(drops, [(GOLD_ITEM_ID, 107), (6551, 4)]);

        // A failed chance roll consumes no further numbers and drops nothing.
        let mut rolls = [500, 10_000, 2_999, 0, 0].into_iter();
        let drops = roll_loot_bags(&bags, || rolls.next().unwrap());
        assert_eq!(drops, [(8001, 1)]);
    }

    #[test]
    fn historical_loot_tables_resolve_every_bag() {
        let world = tera_datacenter::world_tables::embedded().unwrap();
        let lists: HashSet<u64> = world["lootBags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|bag| bag["id"].as_u64().unwrap())
            .collect();
        let rows = world["npcLoot"].as_array().unwrap();
        assert!(!rows.is_empty());
        for row in rows {
            for bag in row["bags"].as_array().unwrap() {
                assert!(lists.contains(&bag["bag"].as_u64().unwrap()), "{row}");
                assert!((1..=10_000).contains(&bag["chanceBp"].as_u64().unwrap()));
            }
        }
    }
}
