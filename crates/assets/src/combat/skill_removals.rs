// SPDX-License-Identifier: AGPL-3.0-only
//! What NPC skills take off those they reach (`AbnormalityOff`). GF does not ship it.

use super::landing::npc_skills;
use super::reactions::places;
use crate::table::rows;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Abnormalities a skill ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    /// Those of a kind, up to a level.
    Kind { kind: i32, level: i32 },
    /// One of them.
    Whole(u32),
    /// One stack of one of them, which ends with its last.
    Stack(u32),
    /// Every buff up to a level, but for stances and auras that nothing takes off
    /// (`combat/skills/uncleansable.tsv`).
    Buffs { level: i32 },
}

type Skill = (u16, u32, u32);

struct Removals {
    areas: HashMap<(Skill, (u32, u32)), Vec<Removal>>,
    skills: HashSet<Skill>,
}

fn removals() -> &'static Removals {
    static TABLE: OnceLock<Removals> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = Removals {
            areas: HashMap::new(),
            skills: HashSet::new(),
        };
        for row in rows(crate::tables::NPC_SKILL_REMOVALS) {
            let mut parts = row.text(0).split(':');
            let form = parts.next();
            let mut number = || parts.next()?.parse::<i32>().ok();
            let removal = match form {
                Some("kind") => number()
                    .zip(number())
                    .map(|(kind, level)| Removal::Kind { kind, level }),
                Some("id") => number().map(|id| Removal::Whole(id as u32)),
                Some("stack") => number().map(|id| Removal::Stack(id as u32)),
                _ => None,
            }
            .unwrap_or_else(|| panic!("{}:{}: invalid removal", row.name, row.line));
            let skills = npc_skills(&row, 2);
            for place in places(row.text(1)).into_iter().flatten() {
                for &skill in &skills {
                    table.areas.entry((skill, place)).or_default().push(removal);
                }
            }
            table.skills.extend(skills);
        }
        table
    })
}

/// What area `(targeting, area)` of an NPC skill (zone, template, skill) takes off whom it
/// reaches, before it gives anything (`combat/npc/skill_removals.tsv`).
pub fn npc_skill_removals(skill: Skill, place: (u32, u32)) -> &'static [Removal] {
    removals()
        .areas
        .get(&(skill, place))
        .map_or(&[], Vec::as_slice)
}

/// Whether any area of the NPC skill takes something off.
pub fn npc_skill_removes(skill: Skill) -> bool {
    removals().skills.contains(&skill)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_takes_the_mark_off_that_called_for_it() {
        // Valona kills everybody beside her once per mark.
        let mark = Removal::Kind {
            kind: 45_615,
            level: 99,
        };
        assert_eq!(npc_skill_removals((756, 1003, 3103), (1, 0)), [mark]);
        assert!(npc_skill_removals((756, 1003, 3103), (0, 0)).is_empty());
        assert!(npc_skill_removes((756, 1003, 3103)));
        assert!(!npc_skill_removes((756, 1003, 3104)));
        // One helper takes a stack off a counter of its boss.
        let stack = Removal::Stack(47_700_600);
        assert_eq!(npc_skill_removals((427, 42_720, 2102), (0, 0)), [stack]);
    }
}
