// SPDX-License-Identifier: AGPL-3.0-only

mod items;
mod quests;
mod services;
mod skills;
mod world;

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    io::{self, BufRead, BufReader},
    path::Path,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Manifest,
    integrity::{invalid, open, read_json},
};
use crate::{
    ItemCatalog, PlayerSkill, QuestNpc, QuestWorkObject,
    cache::{QuestCollectionEntry, QuestItemAmount, SkillGrant},
    combat::NpcSkillGroup,
    items::{EquipmentStats, ITEM_METADATA_FILE},
};

#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(untagged)]
pub(crate) enum Key {
    Id(i64),
    Pair([i64; 2]),
}

fn id(value: impl Into<i64>) -> Key {
    Key::Id(value.into())
}

fn pair(first: impl Into<i64>, second: impl Into<i64>) -> Key {
    Key::Pair([first.into(), second.into()])
}

fn npc_key(npc: QuestNpc) -> Key {
    pair(npc.hunting_zone_id, npc.template_id)
}

#[derive(Serialize)]
pub(crate) struct MissingReference {
    pub(super) table: &'static str,
    record: Key,
    field: &'static str,
    pub(crate) target_table: &'static str,
    pub(crate) target: Key,
}

type Keys = HashSet<Key>;

struct Table<'a> {
    directory: &'a Path,
    name: &'static str,
    expected: usize,
}

impl Table<'_> {
    fn count(&self, actual: usize) -> io::Result<()> {
        count(self.name, self.expected, actual)
    }

    fn json<T: serde::de::DeserializeOwned>(&self) -> io::Result<Vec<T>> {
        let rows: Vec<_> = read_json(self.directory, self.name)?;
        self.count(rows.len())?;
        Ok(rows)
    }

    fn unique(&self, keys: &mut Keys, key: Key) -> io::Result<()> {
        if !keys.insert(key) {
            return Err(invalid(format!(
                "{}: duplicate key {}",
                self.name,
                serde_json::to_string(&key)?
            )));
        }
        Ok(())
    }

    fn ids(&self, field: &'static str) -> io::Result<Keys> {
        let rows = self.json::<Value>()?;
        let mut keys = Keys::with_capacity(rows.len());
        for row in rows {
            self.unique(&mut keys, id(integer(self.name, &row, field)?))?;
        }
        Ok(keys)
    }
}

fn count(label: &str, expected: usize, actual: usize) -> io::Result<()> {
    if actual != expected {
        return Err(invalid(format!(
            "{label}: expected {expected} records, found {actual}"
        )));
    }
    Ok(())
}

fn integer(file: &str, row: &Value, field: &str) -> io::Result<i64> {
    row.get(field)
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid(format!("{file}: {field} must be an integer")))
}

fn tsv<const N: usize>(
    table: &Table<'_>,
    header: &str,
    mut inspect: impl FnMut([&str; N]) -> io::Result<()>,
) -> io::Result<()> {
    let reader = BufReader::new(open(table.directory, table.name)?);
    let mut lines = reader.lines();
    if lines
        .next()
        .transpose()?
        .as_deref()
        .map(|line| line.trim_start_matches('\u{feff}'))
        != Some(header)
    {
        return Err(invalid(format!("{}: invalid TSV header", table.name)));
    }
    let mut count = 0;
    for (index, line) in lines.enumerate() {
        let line = line?;
        let columns = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| {
                invalid(format!(
                    "{}: invalid column count on line {}",
                    table.name,
                    index + 2
                ))
            })?;
        inspect(columns)
            .map_err(|error| invalid(format!("{}:{}: {error}", table.name, index + 2)))?;
        count += 1;
    }
    table.count(count)
}

fn number<T: std::str::FromStr>(field: &str, value: &str) -> io::Result<T> {
    value
        .parse()
        .map_err(|_| invalid(format!("invalid {field}")))
}

fn reference(
    output: &mut Vec<MissingReference>,
    (table, record, field): (&'static str, Key, &'static str),
    (target_table, target, keys): (&'static str, Key, &Keys),
) {
    if !keys.contains(&target) {
        output.push(MissingReference {
            table,
            record,
            field,
            target_table,
            target,
        });
    }
}

struct Index {
    npcs: Keys,
    items: Keys,
    quests: Keys,
    collections: Keys,
    work: Keys,
    teleports: Keys,
    abnormalities: Keys,
}

pub(super) fn inspect(directory: &Path, manifest: &Manifest) -> io::Result<Vec<MissingReference>> {
    let mut findings = Vec::new();
    let npcs = world::check(directory, manifest, &mut findings)?;
    let items = items::check(directory, manifest, &mut findings)?;
    let mut index = Index {
        npcs,
        items,
        quests: Keys::new(),
        collections: Keys::new(),
        work: Keys::new(),
        teleports: Table {
            directory,
            name: "teleports.json",
            expected: manifest.teleports,
        }
        .ids("Id")?,
        abnormalities: service(directory, manifest, "abnormalities", "abnormalities.json")?
            .ids("Id")?,
    };
    skills::check(directory, manifest, &index.npcs, &mut findings)?;
    quests::check(directory, manifest, &mut index, &mut findings)?;
    services::check(directory, manifest, &index, &mut findings)?;
    findings.sort_by_key(|row| {
        (
            row.table,
            row.record,
            row.field,
            row.target_table,
            row.target,
        )
    });
    findings.dedup_by_key(|row| {
        (
            row.table,
            row.record,
            row.field,
            row.target_table,
            row.target,
        )
    });
    Ok(findings)
}

fn service<'a>(
    directory: &'a Path,
    manifest: &Manifest,
    name: &str,
    file: &'static str,
) -> io::Result<Table<'a>> {
    let expected = *manifest
        .service_tables
        .get(name)
        .ok_or_else(|| invalid(format!("Manifest is missing the {name} row count")))?;
    Ok(Table {
        directory,
        name: file,
        expected,
    })
}
