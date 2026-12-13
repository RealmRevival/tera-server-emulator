// SPDX-License-Identifier: AGPL-3.0-only
//! NPC tables: critical stats, combat stats, air reactions and boss gauges.

use super::*;

/// HP bar count of each boss gauge (`BossGage.xml`). GF keeps the boss list but drops `layer`;
/// a boss without its own value inherits the `Default` row.
pub(super) fn boss_gauge_layers(directory: &Path) -> io::Result<Table> {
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

/// NPC critical stats. The first row (zone 0, template 0) is the most common value; other rows
/// list only templates that differ from it.
pub(super) fn npc_critical(directory: &Path) -> io::Result<Table> {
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
pub(super) fn npc_stats(directory: &Path) -> io::Result<[Table; 2]> {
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

/// NPC air-reaction motion-1 IDs per `(hunting_zone_id, template_id)` for normal/minion NPCs
/// (`size` = small or medium, non-villager, non-boss), joined from `NpcData_*.xml` and
/// `NpcBasicAction.xml`.
pub(super) fn npc_air_reactions(directory: &Path) -> io::Result<Table> {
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
