// SPDX-License-Identifier: AGPL-3.0-only
//! Static scene presentation and per-viewer phase decisions.
use super::SpawnedNpc;
use std::collections::HashMap;
use tera_database::SavedQuest;
use tera_datacenter::NpcTemplate;

pub(super) struct Presentation {
    pub(super) ranges: (f32, f32),
    pub(super) fixed_pose: bool,
}
impl Presentation {
    pub(super) fn new(template: &NpcTemplate) -> Self {
        Self {
            ranges: aoi_ranges_sq(template),
            fixed_pose: tera_assets::fixed_pose(
                template.key.hunting_zone_id,
                template.key.template_id,
                template.shape_id,
            ),
        }
    }
}
pub(crate) fn is_objective_arrow(template: &NpcTemplate) -> bool {
    const OBJECTIVE_ARROW_SHAPE: u32 = 730_250;
    template.shape_id == OBJECTIVE_ARROW_SHAPE
        && template.hide_quest_task_id > 0
        && !template.hide_at_task_start
}

/// Whether the NPC only points at an objective: the floating arrow, or the model of the markers
/// that glow on the ground.
fn is_marker(template: &NpcTemplate) -> bool {
    const GROUND_MARKER_SHAPE: u32 = 611_412;
    is_objective_arrow(template) || template.shape_id == GROUND_MARKER_SHAPE
}

impl SpawnedNpc {
    // Stepstone uses the same arrow model for static and event-spawned objectives.
    // The event owns the spawn, but each viewer's journal determines when the arrow expires.
    pub(super) fn is_objective_arrow(&self) -> bool {
        is_objective_arrow(&self.template)
    }

    pub(super) fn is_marker(&self) -> bool {
        is_marker(&self.template)
    }

    pub(super) fn visible_in_phase(&self, known: &HashMap<i32, &SavedQuest>) -> bool {
        self.encounter.is_some()
            || (self.event_territory.is_some() && !self.is_objective_arrow())
            || is_npc_visible(&self.template, known)
    }

    /// Whether a player at `xyz` misses this NPC only because it is too far away. One that
    /// quests hide from some players may be hidden from this one too.
    pub(super) fn out_of_view(&self, xyz: [f32; 3]) -> bool {
        self.template.appear_quest_id == 0
            && self.template.hide_quest_id == 0
            && super::dist_sq_2d(self.xyz, xyz) > self.presentation.ranges.0
    }
}
/// Area-of-interest cell edge. Objects are shared across the 3×3 block of
/// cells around a player, or 5×5 for `isWideBroadcaster` templates, so one cell is the distance
/// at which an NPC is always visible.
const AOI_CELL: f32 = 2_048.0;
/// Extra distance before a visible NPC is removed again, so walking along a boundary does not
/// spawn and despawn the same NPC repeatedly.
const AOI_DESPAWN_MARGIN: f32 = 512.0;
/// Squared spawn and despawn distances for a template.
fn aoi_ranges_sq(template: &NpcTemplate) -> (f32, f32) {
    let cells = if template.wide_broadcaster { 2.0 } else { 1.0 };
    let spawn = AOI_CELL * cells;
    let despawn = spawn + AOI_DESPAWN_MARGIN;
    (spawn * spawn, despawn * despawn)
}

/// Whether the quests of a player let it see the NPC. A rule of the world content names the task
/// that brings the NPC and the task that takes it away, and both count once that task is done:
/// the NPC that leaves with a task stays until then, and its successor elsewhere comes in the same
/// moment. Rows without `appearAfterTask` bring an NPC that the task itself is about.
fn is_npc_visible(template: &NpcTemplate, known: &HashMap<i32, &SavedQuest>) -> bool {
    if template.appear_quest_id > 0 {
        let Some(appear) = known.get(&template.appear_quest_id) else {
            return false;
        };
        let appeared = if template.appear_quest_task_id > 0 {
            appear.completed
                || appear.step == 0
                || appear.step > template.appear_quest_task_id
                || (!template.appear_after_task && appear.step == template.appear_quest_task_id)
        } else {
            appear.completed
        };
        if !appeared {
            return false;
        }
    }
    if template.hide_quest_id > 0
        && let Some(hide) = known.get(&template.hide_quest_id)
    {
        let hidden = if template.hide_quest_task_id > 0 {
            hide.completed
                || hide.step == 0
                || hide.step > template.hide_quest_task_id
                || (template.hide_at_task_start && hide.step == template.hide_quest_task_id)
        } else {
            hide.completed
        };
        if hidden {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_datacenter::{QuestNpc, RuntimeCatalog};

    #[test]
    fn an_npc_that_leaves_with_a_task_stays_until_the_next_one_takes_its_place() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("npcs.tsv"),
            "header\n\
             599\t161\t720480\t1\t100\t1\t1\tBertell\n\
             599\t162\t720460\t1\t100\t1\t1\tWounded Soldier\n\
             63\t2950\t530972\t1\t100\t1\t1\tPetam\n\
             63\t2951\t530972\t1\t100\t1\t1\tPetam\n",
        )
        .unwrap();
        let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let npc = |hunting_zone_id, template_id| {
            let key = QuestNpc {
                hunting_zone_id,
                template_id,
            };
            catalog.combat.npc(key).unwrap()
        };
        let quest = |id, step| SavedQuest {
            id,
            step,
            progress: 0,
            target_count: 1,
            completed: false,
            terminal_task: None,
        };
        let prior = quest(59909, 4);
        let accepted = quest(59912, 1);
        let departed = quest(59912, 2);
        for template in [161, 162] {
            let npc = npc(599, template);
            let before = quest(prior.id, prior.step + 1);
            let mut journal = HashMap::from([(before.id, &before)]);
            assert!(is_npc_visible(npc, &journal), "{template}");
            journal.insert(accepted.id, &accepted);
            assert!(is_npc_visible(npc, &journal), "{template}");
            journal.insert(departed.id, &departed);
            assert!(!is_npc_visible(npc, &journal), "{template}");
        }
        // Petam moves on when task 8 is done: he is never gone and never in both places.
        for (step, moved) in [(8, false), (9, true)] {
            let moving = quest(2950, step);
            let journal = HashMap::from([(moving.id, &moving)]);
            assert_eq!(is_npc_visible(npc(63, 2950), &journal), !moved, "{step}");
            assert_eq!(is_npc_visible(npc(63, 2951), &journal), moved, "{step}");
        }
    }
}
