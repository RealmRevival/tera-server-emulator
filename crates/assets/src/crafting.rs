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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profession {
    pub id: i32,
    pub name_id: i32,
    /// The social motion of the work.
    pub motion: u32,
    /// The most proficiency by grade, from 0 on.
    pub most_proficiency: Vec<i32>,
}

pub fn professions() -> &'static [Profession] {
    static TABLE: OnceLock<Vec<Profession>> = OnceLock::new();
    TABLE.get_or_init(|| {
        rows(crate::tables::PROFESSIONS)
            .map(|row| Profession {
                id: row.get(0),
                name_id: row.get(1),
                motion: row.get(2),
                most_proficiency: numbers(row.text(3)),
            })
            .collect()
    })
}

/// The work that gives points in a proficiency test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestPart {
    pub id: i32,
    /// For each piece of work on one of the `recipes`, up to `most` for all of them.
    pub points: i32,
    pub most: i32,
    pub recipes: Vec<i32>,
}

/// What raises a profession to `grade`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProficiencyTest {
    pub profession: i32,
    pub grade: i32,
    /// The points of all parts together that pass it.
    pub needed: i32,
    pub parts: Vec<TestPart>,
}

pub fn proficiency_tests() -> &'static [ProficiencyTest] {
    static TABLE: OnceLock<Vec<ProficiencyTest>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut tests: Vec<ProficiencyTest> = Vec::new();
        for row in rows(crate::tables::PROFICIENCY_TESTS) {
            let (profession, grade) = (row.get(0), row.get(1));
            let part = TestPart {
                id: row.get(3),
                points: row.get(4),
                most: row.get(5),
                recipes: numbers(row.text(6)),
            };
            let same =
                |test: &&mut ProficiencyTest| (test.profession, test.grade) == (profession, grade);
            if let Some(test) = tests.iter_mut().find(same) {
                test.parts.push(part);
            } else {
                tests.push(ProficiencyTest {
                    profession,
                    grade,
                    needed: row.get(2),
                    parts: vec![part],
                });
            }
        }
        tests
    })
}

fn numbers(text: &str) -> Vec<i32> {
    let numbers = text.split(',');
    numbers
        .map(|number| number.parse().expect("a number"))
        .collect()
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
