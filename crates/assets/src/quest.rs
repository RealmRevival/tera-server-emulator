// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::{Row, rows};
use std::collections::HashMap;
use std::sync::OnceLock;
/// Chance in percent that a kill of the NPC grants the item of a hunt-and-deliver objective
/// (`quest/hunt_credit.tsv`); every kill counts when the table has no row.
pub fn hunt_credit_percent(
    quest_id: i32,
    task_id: i32,
    objective: i32,
    hunting_zone_id: u16,
    template_id: u32,
) -> u32 {
    type Key = (i32, i32, i32, u16, u32);
    static TABLE: OnceLock<HashMap<Key, u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::HUNT_CREDIT)
                .map(|row| {
                    (
                        (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4)),
                        row.get(5),
                    )
                })
                .collect()
        })
        .get(&(quest_id, task_id, objective, hunting_zone_id, template_id))
        .copied()
        .unwrap_or(100)
}

/// How a collection node is gathered (`quest/collections.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectionTiming {
    /// Time a pick takes, before tools and bonuses.
    pub gather_ms: u32,
    /// Time until a gathered node returns.
    pub respawn_ms: u32,
}

/// Timing of the collection template; unlisted ones use the default row `0`.
pub fn collection_timing(template_id: i32) -> CollectionTiming {
    static TABLE: OnceLock<HashMap<i32, CollectionTiming>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::COLLECTIONS)
            .map(|row| {
                (
                    row.get(0),
                    CollectionTiming {
                        gather_ms: row.get(1),
                        respawn_ms: row.get(2),
                    },
                )
            })
            .collect()
    });
    *table.get(&template_id).unwrap_or_else(|| &table[&0])
}

pub struct QuestBranchOption {
    pub automatic: bool,
    pub next_task: i32,
    pub percent: u32,
    pub label_id: i32,
}

/// Authored branch choices keyed by quest, task and contact NPC.
pub fn quest_branches(
    quest: i32,
    task: i32,
    hunting_zone: u16,
    template: u32,
) -> &'static [QuestBranchOption] {
    type Key = (i32, i32, u16, u32);
    static TABLE: OnceLock<HashMap<Key, Vec<QuestBranchOption>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut entries = HashMap::<_, Vec<_>>::new();
            for row in rows(crate::tables::BRANCHES) {
                entries
                    .entry((row.get(0), row.get(1), row.get(2), row.get(3)))
                    .or_default()
                    .push(QuestBranchOption {
                        automatic: row.get::<u8>(4) != 0,
                        next_task: row.get(5),
                        percent: row.get(6),
                        label_id: row.get(7),
                    });
            }
            entries
        })
        .get(&(quest, task, hunting_zone, template))
        .map_or(&[], Vec::as_slice)
}

/// `StrSheet_Quest` string of the button that completes a quest task in its conversation
/// (`quest/complete_buttons.tsv`, `완료버튼Text`).
pub fn quest_complete_button(quest: i32, task: i32) -> Option<i32> {
    static TABLE: OnceLock<HashMap<(i32, i32), i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::COMPLETE_BUTTONS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(quest, task))
        .copied()
}

/// Quests that "Skip this for now" finishes together with `quest`, in the order they follow each
/// other (`quest/jump_groups.tsv`).
pub fn quest_jump_group(quest: i32) -> Option<&'static [i32]> {
    static TABLE: OnceLock<Vec<Vec<i32>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::JUMP_GROUPS)
                .map(|row| {
                    row.text(1)
                        .split(',')
                        .map(|id| id.parse().unwrap())
                        .collect()
                })
                .collect()
        })
        .iter()
        .find(|group| group.contains(&quest))
        .map(Vec::as_slice)
}

/// Items (and amounts) the quest journal hands out again while `task` of `quest` is active
/// (`quest/recovery_items.tsv`).
pub fn quest_recovery_items(quest: i32, task: i32) -> &'static [(u32, i32)] {
    type Items = Vec<(u32, i32)>;
    static TABLE: OnceLock<HashMap<(i32, i32), Items>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table = HashMap::<_, Items>::new();
            for row in rows(crate::tables::RECOVERY_ITEMS) {
                table
                    .entry((row.get(0), row.get(1)))
                    .or_default()
                    .push((row.get(2), row.get(3)));
            }
            table
        })
        .get(&(quest, task))
        .map_or(&[], Vec::as_slice)
}

/// Items a quest task inserts into or deletes from the bag on completion (`quest/task_items.tsv`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestTaskItems {
    pub task: i32,
    pub granted: Vec<(u32, i32)>,
    pub consumed: Vec<(u32, i32)>,
}

/// Abnormality applied to the player when a quest task completes (`quest/task_abnormalities.tsv`).
pub fn quest_task_complete_abnormality(quest: i32, task: i32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(i32, i32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::TASK_ABNORMALITIES)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(quest, task))
        .copied()
}

/// The social motion a social quest task waits for (`quest/social_tasks.tsv`).
pub fn quest_task_social(quest: i32, task: i32) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(i32, i32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::SOCIAL_TASKS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(quest, task))
        .copied()
}

/// The abnormality an abnormality quest task wants on a monster (`quest/abnormality_tasks.tsv`).
pub fn quest_task_abnormality(
    quest: i32,
    task: i32,
    hunting_zone_id: u16,
    template_id: u32,
) -> Option<u32> {
    static TABLE: OnceLock<HashMap<(i32, i32, u16, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::ABNORMALITY_TASKS)
                .map(|row| ((row.get(0), row.get(1), row.get(2), row.get(3)), row.get(4)))
                .collect()
        })
        .get(&(quest, task, hunting_zone_id, template_id))
        .copied()
}

/// Completion items of the tasks of `quest`.
pub fn quest_task_items(quest: i32) -> &'static [QuestTaskItems] {
    static TABLE: OnceLock<HashMap<i32, Vec<QuestTaskItems>>> = OnceLock::new();
    fn items(row: &Row, column: usize) -> Vec<(u32, i32)> {
        let text = row.text(column);
        if text == "-" {
            return Vec::new();
        }
        text.split(',')
            .map(|entry| {
                entry
                    .split_once(':')
                    .and_then(|(id, amount)| Some((id.parse().ok()?, amount.parse().ok()?)))
                    .unwrap_or_else(|| panic!("{}:{}: invalid item {entry}", row.name, row.line))
            })
            .collect()
    }
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<_>> = HashMap::new();
            for row in rows(crate::tables::TASK_ITEMS) {
                table.entry(row.get(0)).or_default().push(QuestTaskItems {
                    task: row.get(1),
                    granted: items(&row, 2),
                    consumed: items(&row, 3),
                });
            }
            table
        })
        .get(&quest)
        .map_or(&[], Vec::as_slice)
}

/// The quests a new character of `class` has behind it (`quest/finished_at_creation.tsv`).
pub fn quests_finished_at_creation(class: i32) -> &'static [i32] {
    static TABLE: OnceLock<HashMap<i32, Vec<i32>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<_>> = HashMap::new();
            for row in rows(crate::tables::FINISHED_AT_CREATION) {
                table.entry(row.get(0)).or_default().push(row.get(1));
            }
            table
        })
        .get(&class)
        .map_or(&[], Vec::as_slice)
}

/// The quest and task that let `class` leave `zone`, where its story begins
/// (`area/class_confinement.tsv`).
pub fn class_confinement(class: i32, zone: i32) -> Option<(i32, i32)> {
    static TABLE: OnceLock<HashMap<(i32, i32), (i32, i32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::CLASS_CONFINEMENT)
                .map(|row| ((row.get(0), row.get(1)), (row.get(2), row.get(3))))
                .collect()
        })
        .get(&(class, zone))
        .copied()
}

/// The dungeons that send `quest` back when its player leaves them (`quest/dungeon_quests.tsv`).
pub fn quest_dungeons(quest: i32) -> &'static [i32] {
    static TABLE: OnceLock<HashMap<i32, Vec<i32>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<_>> = HashMap::new();
            for row in rows(crate::tables::DUNGEON_QUESTS) {
                table.entry(row.get(1)).or_default().push(row.get(0));
            }
            table
        })
        .get(&quest)
        .map_or(&[], Vec::as_slice)
}

/// The task `quest` goes back to from `task`, which may be the same one
/// (`quest/return_tasks.tsv`).
pub fn return_task(quest: i32, task: i32) -> Option<i32> {
    static TABLE: OnceLock<HashMap<(i32, i32), i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::RETURN_TASKS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(quest, task))
        .copied()
}

/// Whether points of the Guardian Legion mission `mission` (map and number) count for `quest`
/// (`quest/guardian_missions.tsv`). A quest without a row takes those of every mission.
pub fn mission_counts(quest: i32, mission: (i32, i32)) -> bool {
    static TABLE: OnceLock<HashMap<i32, Vec<(i32, i32)>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut missions = HashMap::<_, Vec<_>>::new();
        for row in rows(crate::tables::GUARDIAN_MISSIONS) {
            let entry = missions.entry(row.get(0)).or_default();
            entry.push((row.get(1), row.get(2)));
        }
        missions
    });
    table
        .get(&quest)
        .is_none_or(|missions| missions.contains(&mission))
}

/// Whether `task` of `quest` hands `item` out only the first time a character gets there
/// (`quest/presents.tsv`).
pub fn is_task_present(quest: i32, task: i32, item: u32) -> bool {
    static TABLE: OnceLock<std::collections::HashSet<(i32, i32, u32)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let rows = rows(crate::tables::QUEST_PRESENTS);
            rows.map(|row| (row.get(0), row.get(1), row.get(2)))
                .collect()
        })
        .contains(&(quest, task, item))
}

/// Items (item, amount) `quest` hands out when it begins (`quest/starting_items.tsv`).
pub fn quest_starting_items(quest: i32) -> &'static [(u32, i32)] {
    static TABLE: OnceLock<HashMap<i32, Vec<(u32, i32)>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<_>> = HashMap::new();
            for row in rows(crate::tables::STARTING_ITEMS) {
                table
                    .entry(row.get(0))
                    .or_default()
                    .push((row.get(1), row.get(2)));
            }
            table
        })
        .get(&quest)
        .map_or(&[], Vec::as_slice)
}

/// Scene actors whose base model supplies the pose, without ambient actions.
pub fn fixed_pose(zone: u16, template: u32, shape: u32) -> bool {
    static RULES: OnceLock<Vec<(u16, u32, u32)>> = OnceLock::new();
    RULES
        .get_or_init(|| {
            rows(crate::tables::FIXED_POSES)
                .map(|r| (r.get(0), r.get(1), r.get(2)))
                .collect()
        })
        .contains(&(zone, template, shape))
}
