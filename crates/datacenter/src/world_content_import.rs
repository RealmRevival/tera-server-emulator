// SPDX-License-Identifier: AGPL-3.0-only

mod aggro;
mod combat_ai;
mod dungeon_events;
mod dynamic_geo;
mod loot;
mod npc_ai;
mod phases;
mod placements;
mod quests;
mod teleports;
mod territories;
mod work;
mod xml;

use work::{import_work_effects, import_work_headings};

use quests::import_quest_tasks;

use xml::{children, descendant_text, files, integer, number, xml, xml_text};

use phases::import_phases;

use npc_ai::import_npc_ai;

use loot::import_npc_loot;

use placements::import_placements;

use territories::import_territories;

use teleports::read_teleport;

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

    let npc_ai::NpcAiRows {
        random_moves,
        balloons,
        combat_ai,
        parties,
    } = import_npc_ai(directory, &catalog)?;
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
        &ai_territories(&combat_ai),
        &mut report.dungeon_events,
    )?;

    defaults["npcPhases"] = Value::Array(phases.into_values().collect());
    defaults["npcPlacements"] = Value::Array(placements.into_values().collect());
    defaults["npcRandomMoves"] = Value::Array(random_moves);
    defaults["npcBalloons"] = Value::Array(balloons);
    defaults["lootBags"] = Value::Array(loot_bags);
    defaults["npcLoot"] = Value::Array(npc_loot);
    defaults["npcCombatAi"] = Value::Array(combat_ai);
    defaults["npcParties"] = Value::Array(parties);
    defaults["dungeonEvents"] = Value::Array(events);
    defaults["eventTerritories"] = Value::Array(event_territories);
    let (doors, shuttles) = dynamic_geo::import(directory)?;
    defaults["geoDoors"] = Value::Array(doors);
    defaults["geoShuttles"] = Value::Array(shuttles);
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

/// The territories NPC AI asks about (`IsNpcInTerritory`); their fences go out with the event
/// territories.
fn ai_territories(profiles: &[Value]) -> BTreeSet<u32> {
    fn walk(value: &Value, found: &mut BTreeSet<u32>) {
        match value {
            Value::Object(fields) => {
                if let Some(id) = fields
                    .get("npcInTerritory")
                    .and_then(|condition| condition["territory"].as_u64())
                    .and_then(|id| u32::try_from(id).ok())
                {
                    found.insert(id);
                }
                fields.values().for_each(|value| walk(value, found));
            }
            Value::Array(items) => items.iter().for_each(|value| walk(value, found)),
            _ => {}
        }
    }
    let mut found = BTreeSet::new();
    profiles
        .iter()
        .for_each(|profile| walk(profile, &mut found));
    found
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
