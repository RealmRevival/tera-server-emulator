// SPDX-License-Identifier: AGPL-3.0-only

//! World content as normalized TSV tables (`assets/world`).
//!
//! `import-world-content` produces one JSON document with a section per kind of rule. Each
//! section becomes a table with one column per field:
//!
//! - nested objects spread into dotted columns (`npc.huntingZoneId`, `flee.distance`);
//! - a list of objects becomes a child table named `<table>_<field>`, whose `@parent` column
//!   holds the 1-based row of the parent, while the parent keeps the count in `<field>[]`;
//! - a list of plain values (`socials`) and an empty list or object stay as a JSON cell.
//!
//! Each cell holds the field's JSON value and an empty cell is an absent field, so the tables
//! convert back to exactly the same document. The three per-NPC sections repeat a few hundred
//! profiles across thousands of NPCs: their profiles are stored once in
//! `<section>_profiles.tsv`, and `<section>.tsv` maps each NPC to its profile.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, hash_map::Entry},
    fs, io,
    path::Path,
};

use serde_json::{Map, Value};

/// Every section, in document order, and whether its rows share profiles.
pub const SECTIONS: &[(&str, bool)] = &[
    ("openingQuests", false),
    ("instanceQuests", false),
    ("npcPhases", false),
    ("npcPlacements", false),
    ("npcPatrols", false),
    ("npcPerceptions", true),
    ("npcAggro", true),
    ("npcRandomMoves", true),
    ("npcBalloons", true),
    ("lootBags", false),
    ("npcLoot", true),
    ("npcCombatAi", true),
    ("dungeonEvents", false),
    ("eventTerritories", false),
    ("teleports", false),
    ("workVisuals", false),
    ("workEffects", false),
    ("workHeadings", false),
];

/// Fields that identify the NPC of a profiled row rather than its profile.
const ROW_KEYS: &[&str] = &["npc", "shapeId"];
const PROFILE: &str = "profile";
const PARENT: &str = "@parent";
const COUNT: &str = "[]";

/// Every `assets/world/*.tsv`, listed by the build script.
const EMBEDDED: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/world_tables.rs"));

type Row = Map<String, Value>;
type Source<'a> = &'a dyn Fn(&str) -> io::Result<Option<String>>;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn child_name(table: &str, path: &str) -> String {
    format!("{table}_{}", path.replace('.', "_"))
}

/// Tables being written: rows in order, keyed by table name.
#[derive(Default)]
struct Writer {
    tables: BTreeMap<String, Vec<Row>>,
}

impl Writer {
    /// Adds `objects` to `table`, splitting lists of objects into child tables.
    fn add(&mut self, table: &str, objects: Vec<Row>) {
        let start = self.tables.get(table).map_or(0, Vec::len);
        let mut children: BTreeMap<String, Vec<Row>> = BTreeMap::new();
        let mut flat_rows = Vec::with_capacity(objects.len());
        for (index, object) in objects.into_iter().enumerate() {
            let mut flat = Row::new();
            spread(&mut flat, &mut children, "", object, start + index + 1);
            flat_rows.push(flat);
        }
        self.tables
            .entry(table.to_owned())
            .or_default()
            .extend(flat_rows);
        for (path, rows) in children {
            self.add(&child_name(table, &path), rows);
        }
    }
}

fn spread(
    flat: &mut Row,
    children: &mut BTreeMap<String, Vec<Row>>,
    prefix: &str,
    object: Row,
    row_number: usize,
) {
    for (key, value) in object {
        let path = format!("{prefix}{key}");
        match value {
            Value::Object(inner) if !inner.is_empty() => {
                spread(flat, children, &format!("{path}."), inner, row_number);
            }
            Value::Array(items) if !items.is_empty() && items.iter().all(Value::is_object) => {
                flat.insert(format!("{path}{COUNT}"), Value::from(items.len()));
                let rows = children.entry(path).or_default();
                for item in items {
                    if let Value::Object(mut child) = item {
                        child.insert(PARENT.to_owned(), Value::from(row_number));
                        rows.push(child);
                    }
                }
            }
            other => {
                flat.insert(path, other);
            }
        }
    }
}

fn table_text(rows: &[Row]) -> io::Result<String> {
    let columns: BTreeSet<&str> = rows
        .iter()
        .flat_map(|row| row.keys().map(String::as_str))
        .collect();
    let columns: Vec<&str> = columns.into_iter().collect();
    let mut text = columns.join("\t");
    text.push('\n');
    for row in rows {
        let cells = columns
            .iter()
            .map(|column| {
                row.get(*column)
                    .map_or(Ok(String::new()), serde_json::to_string)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let line = cells.join("\t");
        if line.contains('\n') {
            return Err(invalid("a world-content value contains a line break"));
        }
        text.push_str(&line);
        text.push('\n');
    }
    Ok(text)
}

fn parse_table(name: &str, text: &str) -> io::Result<Vec<Row>> {
    let mut lines = text.lines();
    let header: Vec<&str> = lines
        .next()
        .unwrap_or_default()
        .split('\t')
        .filter(|column| !column.is_empty())
        .collect();
    lines
        .enumerate()
        .filter(|(_, line)| !line.is_empty())
        .map(|(index, line)| {
            let cells: Vec<&str> = line.split('\t').collect();
            if cells.len() != header.len() {
                return Err(invalid(format!(
                    "{name}.tsv:{}: {} cells for {} columns",
                    index + 2,
                    cells.len(),
                    header.len()
                )));
            }
            let mut row = Row::new();
            for (column, cell) in header.iter().zip(cells) {
                if cell.is_empty() {
                    continue;
                }
                let value = serde_json::from_str(cell)
                    .map_err(|error| invalid(format!("{name}.tsv:{}: {error}", index + 2)))?;
                row.insert((*column).to_owned(), value);
            }
            Ok(row)
        })
        .collect()
}

/// Inserts `value` at the dotted `path` of `object`.
fn insert_path(object: &mut Row, path: &str, value: Value) {
    match path.split_once('.') {
        None => {
            object.insert(path.to_owned(), value);
        }
        Some((key, rest)) => {
            let entry = object
                .entry(key.to_owned())
                .or_insert_with(|| Value::Object(Row::new()));
            if let Value::Object(inner) = entry {
                insert_path(inner, rest, value);
            }
        }
    }
}

/// Reads `table` and its child tables back into objects.
fn load(source: Source, table: &str) -> io::Result<Vec<Row>> {
    let Some(text) = source(table)? else {
        return Ok(Vec::new());
    };
    let rows = parse_table(table, &text)?;
    let lists: BTreeSet<String> = rows
        .iter()
        .flat_map(|row| row.keys())
        .filter_map(|column| column.strip_suffix(COUNT).map(str::to_owned))
        .collect();
    let mut children: HashMap<String, HashMap<usize, Vec<Row>>> = HashMap::new();
    for path in &lists {
        let name = child_name(table, path);
        let mut grouped: HashMap<usize, Vec<Row>> = HashMap::new();
        for mut child in load(source, &name)? {
            let parent = child
                .remove(PARENT)
                .and_then(|parent| parent.as_u64())
                .and_then(|parent| usize::try_from(parent).ok())
                .ok_or_else(|| invalid(format!("{name}.tsv: row without {PARENT}")))?;
            grouped.entry(parent).or_default().push(child);
        }
        children.insert(path.clone(), grouped);
    }
    rows.into_iter()
        .enumerate()
        .map(|(index, row)| {
            let mut object = Row::new();
            for (column, value) in row {
                if let Some(path) = column.strip_suffix(COUNT) {
                    let items = children
                        .get_mut(path)
                        .and_then(|grouped| grouped.remove(&(index + 1)))
                        .unwrap_or_default();
                    if Some(items.len() as u64) != value.as_u64() {
                        return Err(invalid(format!(
                            "{table}.tsv:{}: {path} expects {value} child rows, found {}",
                            index + 2,
                            items.len()
                        )));
                    }
                    let items = items.into_iter().map(Value::Object).collect();
                    insert_path(&mut object, path, Value::Array(items));
                } else {
                    insert_path(&mut object, &column, value);
                }
            }
            Ok(object)
        })
        .collect()
}

fn entries(document: &Value, section: &str) -> io::Result<Vec<Row>> {
    match document.get(section) {
        None => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_object()
                    .cloned()
                    .ok_or_else(|| invalid(format!("{section} holds a non-object entry")))
            })
            .collect(),
        Some(_) => Err(invalid(format!("{section} is not an array"))),
    }
}

/// Writes `document` as tables into `directory`, replacing its existing tables, and returns
/// `(table, rows)` for each file.
pub fn write(document: &Value, directory: &Path) -> io::Result<Vec<(String, usize)>> {
    let known: BTreeSet<&str> = SECTIONS.iter().map(|(name, _)| *name).collect();
    if let Some(object) = document.as_object()
        && let Some(unknown) = object.keys().find(|key| !known.contains(key.as_str()))
    {
        return Err(invalid(format!(
            "unknown world-content section `{unknown}`"
        )));
    }
    let mut writer = Writer::default();
    for &(section, profiled) in SECTIONS {
        let rows = entries(document, section)?;
        if !profiled {
            writer.tables.entry(section.to_owned()).or_default();
            writer.add(section, rows);
            continue;
        }
        let mut profiles: Vec<Row> = Vec::new();
        let mut ids: HashMap<String, usize> = HashMap::new();
        let mut mapping = Vec::with_capacity(rows.len());
        for row in rows {
            let (mut key, body): (Row, Row) = row
                .into_iter()
                .partition(|(field, _)| ROW_KEYS.contains(&field.as_str()));
            let id = match ids.entry(serde_json::to_string(&body)?) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    profiles.push(body);
                    *entry.insert(profiles.len())
                }
            };
            key.insert(PROFILE.to_owned(), Value::from(id));
            mapping.push(key);
        }
        let profiles = profiles
            .into_iter()
            .enumerate()
            .map(|(index, mut body)| {
                body.insert(PROFILE.to_owned(), Value::from(index + 1));
                body
            })
            .collect();
        let profile_table = format!("{section}_profiles");
        writer.tables.entry(profile_table.clone()).or_default();
        writer.add(&profile_table, profiles);
        writer.tables.entry(section.to_owned()).or_default();
        writer.add(section, mapping);
    }
    fs::create_dir_all(directory)?;
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "tsv") {
            fs::remove_file(path)?;
        }
    }
    let mut written = Vec::new();
    for (name, rows) in &writer.tables {
        fs::write(directory.join(format!("{name}.tsv")), table_text(rows)?)?;
        written.push((name.clone(), rows.len()));
    }
    Ok(written)
}

/// Rebuilds the world-content document from tables that `source` returns by name.
pub fn read(source: impl Fn(&str) -> io::Result<Option<String>>) -> io::Result<Value> {
    let source: Source = &source;
    let mut document = Row::new();
    for &(section, profiled) in SECTIONS {
        if source(section)?.is_none() {
            continue;
        }
        let rows = load(source, section)?;
        let items: Vec<Value> = if profiled {
            let profiles = load(source, &format!("{section}_profiles"))?;
            let bodies: HashMap<u64, Row> = profiles
                .into_iter()
                .map(|mut body| {
                    let id = body
                        .remove(PROFILE)
                        .and_then(|id| id.as_u64())
                        .ok_or_else(|| invalid(format!("{section}_profiles.tsv: no profile ID")))?;
                    Ok((id, body))
                })
                .collect::<io::Result<_>>()?;
            rows.into_iter()
                .map(|mut row| {
                    let body = row
                        .remove(PROFILE)
                        .and_then(|id| id.as_u64())
                        .and_then(|id| bodies.get(&id))
                        .ok_or_else(|| invalid(format!("{section}.tsv: unknown profile")))?;
                    row.extend(body.clone());
                    Ok(Value::Object(row))
                })
                .collect::<io::Result<_>>()?
        } else {
            rows.into_iter().map(Value::Object).collect()
        };
        document.insert(section.to_owned(), Value::Array(items));
    }
    Ok(Value::Object(document))
}

/// Reads the tables from a directory.
pub fn read_dir(directory: &Path) -> io::Result<Value> {
    read(
        |name| match fs::read_to_string(directory.join(format!("{name}.tsv"))) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        },
    )
}

/// The tables tracked in `assets/world`, compiled into the binary.
pub fn embedded() -> io::Result<Value> {
    read(|name| {
        Ok(EMBEDDED
            .iter()
            .find(|(table, _)| *table == name)
            .map(|(_, text)| (*text).to_owned()))
    })
}

/// Curated inputs for regeneration only. The server uses the complete world tables.
pub(crate) fn corrections() -> io::Result<Value> {
    const TABLES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/world_corrections.rs"));
    read(|name| {
        Ok(TABLES
            .iter()
            .find(|(table, _)| *table == name)
            .map(|(_, text)| (*text).to_owned()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({
            "npcPhases": [
                {"npc": {"huntingZoneId": 827, "templateId": 233}, "shapeId": 531037,
                 "hide": {"questId": 59905, "taskId": 2}, "hideAfterTask": true},
                {"npc": {"huntingZoneId": 828, "templateId": 101}, "shapeId": 531110,
                 "appear": {"questId": 59906, "taskId": 1}}
            ],
            "npcRandomMoves": [
                {"npc": {"huntingZoneId": 1, "templateId": 1}, "radius": 1000.0, "socials": [1, 2]},
                {"npc": {"huntingZoneId": 1, "templateId": 2}, "radius": 1000.0, "socials": [1, 2]},
                {"npc": {"huntingZoneId": 1, "templateId": 3}, "radius": 500.0, "socials": []}
            ],
            "npcCombatAi": [
                {"npc": {"huntingZoneId": 2, "templateId": 1}, "flee": null, "attacks": [
                    {"id": 101, "action": {"skill": 1101}, "conditions": [], "probability": 0.25},
                    {"id": 102, "action": {"skill": 1102}, "probability": 0.5, "conditions": [
                        {"healthBelow": 0.5}, {"targetWithin": 120.0}]}
                ]},
                {"npc": {"huntingZoneId": 2, "templateId": 2}, "flee": {"distance": 300.0},
                 "attacks": [{"id": 1, "action": {"flee": true}, "conditions": []}]}
            ],
            "instanceQuests": [
                {"questId": 59906, "entrance": {"zoneId": 9828, "x": 1.0}, "stages": [
                    {"taskId": 1, "area": {"territoryId": 7, "fence": [{"x": 1.0}, {"x": 2.0}]}},
                    {"taskId": 5, "encounterSpawns": [{"npc": {"huntingZoneId": 828, "templateId": 5000}}]}
                ]},
                {"questId": 59909, "stages": [{"taskId": 4,
                 "destination": {"zoneId": 5, "x": 29295.0}, "arrivalHeading": 7281}]}
            ],
            "workEffects": [{"templateId": 1, "grantItems": [],
                "outcomes": [{"probability": 1.0, "abnormalities": [], "spawns": [{"count": 1}]}]}]
        })
    }

    fn with_all_sections(mut document: Value) -> Value {
        for &(section, _) in SECTIONS {
            document
                .as_object_mut()
                .unwrap()
                .entry(section)
                .or_insert_with(|| json!([]));
        }
        document
    }

    #[test]
    fn tables_round_trip_with_child_tables_and_shared_profiles() {
        let directory = tempfile::tempdir().unwrap();
        let written = write(&sample(), directory.path()).unwrap();
        let rows = |name: &str| {
            written
                .iter()
                .find(|(table, _)| table == name)
                .map(|(_, rows)| *rows)
        };
        assert_eq!(rows("npcRandomMoves"), Some(3));
        assert_eq!(rows("npcRandomMoves_profiles"), Some(2));
        assert_eq!(rows("npcCombatAi_profiles_attacks"), Some(3));
        assert_eq!(rows("npcCombatAi_profiles_attacks_conditions"), Some(2));
        assert_eq!(rows("instanceQuests_stages"), Some(3));
        assert_eq!(rows("instanceQuests_stages_area_fence"), Some(2));
        assert_eq!(rows("workEffects_outcomes_spawns"), Some(1));
        let attacks =
            fs::read_to_string(directory.path().join("npcCombatAi_profiles_attacks.tsv")).unwrap();
        assert!(
            attacks.starts_with("@parent\taction.flee\taction.skill\tconditions\tconditions[]")
        );
        assert_eq!(
            read_dir(directory.path()).unwrap(),
            with_all_sections(sample())
        );
    }

    #[test]
    fn rewriting_removes_tables_that_no_longer_exist() {
        let directory = tempfile::tempdir().unwrap();
        write(&sample(), directory.path()).unwrap();
        write(&json!({}), directory.path()).unwrap();
        assert!(
            !directory
                .path()
                .join("workEffects_outcomes_spawns.tsv")
                .exists()
        );
        assert_eq!(
            read_dir(directory.path()).unwrap(),
            with_all_sections(json!({}))
        );
    }

    #[test]
    fn unknown_sections_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        assert!(write(&json!({"npcSomething": []}), directory.path()).is_err());
    }

    #[test]
    fn compiled_world_includes_each_curated_rule() {
        let world = embedded().unwrap();
        let curated = corrections().unwrap();
        assert_eq!(curated.as_object().unwrap().len(), 9);
        for (section, rows) in curated.as_object().unwrap() {
            for row in rows.as_array().unwrap() {
                let present = world[section].as_array().unwrap().iter().any(|candidate| {
                    if section != "instanceQuests" {
                        return candidate == row;
                    }
                    row.as_object().unwrap().iter().all(|(field, value)| {
                        if field == "stages" {
                            candidate[field].as_array().is_some_and(|stages| {
                                value
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .all(|stage| stages.contains(stage))
                            })
                        } else {
                            candidate[field] == *value
                        }
                    })
                });
                assert!(present, "Missing correction in {section}: {row}");
            }
        }
    }

    #[test]
    fn embedded_tables_parse() {
        let world = embedded().unwrap();
        assert!(world["npcBalloons"].as_array().unwrap().iter().any(|rule| {
            rule["npc"]["huntingZoneId"] == 827
                && rule["npc"]["templateId"] == 239
                && rule["messages"][0] == 827005
        }));
        assert_eq!(world.as_object().unwrap().len(), SECTIONS.len());
    }
}
