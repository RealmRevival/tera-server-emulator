// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::{Row, rows};
use std::{collections::HashMap, sync::OnceLock};

/// Failure bonus that alone makes the next attempt certain.
pub const FULL_FAILURE_BONUS: u32 = 10_000;

/// One attempt to enchant an item (`progression/enchanting.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct EnchantStep {
    /// Chance of success from 0 to 1, without the item's failure bonus.
    pub chance: f32,
    /// What a failure adds to the item's failure bonus, in 1/10,000.
    pub failure_bonus: u32,
    /// Chance that a failure costs a level.
    pub level_loss: f32,
    /// Chance that a failure damages the item.
    pub damage: f32,
    /// The enchant window does not show the chance.
    pub hide_chance: bool,
    pub price: i64,
    /// Items consumed, with their amounts.
    pub materials: Vec<(u32, u32)>,
}

/// What repairing a damaged item costs (`progression/repair.tsv`). A repair always succeeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepairCost {
    pub price: i64,
    pub materials: Vec<(u32, u32)>,
}

/// Table rows by enchant row and current level.
fn by_level<T>(table: crate::tables::Table, read: fn(&Row) -> T) -> HashMap<(i32, u32), T> {
    rows(table)
        .map(|row| ((row.get(0), row.get(1)), read(&row)))
        .collect()
}

/// The attempt that raises an item of enchant row `row` from `enchant` to the next level.
/// `None` at the highest level and where the costs and chances are not known.
pub fn enchant_step(row: i32, enchant: u32) -> Option<&'static EnchantStep> {
    static TABLE: OnceLock<HashMap<(i32, u32), EnchantStep>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            by_level(crate::tables::ENCHANTING, |row| EnchantStep {
                chance: row.get(2),
                failure_bonus: row.get(3),
                level_loss: row.get(4),
                damage: row.get(5),
                hide_chance: row.get::<u8>(6) != 0,
                price: row.get(7),
                materials: row.items(8),
            })
        })
        .get(&(row, enchant))
}

/// The cost of repairing an item of repair row `row` at `enchant`, if it is known.
pub fn repair_cost(row: i32, enchant: u32) -> Option<&'static RepairCost> {
    static TABLE: OnceLock<HashMap<(i32, u32), RepairCost>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            by_level(crate::tables::REPAIR, |row| RepairCost {
                price: row.get(2),
                materials: row.items(3),
            })
        })
        .get(&(row, enchant))
}
