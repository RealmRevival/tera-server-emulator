// SPDX-License-Identifier: AGPL-3.0-only

//! Fishing (`fishing/*.tsv`): what each rod may catch, where the fish are and what they give.

use std::{collections::HashMap, sync::OnceLock};

use crate::{
    area::{fence, fenced},
    table::{Row, rows},
};

/// The highest the water may lie above or below the player who casts (an emulator choice): some
/// ponds lie above one another.
const REACH: f32 = 1_000.0;

/// A fishing rod (`fishing/rods.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FishingRod {
    /// The grades of fish it catches, both included.
    pub least: u32,
    pub most: u32,
    /// Lies on the player while the rod is in use and holds what the rod does.
    pub abnormality: u32,
}

/// The rod `item` is, if it is one.
pub fn fishing_rod(item: u32) -> Option<FishingRod> {
    static TABLE: OnceLock<HashMap<u32, FishingRod>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::FISHING_RODS)
            .map(|row| {
                let rod = FishingRod {
                    least: row.get(1),
                    most: row.get(2),
                    abnormality: row.get(3),
                };
                (row.get(0), rod)
            })
            .collect()
    });
    table.get(&item).copied()
}

/// Water with fish in it (`fishing/areas.tsv`).
#[derive(Clone, Debug)]
pub struct FishingArea {
    /// Names its rows in `fishing/rewards.tsv`.
    pub reward: u32,
    /// The height of the water.
    pub floor: f32,
    fence: Vec<[f32; 2]>,
}

/// The fishing area at a place of `continent`, the nearest one if several lie above another.
pub fn fishing_area(continent: i32, [x, y, z]: [f32; 3]) -> Option<&'static FishingArea> {
    static TABLE: OnceLock<HashMap<i32, Vec<FishingArea>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<i32, Vec<_>> = HashMap::new();
        for row in rows(crate::tables::FISHING_AREAS) {
            table.entry(row.get(0)).or_default().push(FishingArea {
                reward: row.get(2),
                floor: row.get(3),
                fence: fence(&row, 4),
            });
        }
        table
    });
    let away = |area: &&FishingArea| (area.floor - z).abs();
    let near = table.get(&continent)?.iter().filter(|area| {
        let heights = (area.floor - REACH, area.floor + REACH);
        fenced(&area.fence, heights, [x, y, z])
    });
    near.min_by(|a, b| away(a).total_cmp(&away(b)))
}

/// One draw for a catch. The first that comes up decides.
#[derive(Clone, Debug, PartialEq)]
pub struct FishingDraw {
    /// What bait and rods name when they raise the chance of a draw.
    pub id: u32,
    pub chance: f64,
    /// Only who plays the minigame can have it.
    pub by_hand: bool,
    pub grades: Vec<FishingGrade>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FishingGrade {
    pub grade: u32,
    pub weight: u32,
    /// Effect the client shows with the catch.
    pub effect: i32,
    pub catches: Vec<FishingCatch>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FishingCatch {
    pub weight: u32,
    pub minigame_level: i32,
    /// Times the factor of the player's level ([`fishing_experience`]).
    pub experience: i64,
    pub script: i32,
    pub shape: i32,
    /// Everybody around hears of it.
    pub announced: bool,
    /// Items with the least and the most of each.
    pub items: Vec<(u32, u32, u32)>,
}

fn goods(row: &Row, column: usize) -> Vec<(u32, u32, u32)> {
    let one = |text: &str| {
        let (item, amount) = text.split_once(':')?;
        let (least, most) = amount.split_once('-').unwrap_or((amount, amount));
        Some((item.parse().ok()?, least.parse().ok()?, most.parse().ok()?))
    };
    let texts = row.text(column).split(',');
    texts
        .map(|text| {
            one(text).unwrap_or_else(|| panic!("{}:{}: invalid goods {text}", row.name, row.line))
        })
        .collect()
}

/// The draws for a catch in the areas of `reward`, in their order.
pub fn fishing_draws(reward: u32) -> &'static [FishingDraw] {
    static TABLE: OnceLock<HashMap<u32, Vec<FishingDraw>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<u32, Vec<FishingDraw>> = HashMap::new();
        for row in rows(crate::tables::FISHING_REWARDS) {
            let (draws, id, grade) = (table.entry(row.get(0)).or_default(), row.get(1), row.get(4));
            if draws.last().is_none_or(|draw| draw.id != id) {
                draws.push(FishingDraw {
                    id,
                    chance: row.get(2),
                    by_hand: row.text(3) == "yes",
                    grades: Vec::new(),
                });
            }
            let grades = &mut draws.last_mut().unwrap().grades;
            if grades.last().is_none_or(|last| last.grade != grade) {
                grades.push(FishingGrade {
                    grade,
                    weight: row.get(5),
                    effect: row.get(9),
                    catches: Vec::new(),
                });
            }
            grades.last_mut().unwrap().catches.push(FishingCatch {
                weight: row.get(6),
                minigame_level: row.get(7),
                experience: row.get(8),
                script: row.get(10),
                shape: row.get(11),
                announced: row.text(12) == "yes",
                items: goods(&row, 13),
            });
        }
        table
    });
    table.get(&reward).map_or(&[], Vec::as_slice)
}

/// What an abnormality adds to the chance of a draw (`fishing/chance_bonuses.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FishingBonus {
    pub draw: u32,
    /// Whether the chance is multiplied; otherwise the value is added.
    pub multiplies: bool,
    pub value: f64,
}

pub fn fishing_bonuses(abnormality: u32) -> &'static [FishingBonus] {
    static TABLE: OnceLock<HashMap<u32, Vec<FishingBonus>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<u32, Vec<_>> = HashMap::new();
        for row in rows(crate::tables::FISHING_CHANCE_BONUSES) {
            table.entry(row.get(0)).or_default().push(FishingBonus {
                draw: row.get(1),
                multiplies: row.text(2) == "multiply",
                value: row.get(3),
            });
        }
        table
    });
    table.get(&abnormality).map_or(&[], Vec::as_slice)
}

/// The shortest time in milliseconds that a minigame of each level can be won in
/// (`fishing/minigame.tsv`): how long the fish has to stay in the box.
pub fn fishing_least_games() -> &'static [u64] {
    static TABLE: OnceLock<Vec<u64>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let rows = rows(crate::tables::FISHING_MINIGAME);
        rows.map(|row| row.get(1)).collect()
    })
}

/// What the experience of a catch is multiplied by at `level` (`fishing/experience.tsv`).
pub fn fishing_experience(level: i32) -> f64 {
    static TABLE: OnceLock<HashMap<i32, f64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::FISHING_EXPERIENCE);
        rows.map(|row| (row.get(0), row.get(1))).collect()
    });
    table.get(&level).copied().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rod_and_the_water_it_is_cast_into() {
        let old = fishing_rod(206_700).unwrap();
        assert_eq!((old.least, old.most, old.abnormality), (0, 1, 70_330));
        assert_eq!(fishing_rod(206_000), None, "bait is no rod");
        // Vexatus Swamp, and beside it.
        let swamp = fishing_area(7004, [87_000.0, 65_000.0, 1_100.0]).unwrap();
        assert_eq!((swamp.reward, swamp.floor), (6101, 1010.0));
        assert!(fishing_area(7004, [80_000.0, 65_000.0, 1_100.0]).is_none());
        assert!(fishing_area(7004, [87_000.0, 65_000.0, 5_000.0]).is_none());
        assert!(fishing_area(5, [87_000.0, 65_000.0, 1_100.0]).is_none());
    }

    #[test]
    fn every_area_gives_something_for_certain() {
        let mut rewards = 0;
        for row in rows(crate::tables::FISHING_AREAS) {
            let draws = fishing_draws(row.get(2));
            // The last draw always comes up, without a minigame too.
            let last = draws.last().unwrap();
            assert!(last.chance >= 1.0 && !last.by_hand, "{}", row.line);
            for grade in draws.iter().flat_map(|draw| &draw.grades) {
                assert!(grade.weight > 0 && grade.catches.iter().any(|it| it.weight > 0));
                let levels = grade.catches.iter().map(|it| it.minigame_level);
                assert!(levels.into_iter().all(|level| (0..=11).contains(&level)));
            }
            rewards += 1;
        }
        assert_eq!(rewards, 25);
        let ordinary = &fishing_draws(6101)[4];
        assert_eq!((ordinary.id, ordinary.grades.len()), (3, 10));
        assert_eq!(
            ordinary.grades[0].catches[0].items,
            [(206_401, 1, 1), (204_051, 1, 1)]
        );
        let big = &fishing_draws(6101)[2];
        assert!(big.by_hand && big.id == 1 && big.grades[0].catches[0].announced);
    }

    #[test]
    fn bait_raises_the_chance_of_a_draw() {
        let better = FishingBonus {
            draw: 2,
            multiplies: false,
            value: 0.2,
        };
        assert_eq!(fishing_bonuses(70_272), [better]);
        assert!(fishing_bonuses(1).is_empty());
        assert_eq!(fishing_experience(70), 7_621.832);
        assert_eq!(fishing_experience(71), 0.0);
        let games = fishing_least_games();
        assert_eq!((games.len(), games[0], games[11]), (12, 2_500, 6_000));
    }
}
