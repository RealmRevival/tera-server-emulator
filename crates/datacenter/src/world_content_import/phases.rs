// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn phase_matches(
    catalog: &RuntimeCatalog,
    npc: QuestNpc,
    point: (i32, i32),
    appear: bool,
    inclusive: bool,
) -> bool {
    let (quest, task) = point;
    if quest <= 0 {
        return true;
    }
    let Some(quest) = catalog.quest(quest) else {
        return false;
    };
    if task != 0 && !quest.tasks.iter().any(|entry| entry.id == task) {
        return false;
    }
    if appear && quest.start_npc == Some(npc) {
        return false;
    }
    !quest.tasks.iter().any(|entry| {
        let excluded = if appear {
            task == 0 || entry.id < task
        } else {
            task > 0 && (entry.id > task || entry.id == task && !inclusive)
        };
        excluded && entry.target_npcs().any(|target| target == npc)
    })
}

/// GF shortened some historical quests (59902 ends at task 10, 59905 at task 2) while NPC rows
/// still name the later historical tasks. A boundary after the last GF task can only be reached by
/// completing the quest, so it becomes the quest-completion boundary (task 0) instead of dropping
/// the whole phase and leaving the NPC visible from the start.
fn past_last_task(catalog: &RuntimeCatalog, (quest, task): (i32, i32)) -> (i32, i32) {
    match catalog.quest(quest) {
        Some(entry) if task > 0 && entry.tasks.iter().all(|entry| entry.id < task) => (quest, 0),
        _ => (quest, task),
    }
}

pub(super) fn import_phases(
    directory: &Path,
    catalog: &RuntimeCatalog,
    phases: &mut BTreeMap<NpcKey, Value>,
    report: &mut Report,
) -> io::Result<HashMap<NpcKey, i32>> {
    let mut shapes = HashMap::new();
    for (zone, path) in files(directory, "NpcData_")? {
        let source = xml_text(&path)?;
        for row in children(xml(&source, &path)?.root_element(), "Template") {
            let key = (zone, integer(row, "id"));
            let shape = integer(row, "shapeId");
            shapes.entry(key).or_insert(shape);
            let appear = past_last_task(
                catalog,
                (
                    integer(row, "appearQuestId"),
                    integer(row, "appearQuestTaskId"),
                ),
            );
            let hide = past_last_task(
                catalog,
                (integer(row, "hideQuestId"), integer(row, "hideQuestTaskId")),
            );
            if phases.contains_key(&key) || appear.0 <= 0 && hide.0 <= 0 {
                continue;
            }
            let inclusive = appear.0 > 0 && appear == hide;
            // An NPC the hide task itself targets (Glennock's sapling, 901's 63:1311) must stay
            // through that task: hiding at its start would block the quest. It hides after it.
            let mut hide_after = false;
            if shape <= 0
                || !npc(key).is_some_and(|npc| {
                    let accepted = catalog
                        .combat
                        .npc(npc)
                        .is_some_and(|template| template.shape_id == shape as u32)
                        && phase_matches(catalog, npc, appear, true, inclusive);
                    if !accepted {
                        return false;
                    }
                    if phase_matches(catalog, npc, hide, false, inclusive) {
                        return true;
                    }
                    hide_after = phase_matches(catalog, npc, hide, false, true);
                    hide_after
                })
            {
                report.skipped_npc_phases += 1;
                continue;
            }
            let mut phase = json!({"npc": npc_json(key), "shapeId": shape});
            for (name, (quest, task)) in [("appear", appear), ("hide", hide)] {
                if quest > 0 {
                    phase[name] = json!({"questId": quest, "taskId": task});
                }
            }
            // Objective markers (race `marker`) float over the target of the task after their
            // appear task and stay through the hide task. In `NpcData`, `appearQuestTaskId`
            // names the prerequisite task whose completion reveals the NPC unless the appear task
            // itself targets the NPC (or `appear == hide`, i.e. an inclusive single-task window).
            let marker = row.attribute("race") == Some("marker") && hide.1 > 0;
            let targets_appear_task = appear.0 > 0
                && appear.1 > 0
                && npc(key).is_some_and(|target_npc| {
                    catalog
                        .quest(appear.0)
                        .and_then(|quest| quest.task(appear.1))
                        .is_some_and(|task| task.target_npcs().any(|t| t == target_npc))
                });
            if inclusive || marker || hide_after {
                phase["hideAfterTask"] = json!(true);
            }
            if !inclusive && appear.1 > 0 && (marker || !targets_appear_task) {
                phase["appearAfterTask"] = json!(true);
            }
            phases.insert(key, phase);
            report.added_npc_phases += 1;
        }
    }
    Ok(shapes)
}
