// SPDX-License-Identifier: AGPL-3.0-only
//! How skill areas stagger and knock down whom they strike, and what the reactions themselves
//! do. The client data keeps the rates and the animations but not which reaction follows.

use super::landing::{npc_skills, of_class};
use crate::table::{Row, rows};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

/// Which way a struck creature turns when it is knocked down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ReactionDirection {
    /// As its reaction says: most knockdowns turn it to the attacker.
    #[default]
    Default = 0,
    /// It keeps its own facing.
    Keep = 1,
    ToAttacker = 2,
    AwayFromAttacker = 3,
    /// The attacker's facing, or the opposite one.
    AsAttacker = 4,
    AgainstAttacker = 5,
}

impl ReactionDirection {
    pub fn from_code(code: u8) -> Self {
        [
            Self::Default,
            Self::Keep,
            Self::ToAttacker,
            Self::AwayFromAttacker,
            Self::AsAttacker,
            Self::AgainstAttacker,
        ]
        .get(usize::from(code))
        .copied()
        .unwrap_or_default()
    }

    fn parse(name: &str) -> Self {
        match name {
            "normal" => Self::Keep,
            "front" => Self::ToAttacker,
            "back" => Self::AwayFromAttacker,
            "attackerDir" => Self::AsAttacker,
            "attackerReverse" => Self::AgainstAttacker,
            _ => Self::Default,
        }
    }
}

/// The reactions one skill area causes. A motion of zero is none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AreaReactions {
    /// Knockdown (2, 3) or a stagger that counts as one (1).
    pub basic_motion: u8,
    /// Stagger.
    pub mini_motion: u8,
    /// Replaces the basic motion with this chance.
    pub second: (u8, f32),
    pub grade: i32,
    pub direction: ReactionDirection,
    /// Rates that replace the common one against small, medium and large monsters.
    pub basic_by_size: [Option<f32>; 3],
    pub mini_by_size: [Option<f32>; 3],
    /// Rates between players.
    pub pvp_basic: f32,
    pub pvp_mini: f32,
    /// Points it adds to the gauge that forces a knockdown.
    pub gauge: u32,
}

/// The areas a row names: all of a skill, or `targeting/area` places.
fn places(text: &str) -> Vec<Option<(u32, u32)>> {
    if text == "*" {
        return vec![None];
    }
    text.split(',')
        .filter_map(|place| {
            let (targeting, area) = place.split_once('/')?;
            Some(Some((targeting.parse().ok()?, area.parse().ok()?)))
        })
        .collect()
}

fn by_size(row: &Row, column: usize) -> [Option<f32>; 3] {
    let mut rates = [None; 3];
    for (rate, text) in rates.iter_mut().zip(row.text(column).split(',')) {
        *rate = text.parse().ok();
    }
    rates
}

/// The reactions of area `(targeting, area)` of a player skill
/// (`combat/skills/area_reactions.tsv`); none when they are unknown.
pub fn skill_area_reactions(
    template_id: u32,
    skill_id: u32,
    place: (u32, u32),
) -> Option<AreaReactions> {
    type Key = (u32, u32, Option<(u32, u32)>);
    static TABLE: OnceLock<HashMap<Key, AreaReactions>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for row in rows(crate::tables::SKILL_AREA_REACTIONS) {
            let reactions = AreaReactions {
                basic_motion: row.get(1),
                mini_motion: row.get(2),
                second: (row.get(3), row.get(4)),
                grade: row.get(5),
                direction: ReactionDirection::parse(row.text(6)),
                basic_by_size: by_size(&row, 7),
                mini_by_size: by_size(&row, 8),
                pvp_basic: row.get(9),
                pvp_mini: row.get(10),
                gauge: 0,
            };
            for place in places(row.text(11)) {
                table.extend(
                    row.text(12)
                        .split(',')
                        .map(|skill| ((row.get(0), parse(&row, skill), place), reactions)),
                );
            }
        }
        table
    });
    of_class(template_id, |class| {
        table
            .get(&(class, skill_id, Some(place)))
            .or_else(|| table.get(&(class, skill_id, None)))
            .copied()
    })
}

fn parse(row: &Row, text: &str) -> u32 {
    text.parse()
        .unwrap_or_else(|_| panic!("{}:{}: invalid ID {text}", row.name, row.line))
}

/// The reactions of area `(targeting, area)` of an NPC skill (`combat/npc/area_reactions.tsv`);
/// an unlisted one knocks down and staggers in the ordinary way.
pub fn npc_area_reactions(
    hunting_zone_id: u16,
    template_id: u32,
    skill_id: u32,
    place: (u32, u32),
) -> AreaReactions {
    type Key = ((u16, u32, u32), Option<(u32, u32)>);
    static TABLE: OnceLock<HashMap<Key, AreaReactions>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for row in rows(crate::tables::NPC_AREA_REACTIONS) {
            let reactions = AreaReactions {
                basic_motion: row.get(0),
                mini_motion: row.get(1),
                second: (row.get(2), row.get(3)),
                grade: row.get(4),
                direction: ReactionDirection::parse(row.text(5)),
                gauge: row.get(6),
                ..Default::default()
            };
            let skills = npc_skills(&row, 8);
            for place in places(row.text(7)) {
                table.extend(skills.iter().map(|&skill| ((skill, place), reactions)));
            }
        }
        table
    });
    let skill = (hunting_zone_id, template_id, skill_id);
    table
        .get(&(skill, Some(place)))
        .or_else(|| table.get(&(skill, None)))
        .copied()
        .unwrap_or(AreaReactions {
            basic_motion: 2,
            mini_motion: 1,
            ..Default::default()
        })
}

/// How an area that reaches farther than 10,000 units, or lies around a point that far away,
/// finds its targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WideArea {
    /// Walls and hills shelter from it.
    pub needs_sight: bool,
    /// Its height counts from the ground under each target.
    pub on_ground: bool,
}

/// How the wide area `(targeting, area)` of an NPC skill (zone, template, skill) finds its
/// targets (`combat/npc/wide_areas.tsv`); an unlisted one goes through walls.
pub fn npc_wide_area(skill: (u16, u32, u32), place: (u32, u32)) -> WideArea {
    type Key = ((u16, u32, u32), (u32, u32));
    static TABLE: OnceLock<HashMap<Key, WideArea>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = HashMap::new();
        for row in rows(crate::tables::NPC_WIDE_AREAS) {
            let wide = WideArea {
                needs_sight: row.get::<u8>(0) != 0,
                on_ground: row.get::<u8>(1) != 0,
            };
            let skills = npc_skills(&row, 3);
            for place in places(row.text(2)).into_iter().flatten() {
                table.extend(skills.iter().map(|&skill| ((skill, place), wide)));
            }
        }
        table
    });
    table.get(&(skill, place)).copied().unwrap_or_default()
}

/// What a reaction does besides its animation (`combat/reactions.tsv`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReactionTraits {
    /// The creature turns to the attacker.
    pub faces_attacker: bool,
    /// Milliseconds in which no further reaction works.
    pub no_reaction: Range<u32>,
}

/// The traits of reaction `id` of players or NPCs.
pub fn reaction_traits(npc: bool, id: u32) -> ReactionTraits {
    static TABLE: OnceLock<HashMap<(bool, u32), ReactionTraits>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::new();
            for row in rows(crate::tables::REACTIONS) {
                let traits = ReactionTraits {
                    faces_attacker: row.get::<u8>(1) != 0,
                    no_reaction: row.get(2)..row.get(3),
                };
                table.extend(
                    row.text(4)
                        .split(',')
                        .map(|id| ((row.get::<u8>(0) != 0, parse(&row, id)), traits.clone())),
                );
            }
            table
        })
        .get(&(npc, id))
        .cloned()
        .unwrap_or_default()
}

/// Impact of a creature at `level`, which its balance equals (`combat/impact_by_level.tsv`).
pub fn impact_by_level(level: i32) -> f64 {
    static TABLE: OnceLock<Vec<f64>> = OnceLock::new();
    let levels = TABLE.get_or_init(|| {
        rows(crate::tables::IMPACT_BY_LEVEL)
            .map(|row| row.get(1))
            .collect()
    });
    levels[(level.max(1) as usize - 1).min(levels.len() - 1)]
}

/// What the grade of a hit adds to the chance of a stagger (`combat/reaction_grades.tsv`), by
/// how far it is above the target's level.
pub fn reaction_grade_chance(difference: i32) -> f64 {
    static TABLE: OnceLock<Vec<(i32, i32, f64)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::REACTION_GRADES)
                .map(|row| (row.get(0), row.get(1), row.get(2)))
                .collect()
        })
        .iter()
        .find(|(from, to, _)| (*from..=*to).contains(&difference))
        .map_or(0.0, |&(_, _, chance)| chance)
}

/// What GF does not say about a fixed change of HP (`Effect/HpDiff`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HpRule {
    /// The value counts points although it is as small as a share.
    pub points: bool,
    /// The targets divide a loss among themselves.
    pub split: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_name_their_reactions() {
        // The Warrior's Combo Attack: the last two swings have no second motion.
        let first = skill_area_reactions(10101, 10100, (0, 0)).unwrap();
        assert_eq!((first.basic_motion, first.second), (2, (3, 0.2)));
        let last = skill_area_reactions(10101, 10100, (4, 0)).unwrap();
        assert_eq!((last.basic_motion, last.second), (2, (0, 0.0)));
        assert_eq!(skill_area_reactions(10101, 1, (0, 0)), None);
        let ordinary = npc_area_reactions(1, 1, 1, (0, 0));
        assert_eq!((ordinary.basic_motion, ordinary.mini_motion), (2, 1));
        assert_eq!(npc_area_reactions(13, 5007, 6029, (0, 0)).basic_motion, 0);
        // The debuffs of Shandra Manaya: one follows the ground, the other goes through walls.
        let wide = |skill, place| {
            let area = npc_wide_area((1023, 885_200, skill), place);
            (area.needs_sight, area.on_ground)
        };
        assert_eq!(wide(1308, (0, 0)), (true, true));
        assert_eq!(wide(2204, (1, 0)), (false, true));
        assert_eq!(wide(2204, (0, 0)), (false, false));
        assert!(npc_wide_area((3040, 1000, 1107), (2, 1)).needs_sight);
    }

    #[test]
    fn a_knockdown_protects_some_bodies_for_a_moment() {
        let human = reaction_traits(false, 1_010_102);
        assert!(human.faces_attacker && human.no_reaction == (0..700));
        assert_eq!(reaction_traits(false, 1_010_101), Default::default());
    }

    #[test]
    fn levels_weigh_little() {
        let gap = |attacker, target| impact_by_level(attacker) / impact_by_level(target);
        assert_eq!(gap(65, 65), 1.0);
        assert!((gap(70, 65) - 1.6106).abs() < 1e-4);
        assert_eq!(impact_by_level(99), impact_by_level(70));
        assert_eq!(reaction_grade_chance(-8), -0.05);
        assert_eq!(reaction_grade_chance(3), 0.0);
        assert_eq!(reaction_grade_chance(-60), 0.0);
    }
}
