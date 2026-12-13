// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, hash_map::Entry},
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    QuestNpc, QuestPosition, QuestWorkObject, RuntimeCatalog, cache::read_json, distance_squared,
    runtime_extraction::read_position,
};

mod aggro;
mod combat_ai;
mod dungeon_events;

type NpcKey = (i32, i32);
type TerritorySpawns = HashMap<NpcKey, Option<Vec<(i32, i64)>>>;

#[derive(Default, Serialize)]
pub struct Report {
    added_npc_phases: usize,
    added_npc_placements: usize,
    added_npc_random_moves: usize,
    added_npc_combat_profiles: usize,
    added_perception_profiles: usize,
    added_work_effects: usize,
    added_work_headings: usize,
    skipped_npc_phases: usize,
    incompatible_work_templates: BTreeSet<i32>,
    remapped_work_windows: BTreeSet<i32>,
    unsupported_work_effects: BTreeSet<i32>,
    added_quest_movies: usize,
    added_quest_teleports: usize,
    added_quest_item_uses: usize,
    dungeon_events: dungeon_events::EventReport,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct NativeTeleport {
    id: i32,
    zone_id: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Abnormality {
    id: i32,
}

pub fn import(directory: &Path, catalog_dir: &Path, output: &Path) -> io::Result<Report> {
    let catalog = RuntimeCatalog::from_cache(catalog_dir)?;
    let mut defaults = crate::world_tables::corrections()?;
    let mut phases = index(&mut defaults, "npcPhases", npc_key);
    let mut perceptions = index(&mut defaults, "npcPerceptions", npc_key);
    let mut report = Report::default();
    let shapes = import_phases(directory, &catalog, &mut phases, &mut report)?;
    let before = perceptions.len();
    let territories = import_territories(directory, &catalog, &shapes, &mut perceptions)?;
    report.added_perception_profiles = perceptions.len() - before;

    let mut placements = index(&mut defaults, "npcPlacements", |row| {
        let coordinate = |field: &str| row[field].as_f64().unwrap_or(0.0) as i32;
        (
            (json_id(&row["huntingZoneId"]), json_id(&row["templateId"])),
            coordinate("x"),
            coordinate("y"),
        )
    });
    let before = placements.len();
    import_placements(directory, &catalog, &phases, &mut placements)?;
    report.added_npc_placements = placements.len() - before;

    let (random_moves, balloons, combat_ai) = import_npc_ai(directory, &catalog)?;
    let (npc_loot, loot_bags) = import_npc_loot(directory, &catalog)?;
    report.added_npc_random_moves = random_moves.len();
    report.added_npc_combat_profiles = combat_ai.len();
    let headings = import_work_headings(directory, &catalog)?;
    report.added_work_headings = headings.len();

    import_work_effects(
        directory,
        catalog_dir,
        &catalog,
        &shapes,
        &territories,
        &mut defaults,
        &mut report,
    )?;

    import_quest_tasks(directory, &catalog, &mut defaults, &mut report)?;
    let authored_quests: BTreeSet<i32> = defaults["instanceQuests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|quest| quest["questId"].as_i64())
        .filter_map(|id| i32::try_from(id).ok())
        .collect();
    let (events, event_territories) = dungeon_events::import(
        directory,
        &catalog,
        &authored_quests,
        &mut report.dungeon_events,
    )?;

    defaults["npcPhases"] = Value::Array(phases.into_values().collect());
    defaults["npcPlacements"] = Value::Array(placements.into_values().collect());
    defaults["npcRandomMoves"] = Value::Array(random_moves);
    defaults["npcBalloons"] = Value::Array(balloons);
    defaults["lootBags"] = Value::Array(loot_bags);
    defaults["npcLoot"] = Value::Array(npc_loot);
    defaults["npcCombatAi"] = Value::Array(combat_ai);
    defaults["dungeonEvents"] = Value::Array(events);
    defaults["eventTerritories"] = Value::Array(event_territories);
    let aggro_keys = perceptions.keys().copied().collect();
    defaults["npcAggro"] = Value::Array(aggro::import(directory, &shapes, &aggro_keys)?);
    defaults["npcPerceptions"] = Value::Array(perceptions.into_values().collect());
    defaults["workHeadings"] = Value::Array(headings);
    shorten_f32(&mut defaults);
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        serde_json::to_writer_pretty(&mut writer, &defaults)?;
        writeln!(writer)?;
        writer.flush()?;
    }
    temp.persist(output).map_err(|error| error.error)?;
    Ok(report)
}

fn import_work_effects(
    directory: &Path,
    catalog_dir: &Path,
    catalog: &RuntimeCatalog,
    shapes: &HashMap<NpcKey, i32>,
    territories: &TerritorySpawns,
    defaults: &mut Value,
    report: &mut Report,
) -> io::Result<()> {
    let native_zones: HashMap<_, _> =
        read_json::<Vec<NativeTeleport>>(&catalog_dir.join("teleports.json"))?
            .into_iter()
            .map(|entry| (entry.id, entry.zone_id))
            .collect();
    let abnormalities: HashSet<_> =
        read_json::<Vec<Abnormality>>(&catalog_dir.join("abnormalities.json"))?
            .into_iter()
            .map(|entry| entry.id)
            .collect();
    let mut effects = index(defaults, "workEffects", |row| json_id(&row["templateId"]));
    let mut teleports = index(defaults, "teleports", |row| json_id(&row["id"]));
    let teleport_text = xml_text(&directory.join("TeleportData.xml"))?;
    let teleport_doc = xml(&teleport_text, &directory.join("TeleportData.xml"))?;
    let mut destinations = HashMap::new();
    for row in teleport_doc
        .descendants()
        .filter(|row| row.has_tag_name("Teleport"))
    {
        let id = integer(row, "uniqueId");
        destinations
            .entry(id)
            .and_modify(|row| *row = None)
            .or_insert(Some(row));
    }

    let work_path = directory.join("WorkObjectData.xml");
    let work_text = xml_text(&work_path)?;
    let work_doc = xml(&work_text, &work_path)?;
    for row in work_doc
        .descendants()
        .filter(|row| row.has_tag_name("WorkObject"))
    {
        let id = integer(row, "templateId");
        let Some(work) = catalog
            .work_object(id)
            .filter(|_| !effects.contains_key(&id))
        else {
            continue;
        };
        let groups: Vec<_> = children(row, "WorkGroup").collect();
        if !groups
            .iter()
            .any(|&group| children(group, "Work").next().is_some())
        {
            continue;
        }
        if work.quest_id != integer(row, "isForQuestId") {
            report.incompatible_work_templates.insert(id);
            continue;
        }
        let window = (integer(row, "firstTaskId"), integer(row, "lastTaskId"));
        if window != (work.first_task, work.last_task) {
            if !matches_renumbering(directory, catalog, work, window)? {
                report.incompatible_work_templates.insert(id);
                continue;
            }
            report.remapped_work_windows.insert(id);
        }
        let Some((effect, teleport)) =
            read_effect(work, &groups, &abnormalities, territories, shapes, catalog)
        else {
            report.unsupported_work_effects.insert(id);
            continue;
        };
        if teleport > 0 && !teleports.contains_key(&teleport) {
            let Some(destination) = destinations
                .get(&teleport)
                .and_then(|row| *row)
                .and_then(|row| read_teleport(row, &native_zones))
            else {
                report.incompatible_work_templates.insert(id);
                continue;
            };
            teleports.insert(teleport, destination);
        }
        effects.insert(id, effect);
        report.added_work_effects += 1;
    }

    defaults["workEffects"] = Value::Array(effects.into_values().collect());
    defaults["teleports"] = Value::Array(teleports.into_values().collect());

    Ok(())
}

fn import_work_headings(directory: &Path, catalog: &RuntimeCatalog) -> io::Result<Vec<Value>> {
    let mut matched = BTreeMap::<(i32, usize), (QuestPosition, Option<i16>)>::new();
    for (_, path) in files(directory, "WorkObjectTerritory_")? {
        let text = xml_text(&path)?;
        let doc = xml(&text, &path)?;
        for row in doc
            .descendants()
            .filter(|row| row.has_tag_name("WorkObject"))
        {
            let template_id = integer(row, "templateId");
            let Some(work) = catalog.work_object(template_id) else {
                continue;
            };
            let Some(position) = row
                .attribute("pos")
                .and_then(|pos| read_position(&mut pos.split(',')))
            else {
                continue;
            };
            let Some(degrees) = number(row.attribute("dir")) else {
                continue;
            };
            let mut candidates = work.locations.iter().enumerate().filter(|(_, location)| {
                distance_squared([location.x, location.y, location.z], position) <= 25.0
            });
            let (Some((index, &location)), None) = (candidates.next(), candidates.next()) else {
                continue;
            };
            let heading = packed_heading(degrees);
            matched
                .entry((template_id, index))
                .and_modify(|(_, existing)| {
                    if *existing != Some(heading) {
                        *existing = None;
                    }
                })
                .or_insert((location, Some(heading)));
        }
    }
    Ok(matched
        .into_iter()
        .filter_map(|((id, _), (pos, heading))| {
            Some(json!({"templateId": id, "position": pos, "heading": heading?}))
        })
        .collect())
}

fn index<K: Ord>(
    defaults: &mut Value,
    field: &str,
    key: impl Fn(&Value) -> K,
) -> BTreeMap<K, Value> {
    defaults[field]
        .take()
        .as_array_mut()
        .expect("world content defaults")
        .drain(..)
        .map(|row| (key(&row), row))
        .collect()
}

fn json_id(value: &Value) -> i32 {
    value.as_i64().expect("ID in world content defaults") as i32
}

fn npc_key(row: &Value) -> NpcKey {
    (
        json_id(&row["npc"]["huntingZoneId"]),
        json_id(&row["npc"]["templateId"]),
    )
}

fn npc_json((zone, id): NpcKey) -> Value {
    json!({ "huntingZoneId": zone, "templateId": id })
}

/// Historical task bodies for tasks GF ships without a kind. Movie, teleport and item-use tasks
/// map onto existing kinds and become `instanceQuests` stages; a stage already in the defaults
/// for the same task wins. Other historical task types need new task kinds and are left out.
fn import_quest_tasks(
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

/// Trimmed, non-empty text of the first `name` element under `parent`.
fn descendant_text<'a>(parent: Option<Node<'a, '_>>, name: &str) -> Option<&'a str> {
    parent?
        .descendants()
        .find(|child| child.has_tag_name(name))?
        .text()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// Writes numbers that are exact binary32 values with their shortest binary32 spelling
/// (`0.8` instead of `0.800000011920929`). The datasheets hold these as 32-bit floats and the
/// server reads them back as 32-bit floats, so only the text changes.
fn shorten_f32(value: &mut Value) {
    match value {
        Value::Number(number) => {
            if let Some(wide) = number.as_f64().filter(|_| number.is_f64()) {
                let narrow = wide as f32;
                if f64::from(narrow) == wide
                    && let Ok(short) = narrow.to_string().parse::<f64>()
                    && let Some(short) = serde_json::Number::from_f64(short)
                {
                    *number = short;
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(shorten_f32),
        Value::Object(fields) => fields.values_mut().for_each(shorten_f32),
        _ => {}
    }
}

fn files(directory: &Path, prefix: &str) -> io::Result<Vec<(i32, PathBuf)>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        let Some(zone) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix(prefix))
            .and_then(|name| name.strip_suffix(".xml"))
            .and_then(|id| id.parse().ok())
        else {
            continue;
        };
        paths.push((zone, path));
    }
    paths.sort_by(|(_, a), (_, b)| a.cmp(b));
    Ok(paths)
}

fn xml_text(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    let text = if let Some(data) = bytes
        .strip_prefix(&[0xff, 0xfe])
        .or_else(|| bytes.strip_prefix(&[0xfe, 0xff]))
    {
        if !data.len().is_multiple_of(2) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Incomplete UTF-16 in {}", path.display()),
            ));
        }
        let decode = if bytes[0] == 0xff {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let units: Vec<_> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| decode(pair))
            .collect();
        String::from_utf16(&units).map_err(io::Error::other)?
    } else {
        let data = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        String::from_utf8(data.to_vec()).map_err(io::Error::other)?
    };
    Ok(text)
}

fn xml<'a>(text: &'a str, path: &Path) -> io::Result<Document<'a>> {
    Document::parse(text).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {error}", path.display()),
        )
    })
}

fn children<'a, 'input>(
    node: Node<'a, 'input>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children()
        .filter(move |child| child.has_tag_name(name))
}

fn integer(row: Node, name: &str) -> i32 {
    row.attribute(name)
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

fn number(text: Option<&str>) -> Option<f32> {
    text?.trim().parse::<f32>().ok().filter(|n| n.is_finite())
}

fn packed_heading(degrees: f32) -> i16 {
    ((degrees.rem_euclid(360.0) / 360.0 * 65536.0) as i32) as i16
}

fn certain(row: Node) -> bool {
    row.attribute("prob")
        .is_none_or(|prob| number(Some(prob)) == Some(1.0))
}

fn npc((zone, id): NpcKey) -> Option<QuestNpc> {
    Some(QuestNpc {
        hunting_zone_id: zone.try_into().ok()?,
        template_id: id.try_into().ok()?,
    })
}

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

fn import_phases(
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
            // appear task and stay through the hide task. Marker 599:205 has the window 1..2
            // and Tiaran's Root is the objective of 59901 task 2; 599:196 (2..3) and 599:197
            // (8..9) likewise mark the work objects of 59902 tasks 3 and 9.
            let marker = row.attribute("race") == Some("marker") && hide.1 > 0;
            if inclusive || marker || hide_after {
                phase["hideAfterTask"] = json!(true);
            }
            if marker && !inclusive && appear.1 > 0 {
                phase["appearAfterTask"] = json!(true);
            }
            phases.insert(key, phase);
            report.added_npc_phases += 1;
        }
    }
    Ok(shapes)
}

/// Reads each template's peace-state `RandomMove` from its AI (`NpcData@aiid` into
/// `AIData_<zone>`): wandering distance, radius, probabilities and social motions.
fn import_npc_ai(
    directory: &Path,
    catalog: &RuntimeCatalog,
) -> io::Result<(Vec<Value>, Vec<Value>, Vec<Value>)> {
    let mut moves = Vec::new();
    let mut balloons = Vec::new();
    let mut fights = Vec::new();
    for (zone, path) in files(directory, "NpcData_")? {
        let ai_path = directory.join(format!("AIData_{zone}.xml"));
        if !ai_path.exists() {
            continue;
        }
        let ai_text = xml_text(&ai_path)?;
        let ai_doc = xml(&ai_text, &ai_path)?;
        let moves_path = directory.join(format!("ActiveMove_{zone}.xml"));
        let active_moves = if moves_path.exists() {
            let text = xml_text(&moves_path)?;
            combat_ai::active_moves(xml(&text, &moves_path)?.root_element())
        } else {
            HashMap::new()
        };
        let mut peace = HashMap::new();
        let mut peace_balloons = HashMap::new();
        let mut combat = HashMap::new();
        for ai in children(ai_doc.root_element(), "Ai") {
            let ai_id = integer(ai, "id");
            if let Some(profile) = combat_ai::read(ai, &active_moves) {
                combat.insert(ai_id, profile);
            }
            let Some(state) = children(ai, "PeaceState").next() else {
                continue;
            };
            let value = |row: Node, field| {
                row.attribute(field)
                    .and_then(|text| text.trim().parse::<f64>().ok())
                    .filter(|value| value.is_finite())
                    .unwrap_or(0.0)
            };
            let msg_prob = value(state, "msgProb");
            let msg_interval = value(state, "msgInterval");
            if msg_prob > 0.0
                && msg_interval > 0.0
                && let Some(raw) = state.attribute("popupMsg")
            {
                let messages: Vec<i32> = raw
                    .split(',')
                    .filter_map(|part| part.trim().parse::<i32>().ok())
                    .filter(|&id| id > 0)
                    .collect();
                if !messages.is_empty() {
                    peace_balloons.insert(
                        ai_id,
                        json!({
                            "intervalMs": msg_interval as u64,
                            "probability": msg_prob,
                            "messages": messages,
                        }),
                    );
                }
            }
            let Some(random) = children(state, "RandomMove").next() else {
                continue;
            };
            let (move_probability, social_probability) =
                (value(random, "probMove"), value(random, "probSocial"));
            let interval = value(state, "checkInterval");
            if move_probability <= 0.0 && social_probability <= 0.0 || interval <= 0.0 {
                continue;
            }
            let socials: Vec<_> = children(random, "Social")
                .map(|social| integer(social, "motionId"))
                .filter(|&id| id > 0)
                .collect();
            peace.insert(
                ai_id,
                json!({
                    "checkIntervalMs": interval as u64,
                    "moveProbability": move_probability,
                    "socialProbability": social_probability,
                    "minDistance": value(random, "moveMinDistance"),
                    "maxDistance": value(random, "moveMaxDistance"),
                    "radius": value(random, "moveRadius"),
                    "socials": socials,
                }),
            );
        }
        // Territory rows may override the template AI and pin the NPC in peace.
        let mut placed = HashMap::<i32, (HashSet<i32>, bool)>::new();
        let territory = directory.join(format!("TerritoryData_{zone}.xml"));
        if territory.exists() {
            let text = xml_text(&territory)?;
            for row in xml(&text, &territory)?
                .descendants()
                .filter(|row| row.has_tag_name("Npc"))
            {
                let entry = placed.entry(integer(row, "npcTemplateId")).or_default();
                if let Some(ai) = row.attribute("ai").and_then(|id| id.trim().parse().ok()) {
                    entry.0.insert(ai);
                }
                entry.1 |= row
                    .attribute("peaceStateNoMoving")
                    .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            }
        }
        let source = xml_text(&path)?;
        for row in children(xml(&source, &path)?.root_element(), "Template") {
            let key = (zone, integer(row, "id"));
            let Some(template) = npc(key).and_then(|npc| catalog.combat.npc(npc)) else {
                continue;
            };
            let (ais, pinned) = placed.remove(&key.1).unwrap_or_default();
            let ai = if ais.len() == 1 {
                ais.into_iter().next()
            } else {
                row.attribute("aiid")
                    .and_then(|id| id.trim().parse::<i32>().ok())
            };
            let is_object_npc = row
                .attribute("isObjectNpc")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            if !is_object_npc && let Some(spec) = ai.and_then(|id| peace.get(&id)) {
                let mut entry = spec.clone();
                entry["npc"] = npc_json(key);
                if pinned {
                    entry["moveProbability"] = json!(0.0);
                }
                moves.push(entry);
            }
            // Zero on a placement leaves the template's speech profile in effect.
            let speaker = ai
                .filter(|id| *id != 0)
                .unwrap_or_else(|| integer(row, "aiid"));
            if !is_object_npc && let Some(spec) = peace_balloons.get(&speaker) {
                let mut entry = spec.clone();
                entry["npc"] = npc_json(key);
                balloons.push(entry);
            }
            if let Some(profile) = ai.and_then(|id| combat.get(&id))
                && let Some(profile) =
                    combat_ai::compatible(profile, catalog.combat.npc_attack_skills(template.key))
            {
                let mut entry = serde_json::to_value(profile)?;
                entry["npc"] = npc_json(key);
                fights.push(entry);
            }
        }
    }
    Ok((moves, balloons, fights))
}

/// Imports monster loot (`GoldBag` and `ItemBag`) from `CompensationData/ECompensation_*.xml`.
///
/// Returns the per-NPC rows and the shared item lists they reference: thousands of NPCs repeat
/// a few hundred lists (whole gear sets), so each distinct list is stored once in `lootBags`
/// and an NPC bag keeps only its drop chance and the list ID.
fn import_npc_loot(
    directory: &Path,
    catalog: &RuntimeCatalog,
) -> io::Result<(Vec<Value>, Vec<Value>)> {
    const GOLD_ITEM_ID: u32 = 20_000_000;
    let comp_dir = directory.join("CompensationData");
    if !comp_dir.is_dir() {
        return Ok((Vec::new(), Vec::new()));
    }
    // Probabilities are fractions of one; keep the smallest positive chance at one basis point.
    let chance = |row: Node, field: &str| -> u32 {
        row.attribute(field)
            .and_then(|text| text.trim().parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0)
            .map_or(0, |value| {
                (value * 10_000.0).round().clamp(1.0, 10_000.0) as u32
            })
    };
    let amounts = |row: Node| {
        let min = integer(row, "min").max(1);
        (min, integer(row, "max").max(min))
    };
    let mut lists: HashMap<String, u32> = HashMap::new();
    let mut loot_bags = Vec::new();
    let mut intern = |items: Vec<Value>| -> u32 {
        let items = Value::Array(items);
        let next = loot_bags.len() as u32 + 1;
        let id = *lists.entry(items.to_string()).or_insert(next);
        if id == next {
            loot_bags.push(json!({ "id": id, "items": items }));
        }
        id
    };
    let mut rows = Vec::new();
    for (zone, path) in files(&comp_dir, "ECompensation_")? {
        let source = xml_text(&path)?;
        let doc = xml(&source, &path)?;
        for comp in children(doc.root_element(), "Compensation") {
            let key = (zone, integer(comp, "npcTemplateId"));
            if npc(key).is_none_or(|npc_key| catalog.combat.npc(npc_key).is_none()) {
                continue;
            }
            let mut bags = Vec::new();
            for gold in children(comp, "GoldBag") {
                let chance_bp = chance(gold, "probability");
                if chance_bp == 0 {
                    continue;
                }
                let (min, max) = amounts(gold);
                let bag = intern(vec![json!({
                    "itemId": GOLD_ITEM_ID,
                    "minAmount": min,
                    "maxAmount": max,
                    "weightBp": 10_000_u32,
                })]);
                bags.push(json!({ "chanceBp": chance_bp, "bag": bag }));
            }
            for item_bag in children(comp, "ItemBag") {
                let chance_bp = chance(item_bag, "probability");
                if chance_bp == 0 {
                    continue;
                }
                let items: Vec<Value> = children(item_bag, "Item")
                    .filter_map(|item| {
                        let item_id = integer(item, "templateId");
                        let weight_bp = chance(item, "probability");
                        let (min, max) = amounts(item);
                        (item_id > 0 && weight_bp > 0).then(|| {
                            json!({
                                "itemId": item_id,
                                "minAmount": min,
                                "maxAmount": max,
                                "weightBp": weight_bp,
                            })
                        })
                    })
                    .collect();
                if !items.is_empty() {
                    let bag = intern(items);
                    bags.push(json!({ "chanceBp": chance_bp, "bag": bag }));
                }
            }
            if !bags.is_empty() {
                rows.push(json!({ "npc": npc_json(key), "bags": bags }));
            }
        }
    }
    Ok((rows, loot_bags))
}

/// Places quest-phased NPCs (such as the floating objective markers) whose spawn the client
/// DataCenter does not list, using the historical territory position, height offset and heading.
fn import_placements(
    directory: &Path,
    catalog: &RuntimeCatalog,
    phases: &BTreeMap<NpcKey, Value>,
    placements: &mut BTreeMap<(NpcKey, i32, i32), Value>,
) -> io::Result<()> {
    let mut known = HashSet::new();
    let mut continents = HashMap::<i32, HashMap<i32, usize>>::new();
    for (continent, spawn) in catalog.combat.all_spawns() {
        let key = (
            i32::from(spawn.npc.hunting_zone_id),
            spawn.npc.template_id as i32,
        );
        known.insert(key);
        *continents
            .entry(key.0)
            .or_default()
            .entry(continent)
            .or_default() += 1;
    }
    for (zone, path) in files(directory, "TerritoryData_")? {
        // The client lists each hunting zone's spawns under one continent in practice.
        let Some(continent) = continents.get(&zone).and_then(|counts| {
            counts
                .iter()
                .max_by_key(|&(id, count)| (*count, -*id))
                .map(|(&id, _)| id)
        }) else {
            continue;
        };
        let source = xml_text(&path)?;
        let doc = xml(&source, &path)?;
        for row in doc.descendants().filter(|row| row.has_tag_name("Npc")) {
            let key = (zone, integer(row, "npcTemplateId"));
            if !phases.contains_key(&key)
                || known.contains(&key)
                || npc(key).is_none_or(|npc| catalog.combat.npc(npc).is_none())
                || integer(row, "spawnCount") != 1
            {
                continue;
            }
            let Some([x, y, z]) = row
                .attribute("pos")
                .and_then(|pos| read_position(&mut pos.split(',')))
            else {
                continue;
            };
            let z = z + number(row.attribute("offsetZ")).unwrap_or(0.0);
            let degrees = number(row.attribute("dir")).unwrap_or(0.0);
            let heading = packed_heading(degrees);
            placements.insert(
                (key, x as i32, y as i32),
                json!({
                    "continentId": continent,
                    "huntingZoneId": key.0,
                    "templateId": key.1,
                    "x": x,
                    "y": y,
                    "z": z,
                    "heading": heading,
                }),
            );
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
struct Perception {
    alert_radius: i64,
    alert_angle: i64,
    view_radius: i64,
    view_angle: i64,
    aggressive: bool,
    leash_range: i64,
}

fn import_territories(
    directory: &Path,
    catalog: &RuntimeCatalog,
    shapes: &HashMap<NpcKey, i32>,
    perceptions: &mut BTreeMap<NpcKey, Value>,
) -> io::Result<TerritorySpawns> {
    let mut territories = HashMap::new();
    let mut profiles = HashMap::<_, HashSet<Perception>>::new();
    for (zone, path) in files(directory, "TerritoryData_")? {
        let source = xml_text(&path)?;
        let doc = xml(&source, &path)?;
        for row in doc.descendants().filter(|row| row.has_tag_name("Npc")) {
            let key = (zone, integer(row, "npcTemplateId"));
            // Villagers matter only when they fight: guards and quest companions placed with
            // `isAggressiveMonster` attack hostile NPCs inside their view radius.
            let fights = row
                .attribute("isAggressiveMonster")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            if perceptions.contains_key(&key)
                || !npc(key)
                    .and_then(|npc| catalog.combat.npc(npc))
                    .is_some_and(|template| {
                        (!template.is_villager || fights)
                            && template.shape_id > 0
                            && shapes.get(&key).is_some_and(|&shape| {
                                i64::from(shape) == i64::from(template.shape_id)
                            })
                    })
            {
                continue;
            }
            // Perception uses binary32 at runtime. Compare the rounded integers
            // before deciding whether placements agree on one profile.
            let rounded = |field| integer(row, field) as f32 as i64;
            profiles.entry(key).or_default().insert(Perception {
                alert_radius: rounded("alertRadius"),
                alert_angle: rounded("alertAngle"),
                view_radius: rounded("viewRadius"),
                view_angle: rounded("viewAngle"),
                aggressive: row
                    .attribute("isAggressiveMonster")
                    .is_some_and(|value| value.eq_ignore_ascii_case("true")),
                leash_range: rounded("returnDistance"),
            });
        }
        for row in doc
            .descendants()
            .filter(|row| row.has_tag_name("Territory"))
        {
            match territories.entry((zone, integer(row, "id"))) {
                Entry::Occupied(mut entry) => {
                    entry.insert(None);
                }
                Entry::Vacant(entry) => {
                    let mut counts = Vec::<(i32, i64)>::new();
                    for child in row.descendants().filter(|child| child.has_tag_name("Npc")) {
                        let id = integer(child, "npcTemplateId");
                        let count = i64::from(integer(child, "spawnCount"));
                        if let Some((_, total)) = counts.iter_mut().find(|(other, _)| *other == id)
                        {
                            *total += count;
                        } else {
                            counts.push((id, count));
                        }
                    }
                    entry.insert(Some(counts));
                }
            }
        }
    }
    for (key, profiles) in profiles {
        if profiles.len() == 1
            && let Some(profile) = profiles.into_iter().next()
            && profile.leash_range > 0
            && (profile.alert_radius > 0 || profile.aggressive && profile.view_radius > 0)
        {
            perceptions.insert(
                key,
                json!({"npc": npc_json(key), "shapeId": shapes[&key], "perception": profile}),
            );
        }
    }
    Ok(territories)
}

fn matches_renumbering(
    directory: &Path,
    catalog: &RuntimeCatalog,
    work: &QuestWorkObject,
    (first, last): (i32, i32),
) -> io::Result<bool> {
    if first <= 0 || last.checked_sub(first) != work.last_task.checked_sub(work.first_task) {
        return Ok(false);
    }
    let Some(quest) = catalog.quest(work.quest_id) else {
        return Ok(false);
    };
    let mut targets = quest
        .tasks
        .iter()
        .filter(|task| task.work_object_ids().any(|id| id == work.template_id));
    let Some(target) = targets.next() else {
        return Ok(false);
    };
    if targets.next().is_some() || !(work.first_task..=work.last_task).contains(&target.id) {
        return Ok(false);
    }
    let path = directory
        .join("QuestData")
        .join(format!("{:06}.quest", work.quest_id));
    let text = match xml_text(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let reference = work.template_id.to_string();
    let parsed = xml(&text, &path)?;
    let mut tasks = parsed.descendants().filter(|row| {
        row.has_tag_name("Task")
            && row
                .descendants()
                .any(|id| id.has_tag_name("오브젝트Id") && id.text() == Some(&reference))
    });
    let local_id = tasks
        .next()
        .and_then(|row| children(row, "Header").next())
        .and_then(|header| children(header, "Id").next())
        .and_then(|id| id.text())
        .and_then(|id| id.trim().parse::<i32>().ok());
    Ok(tasks.next().is_none()
        && local_id.is_some_and(|id| {
            (first..=last).contains(&id) && id - first == target.id - work.first_task
        }))
}

fn read_effect(
    work: &QuestWorkObject,
    groups: &[Node],
    abnormalities: &HashSet<i32>,
    territories: &TerritorySpawns,
    shapes: &HashMap<NpcKey, i32>,
    catalog: &RuntimeCatalog,
) -> Option<(Value, i32)> {
    let mut effect = json!({
        "templateId": work.template_id, "questId": work.quest_id,
        "firstTask": work.first_task, "lastTask": work.last_task,
    });
    let mut teleport = 0;
    let mut items = Vec::new();
    let mut outcomes = Vec::new();
    let mut total = 0.0;
    let deterministic = groups.len() == 1 && certain(groups[0]);
    for &group in groups {
        let weight = match group.attribute("prob") {
            Some(prob) => number(Some(prob))?,
            None => 1.0,
        };
        if weight <= 0.0 || weight > 1.0 {
            return None;
        }
        let mut spawns = Vec::new();
        let mut area = Vec::new();
        for row in children(group, "Work") {
            if !certain(row) {
                return None;
            }
            match row.attribute("type") {
                Some("teleport")
                    if deterministic && teleport == 0 && integer(row, "teleportId") > 0 =>
                {
                    teleport = integer(row, "teleportId");
                    effect["teleportId"] = json!(teleport);
                    let script = integer(row, "pcDespawnScriptId");
                    if script > 0 {
                        effect["departureScriptId"] = json!(script);
                    }
                }
                Some("item") if deterministic => {
                    let id = integer(row, "itemId");
                    let amount = integer(row, "amountMin");
                    if id <= 0 || amount <= 0 || amount != integer(row, "amountMax") {
                        return None;
                    }
                    items.push(json!({"itemId": id, "amount": amount}));
                }
                Some("npc") => spawns.extend(read_spawns(row, territories, shapes, catalog)?),
                Some("abnormality") => {
                    let id = integer(row, "abnormalityId");
                    let radius = number(row.attribute("maxRadius"))?;
                    if id <= 0 || !abnormalities.contains(&id) || radius <= 0.0 {
                        return None;
                    }
                    area.push(json!({"id": id, "radius": radius}));
                }
                _ => return None,
            }
        }
        if !spawns.is_empty() || !area.is_empty() {
            total += weight;
            outcomes.push(json!({"probability": weight, "spawns": spawns, "abnormalities": area}));
        }
    }
    if total > 1.00001 || teleport == 0 && items.is_empty() && outcomes.is_empty() {
        return None;
    }
    effect["grantItems"] = json!(items);
    effect["outcomes"] = json!(outcomes);
    Some((effect, teleport))
}

fn read_spawns(
    row: Node,
    territories: &TerritorySpawns,
    shapes: &HashMap<NpcKey, i32>,
    catalog: &RuntimeCatalog,
) -> Option<Vec<Value>> {
    let (zone, territory) = (integer(row, "huntingZoneId"), integer(row, "territoryId"));
    let (min, max) = (
        number(row.attribute("distMin"))?,
        number(row.attribute("distMax"))?,
    );
    if zone <= 0 || territory <= 0 || min < 0.0 || max < min {
        return None;
    }
    let counts = territories.get(&(zone, territory))?.as_ref()?;
    if counts.is_empty() {
        return None;
    }
    counts.iter().map(|&(id, count)| {
        let key = (zone, id);
        let template = catalog.combat.npc(npc(key)?)?;
        if !(1..=64).contains(&count) || i64::from(*shapes.get(&key)?) != i64::from(template.shape_id) { return None }
        Some(json!({"npc": npc_json(key), "count": count, "minDistance": min, "maxDistance": max}))
    }).collect()
}

fn read_teleport(row: Node, native_zones: &HashMap<i32, i32>) -> Option<Value> {
    let (id, zone) = (integer(row, "uniqueId"), integer(row, "continentId"));
    if zone <= 0 || native_zones.get(&id).is_some_and(|native| *native != zone) {
        return None;
    }
    let mut position = row.attribute("pos")?.split(',');
    let (x, y, z) = (
        number(position.next())?,
        number(position.next())?,
        number(position.next())?,
    );
    if position.next().is_some() {
        return None;
    }
    let mut teleport =
        json!({"id": id, "zoneId": zone, "destination": {"zoneId": zone, "x": x, "y": y, "z": z}});
    if let Some(degrees) = number(row.attribute("dir")) {
        teleport["heading"] = json!(((degrees % 360.0 * (65536.0 / 360.0)) as i32) as i16);
    }
    Some(teleport)
}
