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
        path: tera_assets::tables::BOSS_GAUGE_LAYERS.path,
        content: tsv(
            &["hunting_zone_id", "template_id", "layers"],
            rows.into_iter().map(|((zone, template), layer)| {
                vec![zone.to_string(), template.to_string(), layer]
            }),
        ),
    })
}

/// Calls `visit` with the hunting zone and node of every `Template` in `NpcData_*.xml`, in file
/// name order.
fn for_each_npc_template(
    directory: &Path,
    mut visit: impl FnMut(i32, Node<'_, '_>) -> io::Result<()>,
) -> io::Result<()> {
    let paths = sheet_paths(directory, "NpcData_")?;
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
            visit(zone, template)?;
        }
    }
    Ok(())
}

fn template_id(template: Node<'_, '_>) -> Option<i32> {
    template
        .attribute("id")
        .and_then(|id| id.trim().parse::<i32>().ok())
}

/// Rows of a per-template table: first a default row (zone 0, template 0) with the most common
/// value, then only the templates that differ from it.
fn with_default_row<V: Ord + Clone>(
    values: &BTreeMap<(i32, i32), V>,
    what: &str,
    columns: impl Fn(&V) -> Vec<String>,
) -> io::Result<Vec<Vec<String>>> {
    let mut counts: BTreeMap<&V, usize> = BTreeMap::new();
    for value in values.values() {
        *counts.entry(value).or_default() += 1;
    }
    let default = counts
        .iter()
        .max_by_key(|(value, count)| (**count, std::cmp::Reverse(*value)))
        .map(|(value, _)| *value)
        .ok_or_else(|| invalid(format!("no NPC {what}")))?;
    let row = |zone: i32, id: i32, value: &V| {
        let mut row = vec![zone.to_string(), id.to_string()];
        row.extend(columns(value));
        row
    };
    let mut rows = vec![row(0, 0, default)];
    rows.extend(
        values
            .iter()
            .filter(|(_, value)| *value != default)
            .map(|(&(zone, id), value)| row(zone, id, value)),
    );
    Ok(rows)
}

/// NPC anger mode (`Anger@time`, `moveSpeedUpRate`, `clearAngerModeWhenDied` and
/// `modeOnProbabilityWhenPartyMemberDead`, and the `NpcOnly@onChangeAngerMode` skill the NPC
/// casts on entering it). GF keeps only
/// `Anger@gaugeSize`, which the runtime catalog extracts. The historical server reads `time` as
/// whole milliseconds. The first row (zone 0, template 0) is the most common value; other rows
/// list only templates that differ from it.
pub(super) fn npc_anger(directory: &Path) -> io::Result<Table> {
    let mut anger = BTreeMap::new();
    for_each_npc_template(directory, |zone, template| {
        let (Some(id), Some(node)) = (template_id(template), child(template, "Anger")) else {
            return Ok(());
        };
        let time = node
            .attribute("time")
            .and_then(|time| time.trim().parse::<f64>().ok())
            .unwrap_or_default()
            .trunc()
            .clamp(0.0, f64::from(i32::MAX)) as i32;
        let clear = node
            .attribute("clearAngerModeWhenDied")
            .is_some_and(|flag| flag.trim().eq_ignore_ascii_case("true"));
        let skill = child(template, "NpcOnly")
            .and_then(|only| only.attribute("onChangeAngerMode"))
            .and_then(|skill| skill.trim().parse::<u32>().ok())
            .unwrap_or_default();
        anger.insert(
            (zone, id),
            (
                time,
                number_or(node, "moveSpeedUpRate", 1.0)?,
                clear,
                number_or(node, "modeOnProbabilityWhenPartyMemberDead", 0.0)?,
                skill,
            ),
        );
        Ok(())
    })?;
    let rows = with_default_row(
        &anger,
        "anger",
        |(time, speed, clear, party_death, skill)| {
            vec![
                time.to_string(),
                speed.clone(),
                u8::from(*clear).to_string(),
                party_death.clone(),
                skill.to_string(),
            ]
        },
    )?;
    Ok(Table {
        path: tera_assets::tables::NPC_ANGER.path,
        content: tsv(
            &[
                "hunting_zone_id",
                "template_id",
                "time_ms",
                "move_speed_up_rate",
                "clear_when_died",
                "party_death_probability",
                "change_skill",
            ],
            rows,
        ),
    })
}

/// NPC critical stats. The first row (zone 0, template 0) is the most common value; other rows
/// list only templates that differ from it.
pub(super) fn npc_critical(directory: &Path) -> io::Result<Table> {
    let mut stats = BTreeMap::new();
    for_each_npc_template(directory, |zone, template| {
        let (Some(id), Some(critical), Some(adjust)) = (
            template_id(template),
            child(template, "Critical"),
            child(template, "CriticalAdjust"),
        ) else {
            return Ok(());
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
        Ok(())
    })?;
    let rows = with_default_row(&stats, "critical stats", Clone::clone)?;
    Ok(Table {
        path: tera_assets::tables::NPC_CRITICAL.path,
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
    let mut speeds = BTreeMap::new();
    let mut experience = BTreeMap::new();
    for_each_npc_template(directory, |zone, template| {
        let (Some(id), Some(stat)) = (template_id(template), child(template, "Stat")) else {
            return Ok(());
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
        speeds.insert((zone, id), (speed("walkSpeed"), speed("runSpeed")));
        Ok(())
    })?;
    let rows = with_default_row(&speeds, "speeds", |(walk, run)| {
        vec![walk.to_string(), run.to_string()]
    })?;
    Ok([
        Table {
            path: tera_assets::tables::NPC_SPEEDS.path,
            content: tsv(
                &["hunting_zone_id", "template_id", "walk_speed", "run_speed"],
                rows,
            ),
        },
        Table {
            path: tera_assets::tables::MONSTER_EXP.path,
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

    let reaction_text = read(directory, "NpcReactionData.xml")?;
    let reaction_doc = parse(&reaction_text)?;
    let mut stand_up_ms: HashMap<u32, u32> = HashMap::new();
    for reaction in reaction_doc
        .root_element()
        .children()
        .filter(|node| node.has_tag_name("Reaction"))
    {
        let Some(id) = reaction
            .attribute("id")
            .and_then(|v| v.trim().parse::<u32>().ok())
        else {
            continue;
        };
        let duration = child(reaction, "Action")
            .and_then(|action| child(action, "StageList"))
            .and_then(|stages| stages.children().rfind(|node| node.has_tag_name("Stage")))
            .and_then(|stage| stage.children().rfind(|node| node.has_tag_name("AnimSeq")))
            .and_then(|seq| seq.attribute("readOnlyDuration"))
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0, |v| v.round() as u32);
        stand_up_ms.insert(id, duration);
    }

    let mut entries = BTreeMap::<(u16, u32), (u32, u32)>::new();
    for_each_npc_template(directory, |zone, tpl| {
        let flag = |name: &str| {
            tpl.attribute(name)
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
        };
        let size = tpl.attribute("size").map(str::trim).unwrap_or("");
        if flag("villager")
            || flag("isBoss")
            || !size.eq_ignore_ascii_case("small") && !size.eq_ignore_ascii_case("medium")
        {
            return Ok(());
        }
        let parse = |name: &str| {
            tpl.attribute(name)
                .and_then(|v| v.trim().parse::<u32>().ok())
        };
        if let (Ok(hz), Some(tid), Some(basic_id)) =
            (u16::try_from(zone), parse("id"), parse("basicActionId"))
            && let Some(&reaction_id) = motion_one.get(&basic_id)
        {
            let stand_up = stand_up_ms.get(&reaction_id).copied().unwrap_or(0);
            entries.insert((hz, tid), (reaction_id, stand_up));
        }
        Ok(())
    })?;

    let rows = entries
        .into_iter()
        .map(|((hz, tid), (reaction_id, stand_up))| {
            vec![
                hz.to_string(),
                tid.to_string(),
                reaction_id.to_string(),
                stand_up.to_string(),
            ]
        });
    Ok(Table {
        path: tera_assets::tables::NPC_AIR_REACTIONS.path,
        content: tsv(
            &[
                "hunting_zone_id",
                "template_id",
                "reaction_id",
                "stand_up_ms",
            ],
            rows,
        ),
    })
}
