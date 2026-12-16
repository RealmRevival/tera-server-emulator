// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Quest {
    quest_id: i32,
    start_npc: Option<QuestNpc>,
    required_quest_id: i32,
    #[serde(default)]
    required_quest_ids: Vec<i32>,
    tasks: Vec<Task>,
    rewards: Vec<Option<crate::QuestReward>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Task {
    id: i32,
    next_id: Option<i32>,
    kind: u8,
    objectives: Vec<Objective>,
    consumed_items: Vec<QuestItemAmount>,
    granted_items: Vec<QuestItemAmount>,
    complete_abnormality_id: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Objective {
    targets: Vec<QuestNpc>,
    work_object_id: i32,
    collection_id: i32,
    item_id: u32,
}

#[derive(Deserialize)]
struct UnsupportedTask {
    quest_id: i32,
    task_id: i32,
    #[serde(rename = "source_task_name")]
    _source_task_name: String,
}

pub(super) fn check(
    directory: &Path,
    manifest: &Manifest,
    index: &mut Index,
    findings: &mut Vec<MissingReference>,
) -> io::Result<()> {
    let collection = Table {
        directory,
        name: "quest_collections.json",
        expected: manifest.quest_collections,
    };
    let collections = collection.json::<QuestCollectionEntry>()?;
    count(
        "collection locations",
        manifest.quest_collection_locations,
        collections.iter().map(|row| row.locations.len()).sum(),
    )?;
    for row in collections {
        collection.unique(&mut index.collections, id(row.template_id))?;
    }
    let work = Table {
        directory,
        name: "work_objects.json",
        expected: manifest.work_objects,
    };
    let works = work.json::<QuestWorkObject>()?;
    count(
        "work object locations",
        manifest.work_object_locations,
        works.iter().map(|entry| entry.locations.len()).sum(),
    )?;
    for entry in &works {
        work.unique(&mut index.work, id(entry.template_id))?;
    }
    let table = Table {
        directory,
        name: "quests.json",
        expected: manifest.quests,
    };
    let rows = table.json::<Quest>()?;
    count(
        "quest tasks",
        manifest.quest_tasks,
        rows.iter().map(|row| row.tasks.len()).sum(),
    )?;
    for row in &rows {
        table.unique(&mut index.quests, id(row.quest_id))?;
    }
    let mut unsupported = BTreeSet::new();
    for row in rows {
        let quest = id(row.quest_id);
        if let Some(npc) = row.start_npc {
            reference(
                findings,
                (table.name, quest, "StartNpc"),
                ("npcs.tsv", npc_key(npc), &index.npcs),
            );
        }
        if row.required_quest_id > 0 {
            reference(
                findings,
                (table.name, quest, "RequiredQuestId"),
                (table.name, id(row.required_quest_id), &index.quests),
            );
        }
        for required in row.required_quest_ids {
            reference(
                findings,
                (table.name, quest, "RequiredQuestIds"),
                (table.name, id(required), &index.quests),
            );
        }
        for reward in row
            .rewards
            .into_iter()
            .flatten()
            .flat_map(|reward| reward.items)
        {
            reference(
                findings,
                (table.name, quest, "Rewards.Items"),
                ("item index", id(reward.item_id), &index.items),
            );
        }
        let mut tasks = Keys::new();
        for task in &row.tasks {
            table.unique(&mut tasks, pair(row.quest_id, task.id))?;
        }
        for task in row.tasks {
            let key = pair(row.quest_id, task.id);
            if task.kind == 0 {
                unsupported.insert(key);
            }
            if let Some(next) = task.next_id {
                reference(
                    findings,
                    (table.name, key, "NextId"),
                    ("quest tasks", pair(row.quest_id, next), &tasks),
                );
            }
            if task.complete_abnormality_id != 0 {
                reference(
                    findings,
                    (table.name, key, "CompleteAbnormalityId"),
                    (
                        "abnormalities.json",
                        id(task.complete_abnormality_id),
                        &index.abnormalities,
                    ),
                );
            }
            for goal in task.objectives {
                for npc in goal.targets {
                    reference(
                        findings,
                        (table.name, key, "Objectives.Targets"),
                        ("npcs.tsv", npc_key(npc), &index.npcs),
                    );
                }
                for (field, value, target, keys) in [
                    (
                        "Objectives.WorkObjectId",
                        i64::from(goal.work_object_id),
                        work.name,
                        &index.work,
                    ),
                    (
                        "Objectives.CollectionId",
                        i64::from(goal.collection_id),
                        collection.name,
                        &index.collections,
                    ),
                    (
                        "Objectives.ItemId",
                        i64::from(goal.item_id),
                        "item index",
                        &index.items,
                    ),
                ] {
                    if value > 0 {
                        reference(
                            findings,
                            (table.name, key, field),
                            (target, id(value), keys),
                        );
                    }
                }
            }
            for (field, items) in [
                ("ConsumedItems", task.consumed_items),
                ("GrantedItems", task.granted_items),
            ] {
                for item in items {
                    reference(
                        findings,
                        (table.name, key, field),
                        ("item index", id(item.item_id), &index.items),
                    );
                }
            }
        }
    }
    let report = Table {
        directory,
        name: "unsupported_quests.json",
        expected: manifest.unsupported_quest_tasks,
    };
    for row in report.json::<UnsupportedTask>()? {
        if !unsupported.remove(&pair(row.quest_id, row.task_id)) {
            return Err(invalid(format!(
                "{}: unexpected record for quest {}, task {}",
                report.name, row.quest_id, row.task_id
            )));
        }
    }
    if !unsupported.is_empty() {
        return Err(invalid(
            "unsupported_quests.json: missing unsupported tasks",
        ));
    }
    for entry in works {
        let key = id(entry.template_id);
        reference(
            findings,
            (work.name, key, "QuestId"),
            (table.name, id(entry.quest_id), &index.quests),
        );
        if let Some(npc) = entry.visual_npc {
            reference(
                findings,
                (work.name, key, "VisualNpc"),
                ("npcs.tsv", npc_key(npc), &index.npcs),
            );
        }
        if entry.teleport_id > 0 {
            reference(
                findings,
                (work.name, key, "TeleportId"),
                ("teleports.json", id(entry.teleport_id), &index.teleports),
            );
        }
        for item in entry.grant_items {
            reference(
                findings,
                (work.name, key, "GrantItems"),
                ("item index", id(item.item_id), &index.items),
            );
        }
    }
    Ok(())
}
