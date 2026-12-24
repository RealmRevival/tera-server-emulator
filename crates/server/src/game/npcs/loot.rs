// SPDX-License-Identifier: AGPL-3.0-only
use super::GOLD_ITEM_ID;
use tera_assets::LevelGap;
use tera_datacenter::NpcLootBag;

/// A chance in basis points with the boosts of the party. Gold has a boost of its own, when it
/// is picked up.
pub(crate) fn likelier(chance_bp: u32, boost: f64, gold: bool) -> u32 {
    if gold {
        return chance_bp;
    }
    // A chance never falls below its own.
    (f64::from(chance_bp) * boost.max(1.0))
        .round()
        .min(10_000.0) as u32
}

/// Rolls monster loot: each bag drops on its own chance (basis points) and then
/// yields one item picked by weight, with an amount uniform in its range. Bags drop less often
/// for who is far above the monster (`gap`), and `boost` multiplies the chance of items.
pub(crate) fn roll_loot_bags(
    bags: &[NpcLootBag],
    (gap, boost): (LevelGap, f64),
    mut rand: impl FnMut() -> u64,
) -> Vec<(u32, i32)> {
    let mut drops = Vec::new();
    for bag in bags {
        let gold = bag.items.iter().any(|item| item.item_id == GOLD_ITEM_ID);
        let kept = if gold { gap.gold } else { gap.items };
        let chance = (f64::from(likelier(bag.chance_bp, boost, gold)) * kept) as u32;
        if bag.items.is_empty() || (rand() % 10_000) as u32 >= chance {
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
        let even = tera_assets::level_gap(20, 20);
        // Gold: chance roll 499 < 500 drops, amount 100 + 7 % 11. Bag 2: weight 3_000 picks the
        // second item, amount 2 + 5 % 3. The zero-chance bag never drops.
        let mut rolls = [499, 0, 7, 9_999, 3_000, 5, 0].into_iter();
        let drops = roll_loot_bags(&bags, (even, 1.0), || rolls.next().unwrap());
        assert_eq!(drops, [(GOLD_ITEM_ID, 107), (6551, 4)]);

        // A failed chance roll consumes no further numbers and drops nothing.
        let mut rolls = [500, 10_000, 2_999, 0, 0].into_iter();
        let drops = roll_loot_bags(&bags, (even, 1.0), || rolls.next().unwrap());
        assert_eq!(drops, [(8001, 1)]);
    }

    #[test]
    fn a_boost_makes_items_likelier_but_not_gold() {
        let bags = [
            bag(500, &[(GOLD_ITEM_ID, 100, 100, 10_000)]),
            bag(500, &[(8001, 1, 1, 10_000)]),
        ];
        let drops = |boost: f64, roll: u64| {
            let mut rolls = [500, roll, 0, 0].into_iter();
            roll_loot_bags(&bags, (tera_assets::level_gap(20, 20), boost), || {
                rolls.next().unwrap()
            })
        };
        assert_eq!(drops(1.0, 500), []);
        assert_eq!(drops(1.2, 599), [(8001, 1)]);
        assert_eq!(drops(1.2, 600), []);
        assert_eq!(likelier(9_000, 2.0, false), 10_000);
        assert_eq!(likelier(500, 0.5, false), 500);
    }

    #[test]
    fn monsters_far_below_drop_no_gold_and_fewer_items() {
        let bags = [
            bag(10_000, &[(GOLD_ITEM_ID, 100, 100, 10_000)]),
            bag(10_000, &[(8001, 1, 1, 10_000)]),
        ];
        let drops = |levels: i32, chance: u64| {
            let gap = tera_assets::level_gap(20 + levels, 20);
            // Every roll is the same: with one item and one amount only the chance counts.
            let drops = roll_loot_bags(&bags, (gap, 1.0), || chance);
            drops.into_iter().map(|(item, _)| item).collect::<Vec<_>>()
        };
        assert_eq!(drops(3, 9_999), [GOLD_ITEM_ID, 8001]);
        // From four levels on gold comes less often, from six on items too.
        assert_eq!(drops(4, 8_999), [GOLD_ITEM_ID, 8001]);
        assert_eq!(drops(4, 9_000), [8001]);
        assert!(drops(6, 9_000).is_empty());
        assert_eq!(drops(7, 1), [8001]);
        assert_eq!(drops(50, 4_999), [8001]);
        assert!(drops(50, 5_000).is_empty());
    }

    #[test]
    fn loot_tables_resolve_every_bag() {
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
