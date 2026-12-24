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

/// Chances of bags are rolled in parts of this: some goods drop once in millions of kills.
const CERTAIN: u64 = 100_000_000;
/// The parts in a basis point.
const BASIS_POINT: f64 = 10_000.0;
/// So many of the owners of a kill, by damage, count for its class loot.
const FIGHTERS: usize = 5;

/// Whose gear a monster drops: the class of one of its `fighters` (class and damage). Whoever
/// struck hardest is chosen with a small chance, otherwise it is one of the next four.
pub(crate) fn loot_class(fighters: &[(i32, i64)], mut rand: impl FnMut() -> u64) -> Option<i32> {
    const PARTS: u64 = 100_000;
    let mut best = fighters.to_vec();
    if best.iter().any(|fighter| fighter.1 > 0) {
        best.retain(|fighter| fighter.1 > 0);
    }
    best.sort_by_key(|fighter| std::cmp::Reverse(fighter.1));
    best.truncate(FIGHTERS);
    let first = (tera_assets::constant("loot_class_priority") * PARTS as f64) as u64;
    let chosen = if best.len() > 1 && rand() % PARTS >= first {
        1 + (rand() % (best.len() as u64 - 1)) as usize
    } else {
        0
    };
    best.get(chosen).map(|&(class, _)| class)
}

/// Rolls monster loot: each bag drops on its own chance and then yields one item picked by
/// weight, with an amount uniform in its range. A chance above one drops the bag for each whole
/// one and rolls for the rest. Bags drop less often for who is far above the monster (`gap`), and
/// `boost` multiplies the chance of items.
pub(crate) fn roll_loot_bags<'a>(
    bags: impl IntoIterator<Item = &'a NpcLootBag>,
    (gap, boost): (LevelGap, f64),
    mut rand: impl FnMut() -> u64,
) -> Vec<(u32, i32)> {
    let mut drops = Vec::new();
    for bag in bags {
        let gold = bag.items.iter().any(|item| item.item_id == GOLD_ITEM_ID);
        let factor = if gold {
            gap.gold
        } else {
            gap.items * boost.max(1.0)
        };
        if bag.items.is_empty() {
            continue;
        }
        let mut chance = (bag.chance_bp * factor * BASIS_POINT).round() as u64;
        while chance > 0 {
            if chance < CERTAIN && rand() % CERTAIN >= chance {
                break;
            }
            chance = chance.saturating_sub(CERTAIN);
            drops.extend(pick(bag, &mut rand));
        }
    }
    drops
}

/// One item of a bag that drops.
fn pick(bag: &NpcLootBag, rand: &mut impl FnMut() -> u64) -> Option<(u32, i32)> {
    let weight = |item: &tera_datacenter::NpcLootItem| u64::from(item.weight_bp.max(1));
    let mut pick = rand() % bag.items.iter().map(weight).sum::<u64>();
    let item = bag.items.iter().find(|item| {
        let found = pick < weight(item);
        if !found {
            pick -= weight(item);
        }
        found
    })?;
    if item.item_id == 0 || item.min_amount <= 0 || item.max_amount < item.min_amount {
        return None;
    }
    let span = (item.max_amount - item.min_amount + 1) as u64;
    Some((item.item_id, item.min_amount + (rand() % span) as i32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn bag(chance_bp: f64, items: &[(u32, i32, i32, u32)]) -> NpcLootBag {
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

    /// The roll that stands for so many basis points.
    fn roll(chance_bp: f64) -> u64 {
        (chance_bp * BASIS_POINT).round() as u64
    }

    #[test]
    fn loot_bags_roll_chance_weight_and_amount() {
        let bags = [
            bag(500.0, &[(GOLD_ITEM_ID, 100, 110, 10_000)]),
            bag(10_000.0, &[(8001, 1, 1, 3_000), (6551, 2, 4, 7_000)]),
            bag(0.0, &[(99, 1, 1, 10_000)]),
        ];
        let even = tera_assets::level_gap(20, 20);
        // Gold: a roll just below its chance drops, amount 100 + 7 % 11. Bag 2 is certain and rolls
        // no chance: weight 3_000 picks the second item, amount 2 + 5 % 3. The last never drops.
        let mut rolls = [roll(500.0) - 1, 0, 7, 3_000, 5].into_iter();
        let drops = roll_loot_bags(&bags, (even, 1.0), || rolls.next().unwrap());
        assert_eq!(drops, [(GOLD_ITEM_ID, 107), (6551, 4)]);

        // A failed chance roll consumes no further numbers and drops nothing.
        let mut rolls = [roll(500.0), 2_999, 0].into_iter();
        let drops = roll_loot_bags(&bags, (even, 1.0), || rolls.next().unwrap());
        assert_eq!(drops, [(8001, 1)]);
    }

    #[test]
    fn rare_bags_stay_rare_and_a_chance_above_one_drops_more() {
        let even = tera_assets::level_gap(20, 20);
        let drops = |chance_bp: f64, boost: f64, roll: u64| {
            let bags = [bag(chance_bp, &[(8001, 1, 1, 10_000)])];
            roll_loot_bags(&bags, (even, boost), || roll).len()
        };
        // Once in 250,000 kills.
        assert_eq!(drops(0.04, 1.0, 399), 1);
        assert_eq!(drops(0.04, 1.0, 400), 0);
        // One for certain and a second by 40%.
        assert_eq!(drops(14_000.0, 1.0, roll(3_999.0)), 2);
        assert_eq!(drops(14_000.0, 1.0, roll(4_000.0)), 1);
        assert_eq!(drops(7_000.0, 2.0, roll(3_999.0)), 2);
    }

    #[test]
    fn class_loot_goes_by_damage() {
        let choose = |fighters: &[(i32, i64)], rolls: [u64; 2]| {
            let mut rolls = rolls.into_iter();
            loot_class(fighters, || rolls.next().unwrap())
        };
        assert_eq!(choose(&[], [0, 0]), None);
        assert_eq!(choose(&[(4, 0)], [99_999, 0]), Some(4));
        // Who struck nothing does not count.
        assert_eq!(choose(&[(4, 0), (6, 9)], [99_999, 0]), Some(6));
        let party = [(1, 10), (2, 60), (3, 30), (4, 40), (5, 50), (6, 20)];
        assert_eq!(choose(&party, [800, 0]), Some(2));
        assert_eq!(choose(&party, [801, 0]), Some(5));
        assert_eq!(choose(&party, [801, 3]), Some(6));
        // The sixth is left out.
        assert_eq!(choose(&party, [801, 4]), Some(5));
    }

    #[test]
    fn a_boost_makes_items_likelier_but_not_gold() {
        let bags = [
            bag(500.0, &[(GOLD_ITEM_ID, 100, 100, 10_000)]),
            bag(500.0, &[(8001, 1, 1, 10_000)]),
        ];
        let drops = |boost: f64, item: f64| {
            let mut rolls = [roll(500.0), roll(item), 0, 0].into_iter();
            roll_loot_bags(&bags, (tera_assets::level_gap(20, 20), boost), || {
                rolls.next().unwrap()
            })
        };
        assert_eq!(drops(1.0, 500.0), []);
        assert_eq!(drops(1.2, 599.0), [(8001, 1)]);
        assert_eq!(drops(1.2, 600.0), []);
        assert_eq!(likelier(9_000, 2.0, false), 10_000);
        assert_eq!(likelier(500, 0.5, false), 500);
    }

    #[test]
    fn monsters_far_below_drop_no_gold_and_fewer_items() {
        let bags = [
            bag(10_000.0, &[(GOLD_ITEM_ID, 100, 100, 10_000)]),
            bag(10_000.0, &[(8001, 1, 1, 10_000)]),
        ];
        let drops = |levels: i32, chance: f64| {
            let gap = tera_assets::level_gap(20 + levels, 20);
            // Every roll is the same: with one item and one amount only the chance counts.
            let drops = roll_loot_bags(&bags, (gap, 1.0), || roll(chance));
            drops.into_iter().map(|(item, _)| item).collect::<Vec<_>>()
        };
        assert_eq!(drops(3, 9_999.0), [GOLD_ITEM_ID, 8001]);
        // From four levels on gold comes less often, from six on items too.
        assert_eq!(drops(4, 8_999.0), [GOLD_ITEM_ID, 8001]);
        assert_eq!(drops(4, 9_000.0), [8001]);
        assert!(drops(6, 9_000.0).is_empty());
        assert_eq!(drops(7, 1.0), [8001]);
        assert_eq!(drops(50, 4_999.0), [8001]);
        assert!(drops(50, 5_000.0).is_empty());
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
            for bag in row["bags"].as_array().into_iter().flatten() {
                assert!(lists.contains(&bag["bag"].as_u64().unwrap()), "{row}");
                assert!(bag["chanceBp"].as_f64().unwrap() > 0.0);
            }
            for bag in row["classBags"].as_array().into_iter().flatten() {
                assert!(lists.contains(&bag["bag"].as_u64().unwrap()), "{row}");
                assert!((0..13).contains(&bag["class"].as_i64().unwrap()));
                assert!(bag["chanceBp"].as_f64().unwrap() > 0.0);
            }
        }
    }
}
