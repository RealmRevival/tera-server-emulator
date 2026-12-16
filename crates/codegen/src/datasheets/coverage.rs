// SPDX-License-Identifier: AGPL-3.0-only
//! Coverage tables: authored effect and quest task usage, and abnormality stack triggers.

use super::*;

/// How often each abnormality and passivity effect type is authored, for the weighted coverage
/// bars of `tera-codegen progress`.
pub(super) fn effect_usage(directory: &Path) -> io::Result<[Table; 2]> {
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
            path: tera_assets::tables::ABNORMALITY_EFFECTS.path,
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
            path: tera_assets::tables::PASSIVITY_EFFECTS.path,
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
pub(super) fn quest_task_usage(directory: &Path) -> io::Result<Table> {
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
        path: tera_assets::tables::QUEST_TASKS.path,
        content: tsv(
            &["kind", "tasks"],
            kinds
                .into_iter()
                .map(|(kind, count)| vec![kind, count.to_string()]),
        ),
    })
}

pub(super) fn abnormality_stack_triggers(directory: &Path) -> io::Result<Table> {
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
        path: tera_assets::tables::ABNORMALITY_STACK_TRIGGERS.path,
        content: tsv(
            &["stack_id", "trigger_id", "threshold", "trigger_no_refresh"],
            rules,
        ),
    })
}
