// SPDX-License-Identifier: AGPL-3.0-only
//! What an area of an NPC skill asks of the creatures it reaches (`TargetCondition`). The client
//! data has none of it.

use super::landing::npc_skills;
use super::reactions::places;
use crate::table::{Row, rows};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// The conditions of one area; an empty list asks for nothing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TargetCondition {
    /// The target is one of these.
    pub targets: Vec<NamedTarget>,
    /// It carries an abnormality of one of these kinds, or one of these IDs.
    pub kinds: Vec<i32>,
    pub ids: Vec<u32>,
    /// It carries none of these.
    pub not_kinds: Vec<i32>,
    pub not_ids: Vec<u32>,
    /// `kinds` and `ids` count when the area looks for targets. Otherwise it takes a target
    /// without them, which no later area of the same targeting strikes, and does nothing to it.
    pub early: bool,
    /// The target is in a stagger.
    pub staggered: bool,
}

/// A creature a condition names; without a zone and a template players are meant too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NamedTarget {
    /// A few rows hold a number no zone has, as authored: they mean nobody.
    pub zone: Option<u32>,
    pub template: Option<u32>,
    /// Its HP over its maximum HP.
    pub health: (f32, f32),
}

/// `zone:template`, either of which may be `*`, with `<` or `>` and a share of the HP.
fn named(row: &Row, text: &str) -> NamedTarget {
    let invalid = || -> ! { panic!("{}:{}: invalid target {text}", row.name, row.line) };
    let (who, health) = match text.split_once(['<', '>']) {
        Some((who, share)) => {
            let share = share.parse().unwrap_or_else(|_| invalid());
            let below = text.contains('<');
            (who, if below { (0.0, share) } else { (share, 1.0) })
        }
        None => (text, (0.0, 1.0)),
    };
    let Some((zone, template)) = who.split_once(':') else {
        invalid()
    };
    NamedTarget {
        zone: (zone != "*").then(|| zone.parse().unwrap_or_else(|_| invalid())),
        template: (template != "*").then(|| template.parse().unwrap_or_else(|_| invalid())),
        health,
    }
}

fn numbers<T: std::str::FromStr>(row: &Row, column: usize) -> Vec<T> {
    let text = row.text(column);
    text.split(',')
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.parse()
                .unwrap_or_else(|_| panic!("{}:{}: invalid list {text}", row.name, row.line))
        })
        .collect()
}

type Skill = (u16, u32, u32);

#[derive(Default)]
struct Conditions {
    areas: HashMap<(Skill, (u32, u32)), &'static TargetCondition>,
    skills: HashSet<Skill>,
}

fn conditions() -> &'static Conditions {
    static ROWS: OnceLock<Vec<TargetCondition>> = OnceLock::new();
    static TABLE: OnceLock<Conditions> = OnceLock::new();
    TABLE.get_or_init(|| {
        let conditions = ROWS.get_or_init(|| {
            rows(crate::tables::NPC_TARGET_CONDITIONS)
                .map(|row| TargetCondition {
                    targets: row
                        .text(0)
                        .split(',')
                        .filter(|part| !part.is_empty())
                        .map(|part| named(&row, part))
                        .collect(),
                    kinds: numbers(&row, 1),
                    ids: numbers(&row, 2),
                    not_kinds: numbers(&row, 3),
                    not_ids: numbers(&row, 4),
                    early: row.get::<u8>(5) != 0,
                    staggered: row.get::<u8>(6) != 0,
                })
                .collect()
        });
        let mut table = Conditions::default();
        for (row, condition) in rows(crate::tables::NPC_TARGET_CONDITIONS).zip(conditions) {
            let skills = npc_skills(&row, 8);
            for place in places(row.text(7)).into_iter().flatten() {
                table
                    .areas
                    .extend(skills.iter().map(|&skill| ((skill, place), condition)));
            }
            table.skills.extend(skills);
        }
        table
    })
}

/// What area `(targeting, area)` of an NPC skill (zone, template, skill) asks of its targets
/// (`combat/npc/target_conditions.tsv`).
pub fn npc_target_condition(
    skill: (u16, u32, u32),
    place: (u32, u32),
) -> Option<&'static TargetCondition> {
    conditions().areas.get(&(skill, place)).copied()
}

/// Whether any area of the NPC skill has such a condition.
pub fn npc_skill_has_conditions(skill: (u16, u32, u32)) -> bool {
    conditions().skills.contains(&skill)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_name_whom_they_strike() {
        // Nightmare Verno's 1208 kills one of his helpers, not the players.
        let verno = npc_target_condition((467, 46_704, 1208), (2, 0)).unwrap();
        let named: Vec<_> = verno.targets.iter().map(|t| (t.zone, t.template)).collect();
        assert_eq!(named, [(Some(467), Some(46_756))]);
        // Each tier of Antaroth's 1309 needs its own abnormality.
        let tier = |place| &npc_target_condition((3017, 3000, 1309), place).unwrap().ids;
        assert_eq!(
            (&tier((0, 0))[..], &tier((4, 0))[..]),
            (&[30_173_007][..], &[30_173_011][..])
        );
        assert_eq!(npc_target_condition((3017, 3000, 1309), (5, 0)), None);
        // What this one gives its own side needs one mark and spares another.
        let own = npc_target_condition((782, 1031, 1348), (1, 0)).unwrap();
        assert_eq!(
            (&own.kinds[..], &own.not_kinds[..]),
            (&[48_168][..], &[48_167][..])
        );
        assert!(own.early);
        assert!(npc_skill_has_conditions((3017, 3000, 1309)));
        assert!(!npc_skill_has_conditions((3017, 3000, 1)));
        let hurt = conditions().areas.values().flat_map(|c| &c.targets);
        assert!(hurt.filter(|t| t.health != (0.0, 1.0)).count() > 0);
    }
}
