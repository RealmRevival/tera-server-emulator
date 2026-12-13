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

/// Experience needed to advance from `level` (`progression/levels.tsv`).
pub fn exp_to_next(level: i32) -> Option<i64> {
    static TABLE: OnceLock<HashMap<i32, i64>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::LEVELS)
                .map(|row| (row.get(0), row.get(1)))
                .collect()
        })
        .get(&level)
        .copied()
}

/// Cumulative experience for a character at `level` with `level_exp` progress into that level.
pub fn cumulative_exp(level: i32, level_exp: i64) -> i64 {
    let clamped = level.clamp(1, max_level());
    (1..clamped)
        .filter_map(exp_to_next)
        .fold(0_i64, i64::saturating_add)
        .saturating_add(level_exp.max(0))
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
