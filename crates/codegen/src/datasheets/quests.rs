// SPDX-License-Identifier: AGPL-3.0-only
//! Quest and item tables: complete buttons, task items, item sections, hunt credit and achievements.

use super::*;

/// Quest item chances of hunt-and-deliver tasks (`사냥전달Task`) and repeatable hunts
/// (`반복Task`). Each `아이템작성` row of a hunt-and-deliver task is one objective; a repeatable
/// hunt has one objective with its monsters directly under `몬스터지정`. Monsters grant the
/// item with `수여확률` percent. Only chances below 100 are listed, so an absent row means
/// every kill counts.
/// Achievements accomplished by any one of their conditions (`conditionCheckMethod="OR"`),
/// which GF strips from `AchievementList`.
pub(super) fn achievement_any_condition(directory: &Path) -> io::Result<Table> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("AchievementList") && name.ends_with(".xml"))
        })
        .collect();
    paths.sort();
    let mut ids = std::collections::BTreeSet::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        for node in document
            .root_element()
            .descendants()
            .filter(|node| node.has_tag_name("Achievement"))
        {
            if node.attribute("conditionCheckMethod") == Some("OR")
                && let Some(id) = node
                    .attribute("id")
                    .and_then(|id| id.trim().parse::<i32>().ok())
            {
                ids.insert(id);
            }
        }
    }
    Ok(Table {
        path: tera_assets::tables::ACHIEVEMENT_ANY_CONDITION.path,
        content: tsv(
            &["achievement_id"],
            ids.into_iter().map(|id| vec![id.to_string()]),
        ),
    })
}

/// Condition targets GF strips from `AchievementList` (`value2`, `value3`): kill counts
/// (1011: hunting zone, template), item acquire and use counts (1020, 1021: item) and
/// section visits (4209: section). The regional EU sheet wins over the base sheet, which wins
/// over the other regions.
pub(super) fn achievement_targets(directory: &Path) -> io::Result<Table> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("AchievementList") && name.ends_with(".xml"))
        })
        .collect();
    let rank = |path: &PathBuf| match path.file_name().and_then(|name| name.to_str()) {
        Some("AchievementList_NAEU.xml") => 0,
        Some("AchievementList.xml") => 1,
        _ => 2,
    };
    paths.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    let mut rows = std::collections::BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        for achievement in document
            .root_element()
            .descendants()
            .filter(|node| node.has_tag_name("Achievement"))
        {
            let Some(id) = achievement
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            for condition in achievement
                .children()
                .filter(|node| node.has_tag_name("Condition"))
            {
                let number = |name: &str| {
                    condition
                        .attribute(name)
                        .and_then(|value| value.trim().parse::<i64>().ok())
                };
                let (Some(index), Some(template)) = (number("id"), number("templateId")) else {
                    continue;
                };
                let counted = condition.attribute("type") == Some("count");
                let target = match (template, counted) {
                    (1011, true) => number("value2").zip(number("value3")),
                    (1020 | 1021, true) | (4209, false) => number("value2").map(|item| (item, 0)),
                    _ => None,
                };
                if let Some((target, target2)) = target {
                    rows.entry((id, index, template))
                        .or_insert((target, target2));
                }
            }
        }
    }
    Ok(Table {
        path: tera_assets::tables::ACHIEVEMENT_TARGETS.path,
        content: tsv(
            &[
                "achievement_id",
                "condition_id",
                "template_id",
                "target",
                "target2",
            ],
            rows.into_iter()
                .map(|((id, index, template), (target, target2))| {
                    vec![
                        id.to_string(),
                        index.to_string(),
                        template.to_string(),
                        target.to_string(),
                        target2.to_string(),
                    ]
                }),
        ),
    })
}

/// The `완료버튼Text` string of each quest task: the label of the conversation button that
/// completes it. GF keeps the strings in `StrSheet_Quest` but strips the reference.
pub(super) fn complete_buttons(directory: &Path) -> io::Result<Table> {
    let quests = directory.join("QuestData");
    let mut paths: Vec<PathBuf> = fs::read_dir(&quests)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "quest"))
        .collect();
    paths.sort();
    let mut rows = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(quest) = root
            .attribute("id")
            .and_then(|id| id.trim().parse::<i32>().ok())
        else {
            continue;
        };
        for task in root.descendants().filter(|node| node.has_tag_name("Task")) {
            let Some(task_id) = task
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            // The task body's own label, else the first visit group's.
            let Some(string_id) = task
                .descendants()
                .filter(|node| node.has_tag_name("완료버튼Text"))
                .filter_map(|node| node.text())
                .filter_map(|text| text.trim().strip_prefix("@quest:"))
                .find_map(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            rows.entry((quest, task_id)).or_insert(string_id);
        }
    }
    Ok(Table {
        path: tera_assets::tables::COMPLETE_BUTTONS.path,
        content: tsv(
            &["quest_id", "task_id", "string_id"],
            rows.into_iter().map(|((quest, task), string)| {
                vec![quest.to_string(), task.to_string(), string.to_string()]
            }),
        ),
    })
}

/// Items each quest task inserts (`완료시삽입아이템`) and deletes (`완료시삭제아이템`) when it
/// completes. GF strips both lists from its quest data.
pub(super) fn task_items(directory: &Path) -> io::Result<Table> {
    let quests = directory.join("QuestData");
    let mut paths: Vec<PathBuf> = fs::read_dir(&quests)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "quest"))
        .collect();
    paths.sort();
    let list = |task: Node, name: &str| -> String {
        let items: Vec<String> = task
            .descendants()
            .filter(|node| node.has_tag_name(name))
            .filter_map(|entry| {
                let number = |field: &str| {
                    child(entry, field)
                        .and_then(|node| node.text())
                        .and_then(|text| text.trim().parse::<i64>().ok())
                };
                let (item, amount) = (number("아이템Id")?, number("아이템갯수")?);
                (item > 0 && amount > 0).then(|| format!("{item}:{amount}"))
            })
            .collect();
        if items.is_empty() {
            "-".to_owned()
        } else {
            items.join(",")
        }
    };
    let mut rows = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(quest) = root
            .attribute("id")
            .and_then(|id| id.trim().parse::<i32>().ok())
        else {
            continue;
        };
        for task in root.descendants().filter(|node| node.has_tag_name("Task")) {
            let Some(task_id) = task
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            let granted = list(task, "완료시삽입아이템");
            let consumed = list(task, "완료시삭제아이템");
            if granted != "-" || consumed != "-" {
                rows.entry((quest, task_id)).or_insert((granted, consumed));
            }
        }
    }
    Ok(Table {
        path: tera_assets::tables::TASK_ITEMS.path,
        content: tsv(
            &["quest_id", "task_id", "granted", "consumed"],
            rows.into_iter()
                .map(|((quest, task), (granted, consumed))| {
                    vec![quest.to_string(), task.to_string(), granted, consumed]
                }),
        ),
    })
}

/// Area sections with item rules (`Section@enableItemId`, `disableItemId`, `sellableItemId`):
/// the continent, the section's fence and height bounds, and the three lists. The historical
/// server sends them to the client on entering and leaving the section; GF strips the
/// enabled list from its client area data.
pub(super) fn item_sections(directory: &Path) -> io::Result<Table> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory.join("AreaData"))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "xml"))
        .collect();
    paths.sort();
    let ids = |section: Node, name: &str| -> String {
        let list: Vec<&str> = section
            .attribute(name)
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|id| id.parse::<u32>().is_ok_and(|id| id > 0))
            .collect();
        if list.is_empty() {
            "-".to_owned()
        } else {
            list.join(",")
        }
    };
    let float = |section: Node, name: &str| {
        section
            .attribute(name)
            .and_then(|value| value.trim().parse::<f32>().ok())
            .unwrap_or(0.0)
    };
    let mut rows = Vec::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let number = |name: &str| {
            root.attribute(name)
                .and_then(|value| value.trim().parse::<i32>().ok())
        };
        let (Some(continent), Some(area)) = (number("continentId"), number("id")) else {
            continue;
        };
        for section in root
            .descendants()
            .filter(|node| node.has_tag_name("Section"))
        {
            let lists = [
                ids(section, "enableItemId"),
                ids(section, "disableItemId"),
                ids(section, "sellableItemId"),
            ];
            if lists.iter().all(|list| list == "-") {
                continue;
            }
            let Some(id) = section
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            let points: Vec<[f32; 3]> = section
                .children()
                .filter(|node| node.has_tag_name("Fence"))
                .filter_map(|fence| {
                    let mut parts = fence
                        .attribute("pos")?
                        .split(',')
                        .map(|part| part.trim().parse::<f32>().ok());
                    Some([parts.next()??, parts.next()??, parts.next()??])
                })
                .collect();
            if points.len() < 3 {
                continue;
            }
            // Heights are whole units, as the historical server truncates them.
            let low = points.iter().map(|p| p[2] as i32).min().unwrap_or(0);
            let high = points.iter().map(|p| p[2] as i32).max().unwrap_or(0);
            let min_z = (low as f32 - float(section, "subtractMinZ")) as i32;
            let max_z = (high as f32 + float(section, "addMaxZ")) as i32;
            let fence = points
                .iter()
                .map(|p| format!("{}:{}", p[0].round() as i64, p[1].round() as i64))
                .collect::<Vec<_>>()
                .join(",");
            let [enabled, disabled, sellable] = lists;
            rows.push(vec![
                continent.to_string(),
                area.to_string(),
                id.to_string(),
                min_z.to_string(),
                max_z.to_string(),
                enabled,
                disabled,
                sellable,
                fence,
            ]);
        }
    }
    Ok(Table {
        path: tera_assets::tables::ITEM_SECTIONS.path,
        content: tsv(
            &[
                "continent",
                "area",
                "section",
                "min_z",
                "max_z",
                "enabled",
                "disabled",
                "sellable",
                "fence",
            ],
            rows,
        ),
    })
}

pub(super) fn hunt_credit(directory: &Path) -> io::Result<Table> {
    let quests = directory.join("QuestData");
    let mut paths: Vec<PathBuf> = fs::read_dir(&quests)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "quest"))
        .collect();
    paths.sort();
    let mut rows = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(quest) = root
            .attribute("id")
            .and_then(|id| id.trim().parse::<i32>().ok())
        else {
            continue;
        };
        for task in root.descendants().filter(|node| node.has_tag_name("Task")) {
            let Some(header) = child(task, "Header") else {
                continue;
            };
            let repeat = match child(header, "이름")
                .and_then(|name| name.text())
                .map(str::trim)
            {
                Some("사냥전달Task") => false,
                Some("반복Task") => true,
                _ => continue,
            };
            let Some(task_id) = task
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            let Some(body) = child(task, "Body") else {
                continue;
            };
            let groups: Vec<_> = if repeat {
                child(body, "몬스터지정").into_iter().collect()
            } else {
                child(body, "아이템작성")
                    .into_iter()
                    .flat_map(|items| items.children().filter(Node::is_element))
                    .filter_map(|item| child(item, "몬스터지정"))
                    .collect()
            };
            for (objective, monsters) in groups.into_iter().enumerate() {
                for monster in monsters.children().filter(Node::is_element) {
                    let text = |name| {
                        child(monster, name)
                            .and_then(|node| node.text())
                            .map(str::trim)
                            .unwrap_or_default()
                    };
                    let Some((zone, template)) = text("몬스터Id").split_once(',') else {
                        continue;
                    };
                    let (Ok(zone), Ok(template), Ok(percent)) = (
                        zone.trim().parse::<u16>(),
                        template.trim().parse::<u32>(),
                        text("수여확률").parse::<u8>(),
                    ) else {
                        continue;
                    };
                    if (1..100).contains(&percent) {
                        rows.entry((quest, task_id, objective, zone, template))
                            .or_insert(percent);
                    }
                }
            }
        }
    }
    Ok(Table {
        path: tera_assets::tables::HUNT_CREDIT.path,
        content: tsv(
            &[
                "quest_id",
                "task_id",
                "objective",
                "hunting_zone_id",
                "template_id",
                "percent",
            ],
            rows.into_iter()
                .map(|((quest, task, objective, zone, template), percent)| {
                    vec![
                        quest.to_string(),
                        task.to_string(),
                        objective.to_string(),
                        zone.to_string(),
                        template.to_string(),
                        percent.to_string(),
                    ]
                }),
        ),
    })
}

/// Abnormalities of abnormality tasks (`이상상태Task/이상상태지정`), which the GF client
/// DataCenter strips (it keeps the monster only): one row per quest, task and monster.
pub(super) fn abnormality_tasks(directory: &Path) -> io::Result<Table> {
    let quests = directory.join("QuestData");
    let mut paths: Vec<PathBuf> = fs::read_dir(&quests)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "quest"))
        .collect();
    paths.sort();
    let text_of = |node: Node, name: &str| {
        child(node, name)
            .and_then(|node| node.text())
            .map(str::trim)
            .unwrap_or_default()
            .to_owned()
    };
    let mut rows = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(quest) = root
            .attribute("id")
            .and_then(|id| id.trim().parse::<i32>().ok())
        else {
            continue;
        };
        for task in root.descendants().filter(|node| node.has_tag_name("Task")) {
            let Some(task_id) = task
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            let Some(header) = child(task, "Header") else {
                continue;
            };
            if text_of(header, "이름") != "이상상태Task" {
                continue;
            }
            let entries = child(task, "Body")
                .and_then(|body| child(body, "이상상태지정"))
                .into_iter()
                .flat_map(|list| {
                    list.children()
                        .filter(|node| node.has_tag_name("이상상태지정"))
                });
            for entry in entries {
                let monster = text_of(entry, "몬스터Id");
                let Some((zone, template)) = monster.split_once(',') else {
                    continue;
                };
                let (Ok(zone), Ok(template), Ok(abnormality)) = (
                    zone.trim().parse::<u16>(),
                    template.trim().parse::<u32>(),
                    text_of(entry, "이상상태Id").parse::<u32>(),
                ) else {
                    continue;
                };
                rows.insert((quest, task_id, zone, template), abnormality);
            }
        }
    }
    Ok(Table {
        path: tera_assets::tables::ABNORMALITY_TASKS.path,
        content: tsv(
            &[
                "quest_id",
                "task_id",
                "hunting_zone_id",
                "template_id",
                "abnormality_id",
            ],
            rows.into_iter()
                .map(|((quest, task, zone, template), abnormality)| {
                    vec![
                        quest.to_string(),
                        task.to_string(),
                        zone.to_string(),
                        template.to_string(),
                        abnormality.to_string(),
                    ]
                }),
        ),
    })
}

/// Abnormalities applied to the player when a quest task completes (`완료시이상상태적용`),
/// which GF strips from its quest data (e.g. `59904:2 -> 98270001` speed buff).
pub(super) fn task_abnormalities(directory: &Path) -> io::Result<Table> {
    let quests = directory.join("QuestData");
    let mut paths: Vec<PathBuf> = fs::read_dir(&quests)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "quest"))
        .collect();
    paths.sort();
    let mut rows = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(quest) = root
            .attribute("id")
            .and_then(|id| id.trim().parse::<i32>().ok())
        else {
            continue;
        };
        for task in root.descendants().filter(|node| node.has_tag_name("Task")) {
            let Some(task_id) = task
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            let Some(abnormality) = child(task, "Body")
                .and_then(|body| child(body, "완료시이상상태적용"))
                .and_then(|node| node.text())
                .and_then(|text| text.trim().parse::<u32>().ok())
                .filter(|&id| id > 0)
            else {
                continue;
            };
            rows.insert((quest, task_id), abnormality);
        }
    }
    Ok(Table {
        path: tera_assets::tables::TASK_ABNORMALITIES.path,
        content: tsv(
            &["quest_id", "task_id", "abnormality_id"],
            rows.into_iter().map(|((quest, task), abnormality)| {
                vec![quest.to_string(), task.to_string(), abnormality.to_string()]
            }),
        ),
    })
}
