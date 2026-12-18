// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::HashMap;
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

/// `StatByLevel.expNeeded` is cumulative (verified against the historical `User::GetThisLevelExp`).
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

/// Historical gathering XP (`CollectionCommonData` `ExpTable` + `ExpLimitTable`).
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

/// Historical base kill XP. Both level and shape must still match the GF template.
/// A recorded zero is distinct from an absent reward.
pub fn monster_exp(zone: u16, template: u32, shape: u32, level: i32) -> Option<i64> {
    type Key = (u16, u32, u32, i32);
    static XP: OnceLock<HashMap<Key, i64>> = OnceLock::new();
    XP.get_or_init(|| {
        rows(crate::tables::MONSTER_EXP)
            .map(|r| ((r.get(0), r.get(1), r.get(2), r.get(3)), r.get(4)))
            .collect()
    })
    .get(&(zone, template, shape, level))
    .copied()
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

/// The target of an achievement condition GF strips (`value2`/`value3` of
/// `progression/achievement_targets.tsv`): the hunting zone and template of a kill count, the
/// item of an acquire or use count, the section of a visit check. `None` when no historical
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

/// Equipment level of `item` at `enchant` (`progression/item_levels.tsv`, the historical
/// `EquipmentItemLevelData`): its base level plus what each enchant step up to `enchant` adds.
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
