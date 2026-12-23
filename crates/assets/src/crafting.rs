// SPDX-License-Identifier: AGPL-3.0-only
//! Crafting values the recipes of the client do not have (`crafting/*.tsv`).

use crate::table::rows;
use std::{collections::HashMap, sync::OnceLock};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CraftResult {
    /// How often the work turns out exceptionally well.
    pub critical_chance: f64,
    pub exp: i64,
}

/// What a recipe gives beside its goods; nothing where that is not known.
pub fn craft_result(recipe: i32) -> CraftResult {
    static TABLE: OnceLock<HashMap<i32, CraftResult>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::CRAFT_RESULTS)
            .map(|row| {
                let result = CraftResult {
                    critical_chance: row.get(1),
                    exp: row.get(2),
                };
                (row.get(0), result)
            })
            .collect()
    });
    table.get(&recipe).copied().unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profession {
    pub id: i32,
    pub name_id: i32,
    /// The social motion of the work.
    pub motion: u32,
    /// The most proficiency before the first proficiency test.
    pub most_proficiency: i32,
}

pub fn professions() -> &'static [Profession] {
    static TABLE: OnceLock<Vec<Profession>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::PROFESSIONS)
            .map(|row| Profession {
                id: row.get(0),
                name_id: row.get(1),
                motion: row.get(2),
                most_proficiency: row.get(3),
            })
            .collect()
    })
}

/// The additives of `profession`, and how much more often work turns out exceptionally well with
/// each.
pub fn additives(profession: i32) -> impl Iterator<Item = (u32, f64)> {
    static TABLE: OnceLock<Vec<(i32, u32, f64)>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::CRAFT_ADDITIVES)
            .map(|row| (row.get(1), row.get(0), row.get(2)))
            .collect()
    });
    let own = table.iter().filter(move |(of, ..)| *of == profession);
    own.map(|&(_, item, chance)| (item, chance))
}

/// What the additive `item` adds for `profession`; `None` when it is none for this profession.
pub fn additive_chance(item: u32, profession: i32) -> Option<f64> {
    additives(profession)
        .find(|&(additive, _)| additive == item)
        .map(|(_, chance)| chance)
}
