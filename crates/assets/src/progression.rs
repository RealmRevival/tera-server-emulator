// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
/// Maximum HP and MP by class and level (`progression/class_levels.tsv`).
pub fn class_vitals(class: i32, level: i32) -> Option<(i64, i32)> {
    static TABLE: OnceLock<HashMap<(i32, i32), (i64, i32)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::CLASS_LEVELS)
            .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
            .collect()
    });
    table.get(&(class, level)).copied()
}

/// Where and at which level a new character begins, for the classes that do not begin at level 1
/// on Stepstone Isle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Creation {
    pub level: i32,
    pub zone: i32,
    pub xyz: [f32; 3],
    pub heading: i16,
}

/// The beginning of `class` (`progression/creation.tsv`).
pub fn creation(class: i32) -> Option<Creation> {
    static TABLE: OnceLock<HashMap<i32, Creation>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::CREATION)
                .map(|row| {
                    let degrees: f32 = row.get(6);
                    let creation = Creation {
                        level: row.get(1),
                        zone: row.get(2),
                        xyz: [row.get(3), row.get(4), row.get(5)],
                        heading: (degrees * 65_536.0 / 360.0) as i32 as i16,
                    };
                    (row.get(0), creation)
                })
                .collect()
        })
        .get(&class)
        .copied()
}

/// Something a new character has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartingItem {
    /// The equipment slot it is worn in; 0 for the bag.
    pub worn_slot: u32,
    pub item: u32,
    pub amount: u32,
}

/// What a new character of `class` has (`progression/starting_kit.tsv`).
pub fn starting_kit(class: i32) -> &'static [StartingItem] {
    static TABLE: OnceLock<HashMap<i32, Vec<StartingItem>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<StartingItem>> = HashMap::new();
            for row in rows(crate::tables::STARTING_KIT) {
                table.entry(row.get(0)).or_default().push(StartingItem {
                    worn_slot: row.get(1),
                    item: row.get(2),
                    amount: row.get(3),
                });
            }
            table
        })
        .get(&class)
        .map_or(&[], Vec::as_slice)
}

/// Whether characters of some class begin with `item`.
pub fn is_starting_item(item: u32) -> bool {
    (0..13).any(|class| starting_kit(class).iter().any(|own| own.item == item))
}

/// Whether combining uses up the start item `item` beside the materials, for those that differ
/// from the rule of their kind (`progression/combining_starts.tsv`).
pub fn combining_uses_start(item: u32) -> Option<bool> {
    static TABLE: OnceLock<HashMap<u32, bool>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let rows = rows(crate::tables::COMBINING_STARTS);
            rows.map(|row| (row.get(0), row.get::<u8>(1) != 0))
                .collect()
        })
        .get(&item)
        .copied()
}

fn etchings() -> &'static HashMap<u32, Vec<i32>> {
    static TABLE: OnceLock<HashMap<u32, Vec<i32>>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for row in rows(crate::tables::ETCHINGS) {
            let numbers = |column| row.text(column).split(',').map(|id| id.parse());
            let effects: Vec<i32> = numbers(0).map(Result::unwrap).collect();
            assert!(effects.len() <= ETCHING_EFFECTS);
            table.extend(numbers(1).map(|item| (item.unwrap() as u32, effects.clone())));
        }
        table
    })
}

/// The passivities that the etching `item` gives the gear it is put on, at most
/// [`ETCHING_EFFECTS`] (`progression/etchings.tsv`). Empty for etchings nothing is known about.
pub fn etching_passivities(item: u32) -> &'static [i32] {
    etchings().get(&item).map_or(&[], Vec::as_slice)
}

/// The passivities of all etchings, some of them several times.
pub fn etching_effects() -> impl Iterator<Item = i32> {
    etchings().values().flatten().copied()
}

/// Effects of an etching that the client can show.
pub const ETCHING_EFFECTS: usize = 4;

/// `StatByLevel.expNeeded` is cumulative.
/// Index zero is the starting XP at level one.
fn xp_thresholds() -> &'static [i64] {
    static TABLE: OnceLock<Vec<i64>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut totals = vec![0];
        for row in rows(crate::tables::LEVELS) {
            let level = row.get::<usize>(0);
            let threshold = row.get::<i64>(1);
            assert_eq!(level, totals.len(), "nonconsecutive XP level {level}");
            assert!(
                threshold > totals[level - 1],
                "invalid XP threshold at level {level}"
            );
            totals.push(threshold);
        }
        totals
    })
}

/// Size of this level's XP bar (`totals[level] - totals[level - 1]`). The capped level has no next.
pub fn exp_to_next(level: i32) -> Option<i64> {
    if !(1..max_level()).contains(&level) {
        return None;
    }
    let totals = xp_thresholds();
    let i = level as usize;
    Some(totals[i] - totals[i - 1])
}

/// How much experience waits at most for a rested character of some level, and the share of it that
/// half an hour gives.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RestRule {
    pub most: i64,
    pub share: f64,
}

/// The rule for `level` (`progression/rest.tsv`).
pub fn rest_rule(level: i32) -> RestRule {
    static TABLE: OnceLock<HashMap<i32, RestRule>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rule = |row: crate::table::Row| {
            let (most, share) = (row.get(1), row.get(2));
            (row.get(0), RestRule { most, share })
        };
        rows(crate::tables::REST).map(rule).collect()
    });
    table.get(&level).copied().unwrap_or_default()
}

/// Whether characters that leave the game in this section of the world map (world, guard,
/// section) rest there (`area/rest_places.tsv`).
pub fn is_rest_place(section: (i32, i32, i32)) -> bool {
    static TABLE: OnceLock<HashSet<(i32, i32, i32)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::REST_PLACES);
        rows.map(|row| (row.get(0), row.get(1), row.get(2)))
            .collect()
    });
    table.contains(&section)
}

/// Cumulative experience for a character at `level` with `level_exp` progress into that level.
pub fn cumulative_exp(level: i32, level_exp: i64) -> i64 {
    let clamped = level.clamp(1, max_level());
    xp_thresholds()[(clamped - 1) as usize].saturating_add(level_exp.max(0))
}

/// Highest level in `progression/levels.tsv`.
pub fn max_level() -> i32 {
    static MAX: OnceLock<i32> = OnceLock::new();
    *MAX.get_or_init(|| {
        rows(crate::tables::LEVELS)
            .map(|row| row.get::<i32>(0))
            .max()
            .unwrap_or(1)
    })
}

/// Skill polishing experience: the total each level needs, from level 0, and the points it gives.
fn polishing_levels() -> &'static [(i64, i32)] {
    static TABLE: OnceLock<Vec<(i64, i32)>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut levels: Vec<(i64, i32)> = Vec::new();
        for row in rows(crate::tables::SKILL_POLISHING_EXP) {
            let (level, exp) = (row.get::<usize>(0), row.get(1));
            assert_eq!(level, levels.len(), "nonconsecutive polishing level");
            assert!(
                levels.last().is_none_or(|&(previous, _)| previous < exp),
                "invalid polishing experience at level {level}"
            );
            levels.push((exp, row.get(2)));
        }
        levels
    })
}

/// Where a total of skill polishing experience stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolishingProgress {
    pub level: i32,
    /// The total, no more than the last level holds.
    pub exp: i64,
    /// Points earned so far.
    pub points: i32,
    /// Totals where this level begins and ends.
    pub from: i64,
    pub to: i64,
}

/// The skill polishing level, points and thresholds of a total of `exp`.
pub fn skill_polishing_progress(exp: i64) -> PolishingProgress {
    let levels = polishing_levels();
    let last = levels.len() - 1;
    let exp = exp.clamp(0, levels[last].0);
    let level = levels[..last]
        .iter()
        .take_while(|&&(needed, _)| needed <= exp)
        .count();
    PolishingProgress {
        level: level as i32,
        exp,
        points: levels[1..=level].iter().map(|&(_, points)| points).sum(),
        from: level.checked_sub(1).map_or(0, |below| levels[below].0),
        to: levels[level].0,
    }
}

/// How often the token `item` changes gear, and whether bound gear stays bound
/// (`progression/gear_conversions.tsv`).
pub fn conversion_rule(item: u32) -> Option<(f64, bool)> {
    static TABLE: OnceLock<HashMap<u32, (f64, bool)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::GEAR_CONVERSIONS)
            .map(|row| (row.get(0), (row.get(1), row.text(2) == "yes")))
            .collect()
    });
    table.get(&item).copied()
}

/// How a heroic piece of gear becomes a mythic one (`progression/mythic_crafts.tsv`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MythicCraft {
    pub result_id: u32,
    /// The item that goes into the second place of the window.
    pub core_id: u32,
    pub price: i64,
    /// Items consumed besides, with their amounts.
    pub materials: Vec<(u32, u32)>,
}

/// The recipe that makes a mythic piece of `item`, if there is one.
pub fn mythic_craft(item: u32) -> Option<&'static MythicCraft> {
    static TABLE: OnceLock<HashMap<u32, MythicCraft>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let recipe = |row: crate::table::Row| MythicCraft {
            result_id: row.get(1),
            core_id: row.get(2),
            price: row.get(3),
            materials: row.items(4),
        };
        let rows = rows(crate::tables::MYTHIC_CRAFTS);
        rows.map(|row| (row.get(0), recipe(row))).collect()
    });
    table.get(&item)
}

/// What the refiner `item` makes: the chance of each yield with its least and most
/// (`progression/refiner_yields.tsv`), from the usual one to the rare ones.
pub fn refiner_yields(item: u32) -> &'static [(f64, u32, u32)] {
    type Yields = HashMap<u32, Vec<(f64, u32, u32)>>;
    static TABLE: OnceLock<Yields> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = Yields::new();
        for row in rows(crate::tables::REFINER_YIELDS) {
            let one = (row.get(1), row.get(2), row.get(3));
            table.entry(row.get(0)).or_default().push(one);
        }
        table
    });
    table.get(&item).map_or(&[], Vec::as_slice)
}

type GearPrices = HashMap<(String, i32), i64>;

fn gear_prices(table: crate::tables::Table) -> GearPrices {
    let price = |row: crate::table::Row| ((row.get(0), row.get(1)), row.get(2));
    rows(table).map(price).collect()
}

/// The money that opens the second option set of gear for this part of the body, by its rank
/// (`progression/second_set_prices.tsv`).
pub fn second_set_price(part: &str, rank: i32) -> Option<i64> {
    static TABLE: OnceLock<GearPrices> = OnceLock::new();
    let table = TABLE.get_or_init(|| gear_prices(crate::tables::SECOND_SET_PRICES));
    table.get(&(part.to_owned(), rank)).copied()
}

/// The money for giving lines to gear of this part and rank (`progression/merging_prices.tsv`).
pub fn merging_price(part: &str, rank: i32) -> Option<i64> {
    static TABLE: OnceLock<GearPrices> = OnceLock::new();
    let table = TABLE.get_or_init(|| gear_prices(crate::tables::MERGING_PRICES));
    table.get(&(part.to_owned(), rank)).copied()
}

/// How a fusion of card fragments turns out (`progression/card_fusion.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardOdds {
    /// How often it gives fragments of the next rank.
    pub chance: f64,
    /// How many of them.
    pub amount: u32,
    /// How often a success is a jackpot, and what that gives.
    pub jackpot_chance: f64,
    pub jackpot_amount: u32,
    /// How often a success of a season is one of its favoured cards.
    pub favoured: f64,
}

pub fn card_odds(fusion: i32) -> Option<&'static CardOdds> {
    static TABLE: OnceLock<HashMap<i32, CardOdds>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::CARD_FUSION)
            .map(|row| {
                let odds = CardOdds {
                    chance: row.get(1),
                    amount: row.get(2),
                    jackpot_chance: row.get(3),
                    jackpot_amount: row.get(4),
                    favoured: row.get(5),
                };
                (row.get(0), odds)
            })
            .collect()
    });
    table.get(&fusion)
}

/// What an item does to enhancement points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EpItem {
    /// Clears the page of perks in use.
    ClearPage,
    /// Points for good.
    Points(i32),
    Exp(i64),
    /// Makes the limit of the day fresh again.
    DailyLimit,
}

/// What `item` does to enhancement points (`progression/ep_items.tsv`).
pub fn ep_item(item: u32) -> Option<EpItem> {
    static TABLE: OnceLock<HashMap<u32, EpItem>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::EP_ITEMS)
            .map(|row| {
                let does = match row.get::<String>(1).as_str() {
                    "clear_page" => EpItem::ClearPage,
                    "points" => EpItem::Points(row.get(2)),
                    "exp" => EpItem::Exp(row.get(2)),
                    "daily_limit" => EpItem::DailyLimit,
                    other => panic!("unknown use of an EP item {other}"),
                };
                (row.get(0), does)
            })
            .collect()
    });
    table.get(&item).copied()
}

/// The attack of `class` of which EP perks add a share to a skill (`progression/ep_attack.tsv`).
pub fn ep_attack(class: i32) -> f64 {
    static TABLE: OnceLock<HashMap<i32, f64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::EP_ATTACK)
            .map(|row| (row.get(0), row.get(1)))
            .collect()
    });
    table.get(&class).copied().unwrap_or(0.0)
}

/// EP experience of a day at EP `level` (`progression/ep_daily_limits.tsv`); 0 when unknown.
pub fn ep_daily_limit(level: i32) -> i64 {
    static TABLE: OnceLock<HashMap<i32, i64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::EP_DAILY_LIMITS)
            .map(|row| (row.get(0), row.get(1)))
            .collect()
    });
    table.get(&level).copied().unwrap_or(0)
}

/// EP experience of a monster that does not follow the rule for its size
/// (`progression/ep_monsters.tsv`).
pub fn ep_monster(hunting_zone: u32, template: u32) -> Option<i64> {
    static TABLE: OnceLock<HashMap<(u32, u32), i64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::EP_MONSTERS)
            .map(|row| ((row.get(0), row.get(1)), row.get(2)))
            .collect()
    });
    table.get(&(hunting_zone, template)).copied()
}

/// The share of an EP level that enchanting gear of `rank` to `enchant` gives
/// (`progression/ep_enchant.tsv`).
pub fn ep_enchant(rank: i32, enchant: u32) -> Option<f64> {
    rows(crate::tables::EP_ENCHANT)
        .find(|row| (row.get::<i32>(0), row.get::<u32>(1)) == (rank, enchant))
        .map(|row| row.get(2))
}

/// How an item gives skill polishing experience.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolishingSource {
    /// Used from the bag.
    Use,
    /// On pickup; the item never reaches the bag.
    Pickup,
    /// On pickup, for the party.
    Party,
}

/// An item that gives skill polishing experience.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolishingExpItem {
    pub exp: i64,
    pub source: PolishingSource,
    /// Character level it needs.
    pub level: i32,
}

impl PolishingExpItem {
    /// The experience of `amount` such items.
    pub fn of(&self, amount: i32) -> i64 {
        self.exp.saturating_mul(i64::from(amount.max(0)))
    }
}

/// The skill polishing experience `item` gives (`progression/skill_polishing_items.tsv`).
pub fn skill_polishing_item(item: u32) -> Option<PolishingExpItem> {
    static TABLE: OnceLock<HashMap<u32, PolishingExpItem>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SKILL_POLISHING_ITEMS)
                .map(|row| {
                    let source = match row.text(2) {
                        "use" => PolishingSource::Use,
                        "pickup" => PolishingSource::Pickup,
                        "party" => PolishingSource::Party,
                        other => panic!("unknown polishing experience source {other}"),
                    };
                    let item = PolishingExpItem {
                        exp: row.get(1),
                        source,
                        level: row.get(3),
                    };
                    (row.get(0), item)
                })
                .collect()
        })
        .get(&item)
        .copied()
}

/// Gathering XP (`CollectionCommonData` `ExpTable` + `ExpLimitTable`).
/// Grade 1 collections (such as Stepstone quest plants) cap at user level 1 (`196` XP);
/// grade 2+ collections scale with user level up to 70.
pub fn collection_exp(grade: i32, user_level: i32) -> i64 {
    const EXP_TABLE: [i64; 70] = [
        196, 245, 306, 383, 478, 598, 747, 934, 1168, 1460, 1825, 2281, 2851, 3564, 4455, 5569,
        6962, 8702, 10007, 11008, 11558, 12136, 12743, 13380, 14049, 14752, 15489, 16264, 17077,
        17931, 18828, 19769, 20757, 21795, 22885, 24029, 25231, 26492, 27817, 29208, 30668, 32202,
        33812, 35502, 37277, 39141, 41098, 43153, 45311, 47576, 49955, 52453, 55076, 57829, 60721,
        63757, 66945, 70292, 73806, 77497, 81372, 85440, 89712, 94198, 128580, 135009, 141760,
        148847, 156290, 164104,
    ];
    let max_level = match grade {
        1 => 1,
        _ => EXP_TABLE.len() as i32,
    };
    let effective = user_level.clamp(1, max_level) as usize;
    EXP_TABLE[effective - 1]
}

/// Base kill XP of a monster, which has to look as it did when its value was recorded. GF moved
/// some of them, bosses above all, to another level: they keep the value of the nearest one.
/// A recorded zero is distinct from an absent reward.
pub fn monster_exp(zone: u16, template: u32, shape: u32, level: i32) -> Option<i64> {
    type Key = (u16, u32, u32);
    static XP: OnceLock<HashMap<Key, Vec<(i32, i64)>>> = OnceLock::new();
    let table = XP.get_or_init(|| {
        let mut table = HashMap::<Key, Vec<_>>::new();
        for r in rows(crate::tables::MONSTER_EXP) {
            let key = (r.get(0), r.get(1), r.get(2));
            table.entry(key).or_default().push((r.get(3), r.get(4)));
        }
        table
    });
    let recorded = table.get(&(zone, template, shape))?.iter();
    let nearest = recorded.min_by_key(|(at, _)| (at - level).abs());
    nearest.map(|&(_, exp)| exp)
}

/// What a monster still gives somebody of a higher level, as shares of the whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelGap {
    pub exp: f64,
    /// On the chance of each bag with gold, and of each one with items.
    pub gold: f64,
    pub items: f64,
}

/// The row of a table by level gap, which begins at one level. Wider gaps count as the last one.
fn at_gap<T: Copy>(table: &[T], gap: i32) -> Option<T> {
    let row = usize::try_from(gap).ok()?.checked_sub(1)?;
    table.get(row).or(table.last()).copied()
}

/// What a monster of `monster` level gives at `player` level (`progression/exp_level_gap.tsv`):
/// everything unless it is lower.
pub fn level_gap(player: i32, monster: i32) -> LevelGap {
    static TABLE: OnceLock<Vec<LevelGap>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::EXP_LEVEL_GAP)
            .enumerate()
            .map(|(index, row)| {
                assert_eq!(row.get::<usize>(0), index + 1, "nonconsecutive level gap");
                let left = |column| 1.0 - row.get::<f64>(column);
                LevelGap {
                    exp: left(1),
                    gold: left(2),
                    items: left(3),
                }
            })
            .collect()
    });
    at_gap(table, player - monster).unwrap_or(LevelGap {
        exp: 1.0,
        gold: 1.0,
        items: 1.0,
    })
}

/// The share of its experience a party member of level `own` keeps beside one of level `highest`
/// (`progression/party_level_gap.tsv`).
pub fn party_level_gap(highest: i32, own: i32) -> f64 {
    static TABLE: OnceLock<Vec<f64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::PARTY_LEVEL_GAP)
            .enumerate()
            .map(|(index, row)| {
                assert_eq!(row.get::<usize>(0), index + 1, "nonconsecutive level gap");
                1.0 - row.get::<f64>(1)
            })
            .collect()
    });
    at_gap(table, highest - own).unwrap_or(1.0)
}

/// What each of `members` who share a kill gets on top of its part, as a share of that part
/// (`progression/party_exp_bonus.tsv`).
pub fn party_exp_bonus(members: usize) -> f64 {
    static TABLE: OnceLock<HashMap<usize, f64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::PARTY_EXP_BONUS);
        rows.map(|row| (row.get(0), row.get(1))).collect()
    });
    table.get(&members).copied().unwrap_or(0.0)
}

/// Whether an achievement is accomplished by any one of its conditions
/// (`progression/achievement_any_condition.tsv`); all of them are needed otherwise.
pub fn achievement_any_condition(id: i32) -> bool {
    static TABLE: OnceLock<std::collections::HashSet<i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ACHIEVEMENT_ANY_CONDITION)
                .map(|row| row.get(0))
                .collect()
        })
        .contains(&id)
}

/// The target of an achievement condition (`progression/achievement_targets.tsv`):
/// the hunting zone and template of a kill count, the
/// item of an acquire or use count, the section of a visit check. `None` when no
/// row names it.
pub fn achievement_target(achievement: i32, condition: i32, template: i32) -> Option<(i64, i64)> {
    type Targets = HashMap<(i32, i32, i32), (i64, i64)>;
    static TABLE: OnceLock<Targets> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ACHIEVEMENT_TARGETS)
                .map(|row| {
                    (
                        (row.get(0), row.get(1), row.get(2)),
                        (row.get(3), row.get(4)),
                    )
                })
                .collect()
        })
        .get(&(achievement, condition, template))
        .copied()
}

struct ItemLevel {
    base: f32,
    per_enchant: f32,
    steps: Vec<(i32, f32)>,
}

/// Equipment level of `item` at `enchant` (`progression/item_levels.tsv`):
/// its base level plus what each enchant step up to `enchant` adds.
/// `None` for items the table does not list.
pub fn equipment_item_level(item: u32, enchant: i32) -> Option<f32> {
    static TABLE: OnceLock<HashMap<u32, ItemLevel>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::ITEM_LEVELS)
            .map(|row| {
                let steps = match row.text(3) {
                    "-" => Vec::new(),
                    text => text
                        .split(',')
                        .map(|step| {
                            let (step, value) = step.split_once(':').unwrap_or_else(|| {
                                panic!("{}:{}: invalid enchant step", row.name, row.line)
                            });
                            (
                                step.parse().expect("enchant step"),
                                value.parse().expect("enchant step value"),
                            )
                        })
                        .collect(),
                };
                let level = ItemLevel {
                    base: row.get(1),
                    per_enchant: row.get(2),
                    steps,
                };
                (row.get(0), level)
            })
            .collect()
    });
    let level = table.get(&item)?;
    let added: f32 = (1..=enchant.max(0))
        .map(|step| {
            level
                .steps
                .iter()
                .find(|(at, _)| *at == step)
                .map_or(level.per_enchant, |(_, value)| *value)
        })
        .sum();
    Some(level.base + added)
}

#[cfg(test)]
mod polishing_tests {
    use super::*;

    #[test]
    fn polishing_experience_gives_a_point_per_level() {
        let at = |exp| {
            let progress = skill_polishing_progress(exp);
            (progress.level, progress.points, progress.from, progress.to)
        };
        assert_eq!(at(0), (0, 0, 0, 1));
        // The first experience is the first level.
        assert_eq!(at(1), (1, 1, 1, 106_662));
        assert_eq!(at(106_661), (1, 1, 1, 106_662));
        assert_eq!(at(106_662), (2, 2, 106_662, 213_734));
        let last = skill_polishing_progress(i64::MAX);
        assert_eq!((last.level, last.points), (180, 180));
        assert_eq!((last.exp, last.to), (24_362_201, 24_362_201));
        assert_eq!(skill_polishing_progress(24_362_200).level, 180);
    }

    #[test]
    fn polishing_items_match_their_client_texts() {
        let item = |id| skill_polishing_item(id).unwrap();
        assert_eq!(item(92132).source, PolishingSource::Use);
        assert_eq!((item(92132).exp, item(92132).level), (1_000, 65));
        assert_eq!(item(209_601).source, PolishingSource::Pickup);
        assert_eq!(item(209_721).source, PolishingSource::Party);
        assert_eq!(skill_polishing_item(1), None);
    }
}
