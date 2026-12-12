// SPDX-License-Identifier: AGPL-3.0-only

//! Curated gameplay tables for `assets/game`.
//!
//! `tera-codegen datasheets --input <Datasheet directory>` reads the XML sheets and writes compact
//! TSV tables that the client DataCenter does not ship. Each table keeps only the columns the
//! server uses, sorted by key, so regeneration is deterministic and diffs stay readable.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write,
    fs, io,
    path::{Path, PathBuf},
};

use roxmltree::{Document, Node};

/// GF class IDs by datasheet class name.
const CLASSES: [&str; 13] = [
    "warrior",
    "lancer",
    "slayer",
    "berserker",
    "sorcerer",
    "archer",
    "priest",
    "elementalist",
    "soulless",
    "engineer",
    "fighter",
    "assassin",
    "glaiver",
];

/// Display names used in the tables, indexed like [`CLASSES`].
const CLASS_NAMES: [&str; 13] = [
    "warrior",
    "lancer",
    "slayer",
    "berserker",
    "sorcerer",
    "archer",
    "priest",
    "mystic",
    "reaper",
    "gunner",
    "brawler",
    "ninja",
    "valkyrie",
];

pub struct Table {
    pub path: &'static str,
    pub content: String,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn read(directory: &Path, name: &str) -> io::Result<String> {
    let text = fs::read_to_string(directory.join(name))
        .map_err(|error| invalid(format!("{name}: {error}")))?;
    Ok(text.trim_start_matches('\u{feff}').to_owned())
}

fn parse(text: &str) -> io::Result<Document<'_>> {
    Document::parse(text).map_err(|error| invalid(error.to_string()))
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|child| child.has_tag_name(name))
}

fn path<'a, 'i>(node: Node<'a, 'i>, names: &[&str]) -> io::Result<Node<'a, 'i>> {
    names.iter().try_fold(node, |node, name| {
        child(node, name).ok_or_else(|| invalid(format!("missing element {name}")))
    })
}

fn attr<'a>(node: Node<'a, '_>, name: &str) -> io::Result<&'a str> {
    node.attribute(name)
        .map(str::trim)
        .ok_or_else(|| invalid(format!("{} lacks {name}", node.tag_name().name())))
}

/// Number formatted without a trailing `.0` and with trailing zeros trimmed.
fn number(node: Node<'_, '_>, name: &str) -> io::Result<String> {
    let text = attr(node, name)?;
    let value: f64 = text
        .parse()
        .map_err(|_| invalid(format!("{name}=\"{text}\" is not a number")))?;
    Ok(format_number(value))
}

fn number_or(node: Node<'_, '_>, name: &str, fallback: f64) -> io::Result<String> {
    match node.attribute(name) {
        Some(_) => number(node, name),
        None => Ok(format_number(fallback)),
    }
}

fn format_number(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

fn tsv(header: &[&str], rows: impl IntoIterator<Item = Vec<String>>) -> String {
    let mut out = header.join("\t");
    out.push('\n');
    for row in rows {
        out.push_str(&row.join("\t"));
        out.push('\n');
    }
    out
}

pub fn generate(directory: &Path) -> io::Result<Vec<Table>> {
    let user = read(directory, "UserData.xml")?;
    let user = parse(&user)?;
    let world = read(directory, "WorldData.xml")?;
    let world = parse(&world)?;
    let root = world.root_element();
    let mut tables = vec![
        class_stats(&user)?,
        class_levels(&user)?,
        constants(root)?,
        level_adjust(root)?,
        target_count_adjust(root)?,
        levels(root)?,
        exp_level_gap(root)?,
        stamina(root)?,
        mana(&user)?,
    ];
    tables.push(npc_critical(directory)?);
    tables.extend(npc_stats(directory)?);
    tables.push(user_projectiles(directory)?);
    tables.push(stamina_recovery_delays(directory)?);
    tables.push(skill_air_reactions(directory)?);
    tables.push(npc_air_reactions(directory)?);
    tables.push(hunt_credit(directory)?);
    tables.push(complete_buttons(directory)?);
    tables.push(task_items(directory)?);
    tables.push(item_sections(directory)?);
    tables.push(achievement_any_condition(directory)?);
    tables.push(boss_gauge_layers(directory)?);
    tables.extend(skill_links(directory)?);
    tables.push(abnormality_stack_triggers(directory)?);
    tables.extend(effect_usage(directory)?);
    tables.push(quest_task_usage(directory)?);
    Ok(tables)
}

fn skill_links(directory: &Path) -> io::Result<[Table; 3]> {
    let abnormality = read(directory, "Abnormality.xml")?;
    let effects = parse(&abnormality)?;
    let linked: HashMap<u32, Vec<u32>> = effects
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Abnormal"))
        .filter_map(|node| {
            let id = node.attribute("id")?.parse().ok()?;
            let targets = node
                .children()
                .filter_map(|effect| {
                    (effect.has_tag_name("AbnormalityEffect")
                        && effect.attribute("type") == Some("264"))
                    .then(|| effect.attribute("value")?.parse().ok())
                    .flatten()
                })
                .collect();
            Some((id, targets))
        })
        .collect();
    let mut paths: Vec<_> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("UserSkillData_") && name.ends_with(".xml"))
        })
        .collect();
    paths.sort();
    let mut links = BTreeMap::new();
    let mut markers = BTreeMap::new();
    let mut invincibility = BTreeMap::new();
    for path in paths {
        let xml = fs::read_to_string(path)?;
        let document = parse(xml.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(template) = root
            .attribute("templateId")
            .and_then(|id| id.parse::<u32>().ok())
        else {
            continue;
        };
        let skills: Vec<_> = root
            .children()
            .filter(|node| node.has_tag_name("Skill"))
            .collect();
        let triggers: HashSet<u32> = skills
            .iter()
            .filter_map(|&node| child(node, "ConnectSkill"))
            .flat_map(|node| node.children())
            .filter(|node| node.has_tag_name("AddAbnormalityConnectSkill"))
            .filter_map(|node| node.attribute("abnormalityId")?.parse().ok())
            .collect();
        for skill in skills {
            let Some(id) = skill.attribute("id").and_then(|id| id.parse::<u32>().ok()) else {
                continue;
            };
            if let Some(window) =
                child(skill, "Action").and_then(|action| child(action, "HitInvincible"))
                && let (Some(start), Some(end), Some(category)) = (
                    window
                        .attribute("startTime")
                        .and_then(|value| value.parse::<u32>().ok()),
                    window
                        .attribute("endTime")
                        .and_then(|value| value.parse::<u32>().ok()),
                    skill
                        .attribute("category")
                        .and_then(|value| value.split(',').next())
                        .and_then(|value| value.parse::<i32>().ok()),
                )
                && start < end
            {
                let exceptions = window
                    .attribute("exceptionalSkillCategory")
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|value| value.parse::<i32>().ok())
                    .filter(|&value| value > 0)
                    .map(|value| value.to_string())
                    .collect::<Vec<_>>()
                    .join(",");
                let exceptions = if exceptions.is_empty() {
                    "0".into()
                } else {
                    exceptions
                };
                invincibility.insert((template, id, category), (start, end, exceptions));
            }
            if let Some(connect) = child(skill, "ConnectSkill") {
                for (ordinal, condition) in connect
                    .children()
                    .filter(|node| node.has_tag_name("AddConnectSkill"))
                    .enumerate()
                {
                    if let (Some(next), Some(categories)) = (
                        condition
                            .attribute("redirectSkill")
                            .and_then(|id| id.parse::<u32>().ok()),
                        condition
                            .attribute("categoryCondition")
                            .filter(|text| !text.trim().is_empty()),
                    ) {
                        links.insert((template, id, 0, ordinal, next), categories.to_owned());
                    }
                }
                for (ordinal, condition) in connect
                    .children()
                    .filter(|node| node.has_tag_name("AddAbnormalityConnectSkill"))
                    .enumerate()
                {
                    if let (Some(next), Some(categories)) = (
                        condition
                            .attribute("redirectSkill")
                            .and_then(|id| id.parse::<u32>().ok()),
                        condition
                            .attribute("notConnectCategory")
                            .filter(|text| !text.trim().is_empty()),
                    ) {
                        links.insert((template, id, 1, ordinal, next), categories.to_owned());
                    }
                }
            }
            if let Some(effect) = skill
                .attribute("abnormalityOnShot")
                .and_then(|id| id.parse::<u32>().ok())
                && skill
                    .attribute("abnormalityOnShotProb")
                    .and_then(|value| value.parse::<f32>().ok())
                    == Some(1.0)
            {
                let mut candidates = std::iter::once(effect)
                    .chain(linked.get(&effect).into_iter().flatten().copied());
                if let Some(marker) = candidates.find(|candidate| triggers.contains(candidate)) {
                    let delay = skill
                        .attribute("abnormalityOnShotInvokeTime")
                        .and_then(|value| value.parse::<u32>().ok())
                        .unwrap_or_default();
                    let next = skill
                        .attribute("connectNextSkill")
                        .and_then(|value| value.parse::<u32>().ok())
                        .unwrap_or_default();
                    markers.insert((template, id, next), (marker, delay));
                }
            }
        }
    }
    Ok([
        Table {
            path: "combat/skill_connections.tsv",
            content: tsv(
                &[
                    "template_id",
                    "skill_id",
                    "abnormality_rule",
                    "rule_index",
                    "redirect_skill_id",
                    "categories",
                ],
                links.into_iter().map(
                    |((template, skill, abnormality, index, redirect), categories)| {
                        vec![
                            template.to_string(),
                            skill.to_string(),
                            abnormality.to_string(),
                            index.to_string(),
                            redirect.to_string(),
                            categories,
                        ]
                    },
                ),
            ),
        },
        Table {
            path: "combat/skill_connection_effects.tsv",
            content: tsv(
                &[
                    "template_id",
                    "skill_id",
                    "next_skill_id",
                    "abnormality_id",
                    "delay_ms",
                ],
                markers
                    .into_iter()
                    .map(|((template, skill, next), (effect, delay))| {
                        [template, skill, next, effect, delay]
                            .map(|value| value.to_string())
                            .into()
                    }),
            ),
        },
        Table {
            path: "combat/skill_hit_invincibility.tsv",
            content: tsv(
                &[
                    "template_id",
                    "skill_id",
                    "category",
                    "start_ms",
                    "end_ms",
                    "exception_categories",
                ],
                invincibility.into_iter().map(
                    |((template, skill, category), (start, end, exceptions))| {
                        vec![
                            template.to_string(),
                            skill.to_string(),
                            category.to_string(),
                            start.to_string(),
                            end.to_string(),
                            exceptions,
                        ]
                    },
                ),
            ),
        },
    ])
}

/// How often each abnormality and passivity effect type is authored, for the weighted coverage
/// bars of `tera-codegen progress`.
fn effect_usage(directory: &Path) -> io::Result<[Table; 2]> {
    let text = read(directory, "Abnormality.xml")?;
    let document = parse(&text)?;
    // type -> (abnormalities using it, effect rows)
    let mut abnormal: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for definition in document
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Abnormal"))
    {
        let mut seen = HashSet::new();
        for effect in definition
            .children()
            .filter(|node| node.has_tag_name("AbnormalityEffect"))
        {
            let Some(kind) = effect.attribute("type").and_then(|t| t.trim().parse().ok()) else {
                continue;
            };
            let entry = abnormal.entry(kind).or_default();
            entry.1 += 1;
            if seen.insert(kind) {
                entry.0 += 1;
            }
        }
    }
    let mut names: Vec<String> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("Passivity_") && name.ends_with(".xml"))
        .collect();
    names.sort();
    let mut passive: BTreeMap<u32, usize> = BTreeMap::new();
    for name in names {
        let text = read(directory, &name)?;
        let document = parse(&text)?;
        for row in document
            .root_element()
            .children()
            .filter(|node| node.has_tag_name("Passive"))
        {
            if let Some(kind) = row.attribute("type").and_then(|t| t.trim().parse().ok()) {
                *passive.entry(kind).or_default() += 1;
            }
        }
    }
    Ok([
        Table {
            path: "progress/abnormality_effects.tsv",
            content: tsv(
                &["type", "abnormalities", "effects"],
                abnormal
                    .into_iter()
                    .map(|(kind, (abnormalities, effects))| {
                        vec![
                            kind.to_string(),
                            abnormalities.to_string(),
                            effects.to_string(),
                        ]
                    }),
            ),
        },
        Table {
            path: "progress/passivity_effects.tsv",
            content: tsv(
                &["type", "passivities"],
                passive
                    .into_iter()
                    .map(|(kind, count)| vec![kind.to_string(), count.to_string()]),
            ),
        },
    ])
}

/// Authored quest tasks per task kind (`Task/Header/이름`). Condition tasks are split by their
/// completion condition (`조건Task/<condition>`), which decides whether the server can run them.
fn quest_task_usage(directory: &Path) -> io::Result<Table> {
    let quests = directory.join("QuestData");
    let mut paths: Vec<PathBuf> = fs::read_dir(&quests)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "quest"))
        .collect();
    paths.sort();
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        for task in document
            .root_element()
            .descendants()
            .filter(|node| node.has_tag_name("Task"))
        {
            let Some(name) = child(task, "Header")
                .and_then(|header| child(header, "이름"))
                .and_then(|name| name.text())
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                continue;
            };
            let kind = if name == "조건Task" {
                let condition = child(task, "Body")
                    .and_then(|body| child(body, "완료조건"))
                    .and_then(|conditions| conditions.children().find(Node::is_element))
                    .map_or("", |condition| condition.tag_name().name());
                format!("{name}/{condition}")
            } else {
                name.to_owned()
            };
            *kinds.entry(kind).or_default() += 1;
        }
    }
    Ok(Table {
        path: "progress/quest_tasks.tsv",
        content: tsv(
            &["kind", "tasks"],
            kinds
                .into_iter()
                .map(|(kind, count)| vec![kind, count.to_string()]),
        ),
    })
}

fn abnormality_stack_triggers(directory: &Path) -> io::Result<Table> {
    let text = read(directory, "Abnormality.xml")?;
    let document = parse(&text)?;
    let definitions: BTreeMap<u32, _> = document
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Abnormal"))
        .filter_map(|node| Some((node.attribute("id")?.parse().ok()?, node)))
        .collect();
    let rules = definitions.iter().flat_map(|(&id, node)| {
        node.children()
            .filter_map(|effect| {
                if !effect.has_tag_name("AbnormalityEffect")
                    || effect.attribute("type") != Some("248")
                {
                    return None;
                }
                let target: u32 = effect.attribute("value")?.parse().ok()?;
                let count: u32 = effect.attribute("variation")?.parse().ok()?;
                let rule = definitions.get(&target)?;
                let no_refresh = rule
                    .attribute("noRefresh")
                    .is_some_and(|s| s.eq_ignore_ascii_case("true"));
                (count > 0).then(|| {
                    [id, target, count, u32::from(no_refresh)]
                        .map(|v| v.to_string())
                        .into()
                })
            })
            .collect::<Vec<_>>()
    });
    Ok(Table {
        path: "combat/abnormality_stack_triggers.tsv",
        content: tsv(
            &["stack_id", "trigger_id", "threshold", "trigger_no_refresh"],
            rules,
        ),
    })
}

/// HP bar count of each boss gauge (`BossGage.xml`). GF keeps the boss list but drops `layer`;
/// a boss without its own value inherits the `Default` row.
fn boss_gauge_layers(directory: &Path) -> io::Result<Table> {
    let text = read(directory, "BossGage.xml")?;
    let document = parse(&text)?;
    let root = document.root_element();
    let default = child(root, "Default")
        .and_then(|node| node.attribute("layer"))
        .map(str::trim)
        .unwrap_or("1")
        .to_owned();
    let mut rows = BTreeMap::new();
    for boss in root.descendants().filter(|node| node.has_tag_name("Boss")) {
        let (Some(zone), Some(template)) = (
            boss.attribute("huntingZoneId")
                .and_then(|id| id.trim().parse::<u32>().ok()),
            boss.attribute("templateId")
                .and_then(|id| id.trim().parse::<u32>().ok()),
        ) else {
            continue;
        };
        let layer = boss
            .attribute("layer")
            .map_or(default.as_str(), str::trim)
            .to_owned();
        if layer.parse::<u32>().is_ok_and(|layer| layer > 1) {
            rows.insert((zone, template), layer);
        }
    }
    Ok(Table {
        path: "combat/boss_gauge_layers.tsv",
        content: tsv(
            &["hunting_zone_id", "template_id", "layers"],
            rows.into_iter().map(|((zone, template), layer)| {
                vec![zone.to_string(), template.to_string(), layer]
            }),
        ),
    })
}

/// Quest item chances of hunt-and-deliver tasks (`사냥전달Task`) and repeatable hunts
/// (`반복Task`). Each `아이템작성` row of a hunt-and-deliver task is one objective; a repeatable
/// hunt has one objective with its monsters directly under `몬스터지정`. Monsters grant the
/// item with `수여확률` percent. Only chances below 100 are listed, so an absent row means
/// every kill counts.
/// Achievements accomplished by any one of their conditions (`conditionCheckMethod="OR"`),
/// which GF strips from `AchievementList`.
fn achievement_any_condition(directory: &Path) -> io::Result<Table> {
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
        path: "progression/achievement_any_condition.tsv",
        content: tsv(
            &["achievement_id"],
            ids.into_iter().map(|id| vec![id.to_string()]),
        ),
    })
}

/// The `완료버튼Text` string of each quest task: the label of the conversation button that
/// completes it. GF keeps the strings in `StrSheet_Quest` but strips the reference.
fn complete_buttons(directory: &Path) -> io::Result<Table> {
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
        path: "quest/complete_buttons.tsv",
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
fn task_items(directory: &Path) -> io::Result<Table> {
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
        path: "quest/task_items.tsv",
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
fn item_sections(directory: &Path) -> io::Result<Table> {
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
        path: "area/item_sections.tsv",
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

fn hunt_credit(directory: &Path) -> io::Result<Table> {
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
        path: "quest/hunt_credit.tsv",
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

fn mana(user: &Document<'_>) -> io::Result<Table> {
    let rows = templates_by_class(user)?
        .into_iter()
        .enumerate()
        .map(|(class, templates)| {
            let values = |template| -> io::Result<Vec<String>> {
                let mana = path(template, &["ManaPoint"])?;
                Ok(vec![
                    attr(mana, "managementType")?.to_owned(),
                    number(mana, "tickCycle")?,
                    number(mana, "effectValue")?,
                    number(mana, "decayStartTime")?,
                    number(mana, "decayStartTimeMpFull")?,
                ])
            };
            let mut profiles = templates
                .into_iter()
                .filter(|&node| child(node, "ManaPoint").is_some())
                .map(values);
            let profile = profiles.next().ok_or_else(|| {
                invalid(format!("missing ManaPoint for {}", CLASS_NAMES[class]))
            })??;
            for other in profiles {
                if other? != profile {
                    return Err(invalid(format!(
                        "inconsistent ManaPoint for {}",
                        CLASS_NAMES[class]
                    )));
                }
            }
            let mut row = vec![class.to_string(), CLASS_NAMES[class].to_owned()];
            row.extend(profile);
            Ok(row)
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Table {
        path: "combat/mana.tsv",
        content: tsv(
            &[
                "class",
                "name",
                "management",
                "tick_cycle",
                "effect",
                "decay_ms",
                "decay_full_ms",
            ],
            rows,
        ),
    })
}

/// First template of each class, checked against every other template of that class.
fn templates_by_class<'a, 'i>(user: &'a Document<'i>) -> io::Result<Vec<Vec<Node<'a, 'i>>>> {
    let mut classes = vec![Vec::new(); CLASSES.len()];
    for template in user
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Template"))
    {
        let class = attr(template, "class")?;
        let index = CLASSES
            .iter()
            .position(|name| class.eq_ignore_ascii_case(name))
            .ok_or_else(|| invalid(format!("unknown class {class}")))?;
        classes[index].push(template);
    }
    if let Some(index) = classes.iter().position(Vec::is_empty) {
        return Err(invalid(format!("no template for class {}", CLASSES[index])));
    }
    Ok(classes)
}

fn class_stats(user: &Document<'_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    for (index, templates) in templates_by_class(user)?.into_iter().enumerate() {
        let mut variants = Vec::new();
        for template in templates {
            let stat = path(template, &["Stat"])?;
            let critical = path(template, &["Critical"])?;
            let adjust = path(template, &["PveCriticalAdjust"])?;
            let row = vec![
                number(stat, "atk")?,
                number(stat, "def")?,
                number_or(stat, "attackSpeed", 100.0)?,
                number(critical, "str")?,
                number(critical, "res")?,
                number(critical, "powRate")?,
                number(critical, "physicalPowRate")?,
                number(critical, "magicalPowRate")?,
                number(adjust, "front")?,
                number(adjust, "right")?,
                number(adjust, "back")?,
            ];
            if number(adjust, "right")? != number(adjust, "left")? {
                return Err(invalid("PveCriticalAdjust left and right differ"));
            }
            variants.push(row);
        }
        variants.dedup();
        if variants.windows(2).any(|pair| pair[0] != pair[1]) {
            return Err(invalid(format!(
                "{} templates disagree on combat stats",
                CLASSES[index]
            )));
        }
        let mut row = vec![index.to_string(), CLASS_NAMES[index].to_owned()];
        row.extend(variants.swap_remove(0));
        rows.push(row);
    }
    Ok(Table {
        path: "combat/class_stats.tsv",
        content: tsv(
            &[
                "class",
                "name",
                "power",
                "endurance",
                "attack_speed",
                "critical_factor",
                "critical_resist",
                "critical_power",
                "physical_critical_power",
                "magical_critical_power",
                "front",
                "side",
                "back",
            ],
            rows,
        ),
    })
}

fn class_levels(user: &Document<'_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    for (index, templates) in templates_by_class(user)?.into_iter().enumerate() {
        let mut table: Option<BTreeMap<i32, (String, String)>> = None;
        for template in templates {
            let mut levels = BTreeMap::new();
            for row in path(template, &["StatByLevelTable"])?
                .children()
                .filter(|node| node.has_tag_name("StatByLevel"))
            {
                let level: i32 = attr(row, "level")?
                    .parse()
                    .map_err(|_| invalid("invalid StatByLevel level"))?;
                levels.insert(level, (number(row, "maxHp")?, number(row, "maxMp")?));
            }
            match &table {
                None => table = Some(levels),
                Some(existing) if *existing != levels => {
                    return Err(invalid(format!(
                        "{} templates disagree on HP or MP",
                        CLASSES[index]
                    )));
                }
                Some(_) => {}
            }
        }
        for (level, (hp, mp)) in table.unwrap_or_default() {
            rows.push(vec![index.to_string(), level.to_string(), hp, mp]);
        }
    }
    Ok(Table {
        path: "progression/class_levels.tsv",
        content: tsv(&["class", "level", "max_hp", "max_mp"], rows),
    })
}

fn constants(root: Node<'_, '_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    let mut add = |key: &str, element: &[&str], attribute: &str| -> io::Result<()> {
        let node = path(root, element)?;
        rows.push(vec![key.to_owned(), number(node, attribute)?]);
        Ok(())
    };
    add("critical_damage_rate", &["Critical"], "damageRate")?;
    add("critical_size_player", &["Critical"], "player")?;
    add("critical_size_large", &["Critical"], "npcLarge")?;
    add("critical_size_medium", &["Critical"], "npcMedium")?;
    add("critical_size_small", &["Critical"], "npcSmall")?;
    add("critical_size_other", &["Critical"], "elseCreature")?;
    add("critical_heal_power", &["Critical"], "healPowerRate")?;
    add("attack_stat_rate", &["Atk"], "statRate")?;
    add("weapon_attack_rate", &["Atk"], "adjDual")?;
    add("endurance_defence_rate", &["Def"], "adjMail")?;
    add("defence_exponent", &["Def"], "powAdjust")?;
    add(
        "type_attack_const",
        &["SkillDamageTypeConstant"],
        "skillDamageTypeAttackConst",
    )?;
    add(
        "type_defence_const",
        &["SkillDamageTypeConstant"],
        "skillDamageTypeDefenceConst",
    )?;
    add(
        "damage_penetration_const",
        &["IgnoreDefence"],
        "damagePenetrationConst",
    )?;
    add(
        "max_damage_penetration",
        &["IgnoreDefence"],
        "maxDamagePenetration",
    )?;
    add("max_ignore_defence", &["IgnoreDefence"], "maxIgnoreDefence")?;
    add(
        "hit_count_damage_a",
        &["DamageFormula"],
        "hitCountDamageRevisionA",
    )?;
    add(
        "hit_count_damage_b",
        &["DamageFormula"],
        "hitCountDamageRevisionB",
    )?;
    add(
        "untargeted_pc_damage_small",
        &["HitDamageAdjustForPC"],
        "bySmallNpc",
    )?;
    add(
        "untargeted_pc_damage_medium",
        &["HitDamageAdjustForPC"],
        "byMediumNpc",
    )?;
    add(
        "untargeted_pc_damage_large",
        &["HitDamageAdjustForPC"],
        "byLargeNpc",
    )?;
    add(
        "hp_recovery_interval_ms",
        &["UserHpRecovery"],
        "recoveryInterval",
    )?;
    add("hp_recovery_rate", &["UserHpRecovery"], "recoveryRate")?;
    add(
        "combat_timeout_pve_ms",
        &["UserCombatStatus"],
        "timeoutOnPve",
    )?;
    add(
        "combat_timeout_pvp_ms",
        &["UserCombatStatus"],
        "timeoutOnPvp",
    )?;
    add("warning_hp_ratio", &["UserWarningHp"], "percent")?;
    add("loot_distance", &["DroppedItem"], "lootingDistance")?;
    add(
        "loot_ownership_sec",
        &["DroppedItem"],
        "ownershipGuaranteeSec",
    )?;
    add("loot_despawn_sec", &["DroppedItem"], "spawnGuaranteeSec")?;
    add("aggro_return_distance", &["Aggro"], "returnDistance")?;
    add("revival_hp_rate", &["Revival"], "recoveryRateHp")?;
    add("revival_auto_sec", &["Revival"], "autoRevivalTime")?;
    add("aggro_check_interval_ms", &["Aggro"], "aggroCheckInterval")?;
    add(
        "max_skill_attack_advantage_level",
        &["LevelAdjust", "MaxSkillAtkAdvantage"],
        "applyLevel",
    )?;
    rows.sort();
    Ok(Table {
        path: "combat/constants.tsv",
        content: tsv(&["key", "value"], rows),
    })
}

fn level_adjust(root: Node<'_, '_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    for (kind, element) in [("damage", "Damage"), ("critical", "Critical")] {
        let section = path(root, &["LevelAdjust", element])?;
        for (enemy, name) in [
            ("strong", "StrongEnemy"),
            ("strong_light_party", "StrongEnemyLightParty"),
            ("strong_solo", "StrongEnemySolo"),
            ("weak", "WeakEnemy"),
        ] {
            let node = path(section, &[name])?;
            rows.push(vec![
                kind.to_owned(),
                enemy.to_owned(),
                number(node, "pve")?,
                number(node, "pveMax")?,
                number(node, "pvp")?,
                number(node, "pvpMax")?,
            ]);
        }
    }
    Ok(Table {
        path: "combat/level_adjust.tsv",
        content: tsv(&["kind", "enemy", "pve", "pve_max", "pvp", "pvp_max"], rows),
    })
}

fn target_count_adjust(root: Node<'_, '_>) -> io::Result<Table> {
    let rows = path(root, &["DamageAdjust"])?
        .children()
        .filter(|node| node.has_tag_name("Adjust"))
        .map(|node| {
            Ok(vec![
                number(node, "targetCount")?,
                number(node, "normalAtk")?,
                number(node, "pierceAtk")?,
            ])
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Table {
        path: "combat/target_count_adjust.tsv",
        content: tsv(&["targets", "normal", "pierce"], rows),
    })
}

fn levels(root: Node<'_, '_>) -> io::Result<Table> {
    let rows = path(root, &["StatByLevel"])?
        .children()
        .filter(|node| node.has_tag_name("Stat"))
        .map(|node| Ok(vec![number(node, "level")?, number(node, "expNeeded")?]))
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Table {
        path: "progression/levels.tsv",
        content: tsv(&["level", "exp_to_next"], rows),
    })
}

fn exp_level_gap(root: Node<'_, '_>) -> io::Result<Table> {
    let exp = path(root, &["LevelAdjust", "Exp"])?;
    let rows = exp
        .children()
        .filter(|node| node.has_tag_name("WeakEnemy"))
        .map(|node| {
            Ok(vec![
                number(node, "levelGap")?,
                number(node, "expAdjust")?,
                number(node, "goldBagAdjust")?,
                number(node, "itemBagAdjust")?,
            ])
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(Table {
        path: "progression/exp_level_gap.tsv",
        content: tsv(
            &["level_gap", "exp_penalty", "gold_penalty", "item_penalty"],
            rows,
        ),
    })
}

/// Class resource (`Stamina`): maximum, tick and recovery rates. Classes without an entry have
/// no resource; dynamic maximums by level are listed as extra rows.
fn stamina(root: Node<'_, '_>) -> io::Result<Table> {
    let mut rows = Vec::new();
    for node in path(root, &["Stamina"])?
        .children()
        .filter(Node::is_element)
    {
        let name = node.tag_name().name().to_ascii_lowercase();
        let Some(class) = CLASSES.iter().position(|class| *class == name) else {
            continue;
        };
        let base = [
            number(node, "tickInterval")?,
            number(node, "recoveryRateNormal")?,
            number(node, "recoveryRateLow")?,
        ];
        let mut row = vec![
            class.to_string(),
            CLASS_NAMES[class].to_owned(),
            "0".to_owned(),
            number(node, "maxST")?,
        ];
        row.extend(base.clone());
        rows.push(row);
        for dynamic in node
            .children()
            .filter(|n| n.has_tag_name("DynamicMaxStamina"))
        {
            let mut row = vec![
                class.to_string(),
                CLASS_NAMES[class].to_owned(),
                number(dynamic, "level")?,
                number(dynamic, "maxST")?,
            ];
            row.extend(base.clone());
            rows.push(row);
        }
    }
    rows.sort_by_key(|row| {
        (
            row[0].parse::<i32>().unwrap_or(0),
            row[2].parse::<i32>().unwrap_or(0),
        )
    });
    Ok(Table {
        path: "combat/stamina.tsv",
        content: tsv(
            &[
                "class",
                "name",
                "from_level",
                "max",
                "tick_ms",
                "recovery_normal",
                "recovery_low",
            ],
            rows,
        ),
    })
}

/// NPC critical stats. The first row (zone 0, template 0) is the most common value; other rows
/// list only templates that differ from it.
fn npc_critical(directory: &Path) -> io::Result<Table> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("NpcData_") && name.ends_with(".xml"))
        })
        .collect();
    paths.sort();
    let mut stats = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(zone) = root
            .attribute("huntingZoneId")
            .and_then(|z| z.trim().parse::<i32>().ok())
        else {
            continue;
        };
        for template in root.children().filter(|node| node.has_tag_name("Template")) {
            let Some(id) = template
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            let (Some(critical), Some(adjust)) = (
                child(template, "Critical"),
                child(template, "CriticalAdjust"),
            ) else {
                continue;
            };
            let row = vec![
                number(critical, "str")?,
                number(critical, "res")?,
                number(critical, "powRate")?,
                number(adjust, "front")?,
                number(adjust, "right")?,
                number(adjust, "back")?,
            ];
            stats.insert((zone, id), row);
        }
    }
    let mut counts: BTreeMap<&Vec<String>, usize> = BTreeMap::new();
    for row in stats.values() {
        *counts.entry(row).or_default() += 1;
    }
    let default = counts
        .iter()
        .max_by_key(|(row, count)| (**count, std::cmp::Reverse(*row)))
        .map(|(row, _)| (*row).clone())
        .ok_or_else(|| invalid("no NPC critical stats"))?;
    let mut rows = vec![{
        let mut row = vec!["0".to_owned(), "0".to_owned()];
        row.extend(default.clone());
        row
    }];
    for ((zone, id), row) in &stats {
        if *row != default {
            let mut out = vec![zone.to_string(), id.to_string()];
            out.extend(row.clone());
            rows.push(out);
        }
    }
    Ok(Table {
        path: "combat/npc_critical.tsv",
        content: tsv(
            &[
                "hunting_zone_id",
                "template_id",
                "critical_factor",
                "critical_resist",
                "critical_power",
                "front",
                "side",
                "back",
            ],
            rows,
        ),
    })
}

/// NPC movement speeds (`Stat@walkSpeed` and `Stat@runSpeed`), which the GF client DataCenter
/// strips (leaving only `NpcShape` animation reference speeds). The first row (zone 0, template 0)
/// is the most common pair; other rows list only templates that differ from it.
/// Collect kill XP in the same pass, retaining shape and level for compatibility checks.
fn npc_stats(directory: &Path) -> io::Result<[Table; 2]> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("NpcData_") && name.ends_with(".xml"))
        })
        .collect();
    paths.sort();
    let mut speeds = BTreeMap::new();
    let mut experience = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let Some(zone) = root
            .attribute("huntingZoneId")
            .and_then(|z| z.trim().parse::<i32>().ok())
        else {
            continue;
        };
        for template in root.children().filter(|node| node.has_tag_name("Template")) {
            let Some(id) = template
                .attribute("id")
                .and_then(|id| id.trim().parse::<i32>().ok())
            else {
                continue;
            };
            let Some(stat) = child(template, "Stat") else {
                continue;
            };
            let speed = |name: &str| {
                stat.attribute(name)
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
                    .and_then(|text| text.parse::<f64>().ok())
                    .unwrap_or_default()
                    .round()
                    .clamp(0.0, f64::from(i16::MAX)) as i16
            };
            if template.attribute("villager") != Some("true")
                && let Some(shape) = template
                    .attribute("shapeId")
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|v| *v > 0)
                && let Some(level) = stat
                    .attribute("level")
                    .and_then(|v| v.parse::<i32>().ok())
                    .filter(|v| *v > 0)
                && let Some(exp) = stat
                    .attribute("exp")
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.0)
                && u16::try_from(zone).is_ok()
                && id > 0
            {
                experience.insert((zone, id, shape, level), exp.round() as i64);
            }
            let walk = speed("walkSpeed");
            let run = speed("runSpeed");
            speeds.insert((zone, id), (walk, run));
        }
    }
    let mut counts: BTreeMap<(i16, i16), usize> = BTreeMap::new();
    for &pair in speeds.values() {
        *counts.entry(pair).or_default() += 1;
    }
    let default = counts
        .iter()
        .max_by_key(|(pair, count)| (**count, std::cmp::Reverse(*pair)))
        .map(|(pair, _)| *pair)
        .ok_or_else(|| invalid("no NPC speeds"))?;
    let mut rows = vec![vec![
        "0".to_owned(),
        "0".to_owned(),
        default.0.to_string(),
        default.1.to_string(),
    ]];
    for ((zone, id), (walk, run)) in speeds {
        if (walk, run) != default {
            rows.push(vec![
                zone.to_string(),
                id.to_string(),
                walk.to_string(),
                run.to_string(),
            ]);
        }
    }
    Ok([
        Table {
            path: "combat/npc_speeds.tsv",
            content: tsv(
                &["hunting_zone_id", "template_id", "walk_speed", "run_speed"],
                rows,
            ),
        },
        Table {
            path: "progression/monster_exp.tsv",
            content: tsv(
                &["hunting_zone_id", "template_id", "shape_id", "level", "exp"],
                experience
                    .into_iter()
                    .map(|((zone, id, shape, level), xp)| {
                        vec![
                            zone.to_string(),
                            id.to_string(),
                            shape.to_string(),
                            level.to_string(),
                            xp.to_string(),
                        ]
                    }),
            ),
        },
    ])
}

/// `stRecoveryDelay` of player skills that spend stamina (`UserSkillData_*.xml`): how long
/// the class pool waits after the spend before it regenerates. GF strips the attribute.
/// Keyed by `(class_id, skill_id)`, with the class taken from the skill's `templateId`.
fn stamina_recovery_delays(directory: &Path) -> io::Result<Table> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("UserSkillData_") && name.ends_with(".xml"))
        })
        .collect();
    paths.sort();
    let number = |node: Node<'_, '_>, name: &str| {
        node.attribute(name)
            .and_then(|value| value.trim().parse::<i64>().ok())
            .unwrap_or(0)
    };
    let mut entries = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        for skill in document
            .root_element()
            .descendants()
            .filter(|node| node.has_tag_name("Skill"))
        {
            let delay = number(skill, "stRecoveryDelay");
            let spends_stamina = skill
                .descendants()
                .any(|node| node.has_tag_name("Cost") && number(node, "st") > 0);
            if delay <= 0 || !spends_stamina {
                continue;
            }
            let class_id = number(skill, "templateId") % 100 - 1;
            entries
                .entry((class_id, number(skill, "id")))
                .or_insert(delay);
        }
    }
    let rows = entries.into_iter().map(|((class_id, skill_id), delay)| {
        vec![
            class_id.to_string(),
            skill_id.to_string(),
            delay.to_string(),
        ]
    });
    Ok(Table {
        path: "combat/stamina_recovery_delays.tsv",
        content: tsv(&["class_id", "skill_id", "delay_ms"], rows),
    })
}

/// Flying `ProjectileSkill` launches (`UserSkillData_*.xml`) that spawn server-driven `userslug`
/// projectiles (`S_START_USER_PROJECTILE`), such as Sorcerer Arcane Pulse (`40110..40113` ->
/// `40120..40123`). Keyed by `(class_id, skill_id)`.
fn user_projectiles(directory: &Path) -> io::Result<Table> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("UserSkillData_") && name.ends_with(".xml"))
        })
        .collect();
    paths.sort();
    let mut entries = BTreeMap::new();
    for path in paths {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(class_name) = stem.split('_').nth(1) else {
            continue;
        };
        let Some(class_id) = CLASSES
            .iter()
            .position(|&name| name.eq_ignore_ascii_case(class_name))
        else {
            continue;
        };
        let text = fs::read_to_string(&path)?;
        let document = parse(text.trim_start_matches('\u{feff}'))?;
        let root = document.root_element();
        let mut slug_piercing = HashMap::new();
        for skill in root.descendants().filter(|node| node.has_tag_name("Skill")) {
            if skill.attribute("type") != Some("userslug") {
                continue;
            }
            let Some(id) = skill
                .attribute("id")
                .and_then(|id| id.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let piercing = child(skill, "Projectile")
                .and_then(|node| node.attribute("destroyWhenHit"))
                .is_some_and(|flag| flag.eq_ignore_ascii_case("false"));
            slug_piercing.insert(id, piercing);
        }
        for skill in root.descendants().filter(|node| node.has_tag_name("Skill")) {
            let Some(skill_id) = skill
                .attribute("id")
                .and_then(|id| id.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let rate = skill
                .attribute("timeRate")
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|&v| v > 0.0)
                .unwrap_or(1.0);
            let Some(targeting_list) = child(skill, "TargetingList") else {
                continue;
            };
            for targeting in targeting_list
                .children()
                .filter(|node| node.has_tag_name("Targeting"))
            {
                let delay_ms = targeting
                    .attribute("time")
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .map_or(0, |t| (t / rate).round().max(0.0) as i32);
                let Some(proj_list) = child(targeting, "ProjectileSkillList") else {
                    continue;
                };
                for proj in proj_list
                    .children()
                    .filter(|node| node.has_tag_name("ProjectileSkill"))
                {
                    if !proj
                        .attribute("flying")
                        .is_some_and(|flag| flag.eq_ignore_ascii_case("true"))
                    {
                        continue;
                    }
                    let slug_id = proj
                        .attribute("id")
                        .and_then(|v| v.trim().parse::<u32>().ok())
                        .unwrap_or(0);
                    let speed = proj
                        .attribute("flyingSpeed")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let range = proj
                        .attribute("flyingDistance")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let radius = proj
                        .attribute("areaRadius")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(45.0)
                        .max(10.0);
                    let detach_distance = proj
                        .attribute("detachDistance")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let detach_height = proj
                        .attribute("detachHeight")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    if slug_id == 0 || speed <= 0.0 || range <= 0.0 {
                        continue;
                    }
                    let piercing = slug_piercing.get(&slug_id).copied().unwrap_or(false);
                    entries.entry((class_id, skill_id)).or_insert((
                        slug_id,
                        delay_ms,
                        speed.round() as i32,
                        range.round() as i32,
                        radius.round() as i32,
                        detach_distance.round() as i32,
                        detach_height.round() as i32,
                        u8::from(piercing),
                    ));
                    break;
                }
            }
        }
    }
    let rows = entries.into_iter().map(
        |(
            (class_id, skill_id),
            (slug_id, delay_ms, speed, range, radius, detach_dist, detach_h, piercing),
        )| {
            vec![
                class_id.to_string(),
                skill_id.to_string(),
                slug_id.to_string(),
                delay_ms.to_string(),
                speed.to_string(),
                range.to_string(),
                radius.to_string(),
                detach_dist.to_string(),
                detach_h.to_string(),
                piercing.to_string(),
            ]
        },
    );
    Ok(Table {
        path: "combat/user_projectiles.tsv",
        content: tsv(
            &[
                "class_id",
                "skill_id",
                "slug_skill_id",
                "launch_delay_ms",
                "speed",
                "range",
                "radius",
                "detach_distance",
                "detach_height",
                "piercing",
            ],
            rows,
        ),
    })
}

/// Air-reaction (knockup / aerial chain) rules per `(class_id, skill_id, targeting_index)` from
/// `UserSkillData_*.xml`.
fn skill_air_reactions(directory: &Path) -> io::Result<Table> {
    let mut paths: Vec<_> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with("UserSkillData_")
                        && name.ends_with(".xml")
                        && !name.contains("EventSeed")
                })
        })
        .collect();
    paths.sort();

    // Key: (class_id, skill_id, targeting_index)
    // Value: (can_start, first_duration_ms, duration_ms, distance)
    let mut entries = BTreeMap::<(i32, u32, usize), (u8, i32, i32, i32)>::new();
    for file in paths {
        let text = fs::read_to_string(&file)?;
        let text = text.trim_start_matches('\u{feff}');
        let doc = parse(text)?;
        for skill in doc
            .root_element()
            .descendants()
            .filter(|node| node.has_tag_name("Skill"))
        {
            let Some(template_id) = skill
                .attribute("templateId")
                .and_then(|v| v.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let class_id = (template_id % 100) as i32 - 1;
            if !(0..13).contains(&class_id) {
                continue;
            }
            let Some(skill_id) = skill
                .attribute("id")
                .and_then(|v| v.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let Some(targeting_list) = child(skill, "TargetingList") else {
                continue;
            };
            for (targeting_idx, targeting) in targeting_list
                .children()
                .filter(|node| node.has_tag_name("Targeting"))
                .enumerate()
            {
                let Some(area_list) = child(targeting, "AreaList") else {
                    continue;
                };
                for area in area_list
                    .children()
                    .filter(|node| node.has_tag_name("Area"))
                {
                    let Some(reaction) = child(area, "Reaction") else {
                        continue;
                    };
                    let first_rate = reaction
                        .attribute("firstAirRate")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    let second_rate = reaction
                        .attribute("secondAirRate")
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0);
                    if first_rate <= 0.0 && second_rate <= 0.0 {
                        continue;
                    }
                    let Some(air) = child(reaction, "AirReaction") else {
                        continue;
                    };
                    let can_start = air
                        .attribute("canStart")
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
                    let duration_ms = air
                        .attribute("duration")
                        .and_then(|v| v.trim().parse::<i32>().ok())
                        .unwrap_or(0)
                        .max(0);
                    let first_duration_ms = air
                        .attribute("firstDuration")
                        .and_then(|v| v.trim().parse::<i32>().ok())
                        .unwrap_or(duration_ms)
                        .max(0);
                    let distance = air
                        .attribute("firstDistance")
                        .or_else(|| air.attribute("distance"))
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .unwrap_or(0.0)
                        .round() as i32;
                    entries
                        .entry((class_id, skill_id, targeting_idx))
                        .or_insert((
                            u8::from(can_start),
                            first_duration_ms,
                            duration_ms,
                            distance,
                        ));
                    break;
                }
            }
        }
    }

    let rows = entries.into_iter().map(
        |((class_id, skill_id, targeting), (can_start, first_dur, dur, dist))| {
            vec![
                class_id.to_string(),
                skill_id.to_string(),
                targeting.to_string(),
                can_start.to_string(),
                first_dur.to_string(),
                dur.to_string(),
                dist.to_string(),
            ]
        },
    );
    Ok(Table {
        path: "combat/skill_air_reactions.tsv",
        content: tsv(
            &[
                "class_id",
                "skill_id",
                "targeting",
                "can_start",
                "first_duration_ms",
                "duration_ms",
                "distance",
            ],
            rows,
        ),
    })
}

/// NPC air-reaction motion-1 IDs per `(hunting_zone_id, template_id)` for normal/minion NPCs
/// (`size` = small or medium, non-villager, non-boss), joined from `NpcData_*.xml` and
/// `NpcBasicAction.xml`.
fn npc_air_reactions(directory: &Path) -> io::Result<Table> {
    let basic_text = read(directory, "NpcBasicAction.xml")?;
    let basic_doc = parse(&basic_text)?;
    let mut motion_one: HashMap<u32, u32> = HashMap::new();
    for ba in basic_doc
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("BasicActions"))
    {
        let Some(id) = ba
            .attribute("id")
            .and_then(|v| v.trim().parse::<u32>().ok())
        else {
            continue;
        };
        let Some(list) = child(ba, "ReactionMotionList") else {
            continue;
        };
        if let Some(reaction_id) = list
            .children()
            .filter(|node| node.has_tag_name("ReactionMotion"))
            .find(|node| node.attribute("id").map(str::trim) == Some("1"))
            .and_then(|node| node.attribute("reaction"))
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|&id| id > 0)
        {
            motion_one.insert(id, reaction_id);
        }
    }

    let mut paths: Vec<_> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("NpcData_") && name.ends_with(".xml"))
        })
        .collect();
    paths.sort();

    let mut entries = BTreeMap::<(u16, u32), u32>::new();
    for file in paths {
        let text = fs::read_to_string(&file)?;
        let text = text.trim_start_matches('\u{feff}');
        let doc = parse(text)?;
        let root = doc.root_element();
        let Some(hz) = root
            .attribute("huntingZoneId")
            .and_then(|v| v.trim().parse::<u16>().ok())
        else {
            continue;
        };
        for tpl in root.children().filter(|node| node.has_tag_name("Template")) {
            if tpl
                .attribute("villager")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
                || tpl
                    .attribute("isBoss")
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
            {
                continue;
            }
            let size = tpl.attribute("size").map(str::trim).unwrap_or("");
            if !size.eq_ignore_ascii_case("small") && !size.eq_ignore_ascii_case("medium") {
                continue;
            }
            let Some(tid) = tpl
                .attribute("id")
                .and_then(|v| v.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let Some(basic_id) = tpl
                .attribute("basicActionId")
                .and_then(|v| v.trim().parse::<u32>().ok())
            else {
                continue;
            };
            if let Some(&reaction_id) = motion_one.get(&basic_id) {
                entries.insert((hz, tid), reaction_id);
            }
        }
    }

    let rows = entries.into_iter().map(|((hz, tid), reaction_id)| {
        vec![hz.to_string(), tid.to_string(), reaction_id.to_string()]
    });
    Ok(Table {
        path: "combat/npc_air_reactions.tsv",
        content: tsv(&["hunting_zone_id", "template_id", "reaction_id"], rows),
    })
}

/// Writes the tables under `assets/game`, or reports stale ones with `check`.
pub fn run(root: &Path, input: &Path, check: bool) -> io::Result<bool> {
    let output = root.join("assets/game");
    let mut stale = Vec::new();
    for table in generate(input)? {
        let target = output.join(table.path);
        let current = fs::read_to_string(&target)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        if current == table.content {
            continue;
        }
        if check {
            stale.push(table.path);
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, &table.content)?;
        let mut line = String::new();
        let _ = write!(line, "[datasheets] wrote {}", table.path);
        println!("{line}");
    }
    if !stale.is_empty() {
        eprintln!("stale tables: {}", stale.join(", "));
    }
    Ok(stale.is_empty())
}
