// SPDX-License-Identifier: AGPL-3.0-only
//! Names and descriptions of the IDs that GM commands take, for the launcher's pick lists.

use std::{collections::BTreeMap, io};

use super::{Attributes, fields, item_data::clean_tooltip, quests, rows, sheets, world_npcs};
use crate::{Document, catalog::GmName, items::ItemCatalog};

/// Longest description kept; the lists show one line per ID.
const DESCRIPTION: usize = 110;

/// Name, description and group by ID. The first text of an ID wins.
#[derive(Default)]
struct Names(BTreeMap<u32, [String; 3]>);

impl Names {
    fn add(&mut self, id: u32, name: &str, description: &str, group: &str) {
        if id > 0 {
            self.0
                .entry(id)
                .or_insert_with(|| [name.into(), description.into(), group.into()]);
        }
    }

    fn push(self, kind: &str, output: &mut Vec<GmName>) {
        for (id, [name, description, group]) in self.0 {
            output.push(entry(kind, id.to_string(), &name, &description, &group));
        }
    }
}

fn entry(kind: &str, id: String, name: &str, description: &str, group: &str) -> GmName {
    let mut text = clean_tooltip(name);
    let description = clean_tooltip(description).replace("[Effect] ", "");
    if text.is_empty() {
        text = "(no name)".into();
    }
    if !description.is_empty() && description != text {
        text.push_str(": ");
        text.extend(description.chars().take(DESCRIPTION));
        if description.chars().nth(DESCRIPTION).is_some() {
            text.push('…');
        }
    }
    if !group.is_empty() {
        text.push_str(&format!(" [{group}]"));
    }
    GmName {
        kind: kind.into(),
        id,
        text,
    }
}

/// Collects the texts of `sheet`, then the IDs of `data` that have none.
fn read(
    doc: &Document,
    kind: &str,
    (sheet, name, description): (&str, &str, &str),
    data: &str,
    group: impl Fn(&Attributes) -> String,
    output: &mut Vec<GmName>,
) -> io::Result<()> {
    let mut names = Names::default();
    rows(doc, sheet, |row| {
        names.add(
            row.number("id"),
            row.text(name),
            row.text(description),
            &group(&row),
        );
    })?;
    rows(doc, data, |row| {
        names.add(row.number("id"), row.text("name"), "", &group(&row));
    })?;
    names.push(kind, output);
    Ok(())
}

pub(crate) fn names(
    doc: &Document,
    items: &ItemCatalog,
    npcs: &world_npcs::WorldNpcs,
    quests: &BTreeMap<i32, quests::Quest>,
) -> io::Result<Vec<GmName>> {
    let mut output = Vec::new();

    let mut titles = BTreeMap::new();
    for sheet in sheets(doc, "StrSheet_Creature")? {
        for zone in doc.children(sheet)? {
            let zone_id = fields(doc, Some(zone))?.integer("id", 0);
            for row in doc.children(zone)? {
                let row = fields(doc, Some(row))?;
                let title = row.text("title");
                if !title.is_empty() {
                    titles.insert((zone_id, row.integer("templateId", 0)), title.to_owned());
                }
            }
        }
    }
    for (key, name, level, villager) in npcs.templates() {
        let title = titles.get(&key).map_or("", String::as_str);
        let description = match (villager, title.is_empty()) {
            (true, _) => title.to_owned(),
            (false, true) => format!("Lv {level}"),
            (false, false) => format!("Lv {level}, {title}"),
        };
        let group = if villager { "NPC" } else { "Monster" };
        let id = format!("{}:{}", key.0, key.1);
        output.push(entry("npc", id, name, &description, group));
    }

    let mut names = Names::default();
    rows(doc, "StrSheet_Item", |row| {
        let id = row.number("id");
        let category = items.categories.get(&id).map_or("", String::as_str);
        names.add(id, row.text("string"), row.text("toolTip"), category);
    })?;
    // Items without a name are leftovers the client never shows.
    names.0.retain(|_, [name, ..]| !name.trim().is_empty());
    names.push("item", &mut output);

    for (id, quest) in quests {
        let group = if quest.is_mission() { "Story" } else { "Zone" };
        let title = quest.title().unwrap_or_default();
        output.push(entry("quest", id.to_string(), title, "", group));
    }

    // One ID can belong to several classes, with a skill of its own in each.
    let mut skills = BTreeMap::new();
    rows(doc, "StrSheet_UserSkill", |row| {
        let (id, name) = (row.number("id"), row.text("name"));
        if id > 0 && !name.is_empty() {
            skills
                .entry((id, row.text("class").to_owned()))
                .or_insert_with(|| (name.to_owned(), row.text("tooltip").to_owned()));
        }
    })?;
    for ((id, class), (name, tooltip)) in skills {
        output.push(entry("skill", id.to_string(), &name, &tooltip, &class));
    }

    let mut buffs = BTreeMap::new();
    rows(doc, "Abnormality", |row| {
        buffs.insert(row.number("id"), row.flag("isBuff"));
    })?;
    read(
        doc,
        "abnormality",
        ("StrSheet_Abnormality", "name", "tooltip"),
        "Abnormality",
        |row| {
            match buffs.get(&row.number("id")) {
                Some(true) => "Buff",
                Some(false) => "Debuff",
                None => "Text only",
            }
            .into()
        },
        &mut output,
    )?;

    let mut classes = BTreeMap::new();
    rows(doc, "CrestData", |row| {
        classes.insert(row.number("id"), row.text("class").to_owned());
    })?;
    read(
        doc,
        "crest",
        ("StrSheet_Crest", "name", "tooltip"),
        "CrestData",
        |row| {
            classes
                .get(&row.number("id"))
                .cloned()
                .unwrap_or_else(|| "text only".into())
        },
        &mut output,
    )?;
    read(
        doc,
        "passivity",
        ("StrSheet_Passivity", "name", ""),
        "Passivity",
        // Only the rows without a player text carry the data's own columns.
        |row| match row.value("kind") {
            Some(_) => "Internal".into(),
            None => "Described".into(),
        },
        &mut output,
    )?;

    let mut names = Names::default();
    rows(doc, "StrSheet_Social", |row| {
        // Texts with a placeholder are chat lines, not emotes.
        let name = row.text("string").trim();
        if !name.is_empty() && !name.contains('{') {
            names.add(row.number("id"), name, "", "Emote");
        }
    })?;
    names.push("social", &mut output);

    // Achievements name their texts: `@Achievement:<string ID>`.
    let mut strings = BTreeMap::new();
    rows(doc, "StrSheet_Achievement", |row| {
        strings.insert(row.number("id"), row.text("string").to_owned());
    })?;
    let mut names = Names::default();
    for sheet in sheets(doc, "AchievementList")? {
        let mut pending: Vec<_> = doc.children(sheet)?.collect();
        while let Some(node) = pending.pop() {
            if doc.name(node)? != "Achievement" {
                pending.extend(doc.children(node)?);
                continue;
            }
            let row = fields(doc, Some(node))?;
            let text = |field: &str| {
                row.text(field)
                    .strip_prefix("@Achievement:")
                    .and_then(|id| strings.get(&id.trim().parse().ok()?))
                    .map_or("", String::as_str)
            };
            let group = if row.flag("active") {
                "Active"
            } else {
                "Unused"
            };
            names.add(row.number("id"), text("name"), text("description"), group);
        }
    }
    names.push("achievement", &mut output);
    Ok(output)
}
