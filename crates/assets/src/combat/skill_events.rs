// SPDX-License-Identifier: AGPL-3.0-only
//! Dungeon events that NPC skills start (`CallDungeonEvent`). The client data has none of it.

use super::landing::npc_skills;
use super::reactions::places;
use crate::table::rows;
use std::collections::HashMap;
use std::sync::OnceLock;

/// An event group of a dungeon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkillEvent {
    pub zone: i32,
    pub group: u32,
}

/// The events area `(targeting, area)` of an NPC skill (zone, template, skill) starts when it
/// takes its caster (`combat/npc/skill_events.tsv`).
pub fn npc_skill_events(skill: (u16, u32, u32), place: (u32, u32)) -> &'static [SkillEvent] {
    type Key = ((u16, u32, u32), (u32, u32));
    static TABLE: OnceLock<HashMap<Key, Vec<SkillEvent>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table = HashMap::<Key, Vec<SkillEvent>>::new();
        for row in rows(crate::tables::NPC_SKILL_EVENTS) {
            let event = row
                .text(0)
                .split_once(':')
                .and_then(|(zone, group)| {
                    Some(SkillEvent {
                        zone: zone.parse().ok()?,
                        group: group.parse().ok()?,
                    })
                })
                .unwrap_or_else(|| panic!("{}:{}: invalid event", row.name, row.line));
            let skills = npc_skills(&row, 2);
            for place in places(row.text(1)).into_iter().flatten() {
                for &skill in &skills {
                    table.entry((skill, place)).or_default().push(event);
                }
            }
        }
        table
    });
    table.get(&(skill, place)).map_or(&[], Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_starts_events_of_its_dungeon() {
        // Kalligar's shield comes from an event her 1304 starts.
        let shield = SkillEvent {
            zone: 3102,
            group: 106,
        };
        assert_eq!(npc_skill_events((3102, 1000, 1304), (0, 0)), [shield]);
        assert!(npc_skill_events((3102, 1000, 1304), (1, 0)).is_empty());
        // One area may start several.
        assert_eq!(npc_skill_events((1023, 240_011, 1104), (1, 0)).len(), 2);
    }
}
