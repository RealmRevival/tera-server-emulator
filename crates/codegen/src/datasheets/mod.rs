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

mod class;
mod coverage;
mod items;
mod npc;
mod quests;
mod skills;
mod world;

use class::*;
use coverage::*;
use items::*;
use npc::*;
use quests::*;
use skills::*;
use world::*;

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

/// The `<prefix>*.xml` sheets in `directory`, sorted by name.
fn sheet_paths(directory: &Path, prefix: &str) -> io::Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(prefix) && name.ends_with(".xml"))
        })
        .collect();
    paths.sort();
    Ok(paths)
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
    tables.push(npc_anger(directory)?);
    tables.push(dungeons(directory)?);
    tables.push(dungeon_clears(directory)?);
    tables.push(user_projectiles(directory)?);
    tables.push(stamina_recovery_delays(directory)?);
    tables.push(skill_aggro(directory)?);
    tables.push(skill_air_reactions(directory)?);
    tables.push(npc_air_reactions(directory)?);
    tables.push(hunt_credit(directory)?);
    tables.push(complete_buttons(directory)?);
    tables.push(task_items(directory)?);
    tables.push(task_abnormalities(directory)?);
    tables.push(abnormality_tasks(directory)?);
    tables.push(item_sections(directory)?);
    tables.push(item_levels(directory)?);
    tables.push(merchant_items(directory)?);
    tables.push(achievement_any_condition(directory)?);
    tables.push(achievement_targets(directory)?);
    tables.push(boss_gauge_layers(directory)?);
    tables.extend(skill_links(directory)?);
    tables.push(abnormality_stack_triggers(directory)?);
    tables.extend(effect_usage(directory)?);
    tables.push(quest_task_usage(directory)?);
    Ok(tables)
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
