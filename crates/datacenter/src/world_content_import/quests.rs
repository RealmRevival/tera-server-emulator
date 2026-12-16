// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Historical task bodies for tasks GF ships without a kind. Movie, teleport and item-use tasks
/// map onto existing kinds and become `instanceQuests` stages; a stage already in the defaults
/// for the same task wins. Other historical task types need new task kinds and are left out.
pub(super) fn import_quest_tasks(
    directory: &Path,
    catalog: &RuntimeCatalog,
    defaults: &mut Value,
    report: &mut Report,
) -> io::Result<()> {
    let quest_dir = directory.join("QuestData");
    if !quest_dir.is_dir() {
        return Ok(());
    }
    let mut paths: Vec<(i32, PathBuf)> = fs::read_dir(&quest_dir)?
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let id = path
                .file_name()?
                .to_str()?
                .strip_suffix(".quest")?
                .parse()
                .ok()?;
            Some((id, path))
        })
        .collect();
    paths.sort();
    if !defaults["instanceQuests"].is_array() {
        defaults["instanceQuests"] = json!([]);
    }
    for (quest_id, path) in paths {
        let Some(quest) = catalog.quest(quest_id) else {
            continue;
        };
        let source = xml_text(&path)?;
        let document = xml(&source, &path)?;
        let mut stages = Vec::new();
        for task in document
            .descendants()
            .filter(|node| node.has_tag_name("Task"))
        {
            let task_id = integer(task, "id");
            if quest
                .task(task_id)
                .is_none_or(|entry| entry.kind() != crate::TaskKind::Unsupported)
            {
                continue;
            }
            let child_text = descendant_text;
            let header = task.children().find(|node| node.has_tag_name("Header"));
            let body = task.children().find(|node| node.has_tag_name("Body"));
            let stage = match child_text(header, "이름") {
                Some("동영상재생Task") => child_text(body, "동영상Id")
                    .and_then(|id| id.parse::<u32>().ok())
                    .filter(|&id| id > 0)
                    .map(|movie| {
                        report.added_quest_movies += 1;
                        json!({"taskId": task_id, "movieId": movie})
                    }),
                Some("텔레포트Task") => {
                    let zone = child_text(body, "대륙Id").and_then(|id| id.parse::<i32>().ok());
                    let xyz: Option<Vec<f32>> = child_text(body, "좌표")
                        .and_then(|text| text.split(',').map(|v| number(Some(v))).collect());
                    match (zone, xyz.as_deref()) {
                        (Some(zone), Some(&[x, y, z])) if zone > 0 => {
                            report.added_quest_teleports += 1;
                            let mut stage = json!({
                                "taskId": task_id,
                                "destination": {"zoneId": zone, "x": x, "y": y, "z": z}
                            });
                            // Degrees; one historical row holds 3640, which wraps like the rest.
                            if let Some(degrees) = number(child_text(body, "방향")) {
                                stage["arrivalHeading"] = json!(packed_heading(degrees));
                            }
                            Some(stage)
                        }
                        _ => None,
                    }
                }
                Some("아이템사용Task") => child_text(body, "아이템Id")
                    .and_then(|id| id.parse::<u32>().ok())
                    .filter(|&id| id > 0)
                    .map(|item| {
                        report.added_quest_item_uses += 1;
                        json!({"taskId": task_id, "useItemId": item})
                    }),
                _ => None,
            };
            stages.extend(stage);
        }
        if stages.is_empty() {
            continue;
        }
        let instances = defaults["instanceQuests"].as_array_mut().unwrap();
        let entry = match instances
            .iter()
            .position(|entry| json_id(&entry["questId"]) == quest_id)
        {
            Some(index) => &mut instances[index],
            None => {
                instances.push(json!({"questId": quest_id, "stages": []}));
                instances.last_mut().unwrap()
            }
        };
        if !entry["stages"].is_array() {
            entry["stages"] = json!([]);
        }
        let existing = entry["stages"].as_array_mut().unwrap();
        for stage in stages {
            let task_id = json_id(&stage["taskId"]);
            if existing
                .iter()
                .any(|known| json_id(&known["taskId"]) == task_id)
            {
                continue;
            }
            existing.push(stage);
        }
    }
    Ok(())
}
