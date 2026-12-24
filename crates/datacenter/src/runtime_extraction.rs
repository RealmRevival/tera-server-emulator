// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap},
    io,
};

use crate::{Document, Element, Value, cache::SkillGrant};

mod abnormalities;
mod adventure_coins;
mod boxes;
mod cards;
pub(crate) mod character_services;
pub(crate) mod combat_skills;
mod companion_growth;
mod conversions;
mod cubes;
mod dungeon_matching;
mod ep;
pub(crate) mod field_coverage;
mod gear;
pub(crate) mod gm_names;
pub(crate) mod item_data;
mod npc_flights;
mod option_changes;
mod quest_geography;
pub(crate) mod quest_objects;
pub(crate) mod quests;
pub(crate) mod reference_sources;
mod reputations;
pub(crate) mod travel;
mod vanguard;
pub(crate) mod world_npcs;
pub(crate) mod world_services;

struct Attributes(Vec<(String, Value)>);

impl Attributes {
    fn value(&self, name: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    }

    fn number(&self, name: &str) -> u32 {
        match self.value(name) {
            Some(Value::Integer(number)) => (*number as i32).max(0) as u32,
            Some(Value::Text(text)) => text.parse().unwrap_or_default(),
            _ => 0,
        }
    }

    fn text(&self, name: &str) -> &str {
        match self.value(name) {
            Some(Value::Text(text)) => text,
            _ => "",
        }
    }

    fn flag(&self, name: &str) -> bool {
        match self.value(name) {
            Some(Value::Bool(value)) => *value,
            Some(Value::Integer(number)) => *number != 0,
            Some(Value::Text(text)) => text == "1" || text.eq_ignore_ascii_case("true"),
            _ => false,
        }
    }

    fn authored_flag(&self, name: &str) -> bool {
        matches!(self.value(name), Some(Value::Bool(true)))
    }

    fn integer(&self, name: &str, fallback: i32) -> i32 {
        match self.value(name) {
            Some(Value::Integer(value)) => *value as i32,
            Some(Value::Text(text)) => text.trim().parse().unwrap_or(fallback),
            _ => fallback,
        }
    }

    /// Numeric attribute stored as an integer, a float or decimal text.
    fn decimal(&self, name: &str) -> Option<f64> {
        match self.value(name)? {
            Value::Integer(value) => Some(f64::from(*value)),
            Value::Float(value) => Some(f64::from(*value)),
            Value::Text(text) => text.trim().parse().ok(),
            _ => None,
        }
        .filter(|value: &f64| value.is_finite())
    }

    /// A number with all its digits, however it is stored; 0 when it is none.
    fn precise(&self, name: &str) -> f64 {
        let value = match self.value(name) {
            Some(Value::Text(text)) => text.trim().parse().unwrap_or(0.0),
            Some(Value::Integer(value)) => f64::from(*value as i32),
            // 1.05 and not 1.0499999523.
            Some(Value::Float(value)) => value.to_string().parse().unwrap_or(0.0),
            _ => 0.0,
        };
        if value.is_finite() { value } else { 0.0 }
    }

    fn float(&self, name: &str, fallback: f32) -> f32 {
        match self.value(name) {
            Some(Value::Float(value)) => *value,
            Some(Value::Integer(value)) => *value as f32,
            _ => fallback,
        }
    }
}

fn fields(doc: &Document, row: Option<Element<'_>>) -> io::Result<Attributes> {
    Ok(Attributes(
        row.map(|row| doc.attributes(row))
            .transpose()?
            .unwrap_or_default(),
    ))
}

fn first_child<'a>(
    doc: &'a Document,
    parent: Option<Element<'a>>,
    name: &str,
) -> io::Result<Option<Element<'a>>> {
    if let Some(parent) = parent {
        for child in doc.children(parent)? {
            if doc.name(child)? == name {
                return Ok(Some(child));
            }
        }
    }
    Ok(None)
}

fn sheets<'a>(doc: &'a Document, name: &str) -> io::Result<Vec<Element<'a>>> {
    let mut matching = Vec::new();
    for sheet in doc.children(doc.root()?)? {
        if doc.name(sheet)? == name {
            matching.push(sheet);
        }
    }
    Ok(matching)
}

fn rows(doc: &Document, sheet_name: &str, mut visit: impl FnMut(Attributes)) -> io::Result<()> {
    for sheet in sheets(doc, sheet_name)? {
        for entry in doc.children(sheet)? {
            visit(fields(doc, Some(entry))?);
        }
    }
    Ok(())
}

pub(crate) fn read_position<'a>(parts: &mut impl Iterator<Item = &'a str>) -> Option<[f32; 3]> {
    let mut position = [0.0; 3];
    for coordinate in &mut position {
        let value = parts.next()?.trim().parse::<f32>().ok()?;
        if !value.is_finite() {
            return None;
        }
        *coordinate = value;
    }
    Some(position)
}

pub(crate) fn class_index(class: &str) -> Option<i32> {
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
    CLASSES
        .iter()
        .position(|name| class.eq_ignore_ascii_case(name))
        .map(|index| index as i32)
}

pub(crate) fn race_index(race: &str) -> Option<i32> {
    Some(match race.to_ascii_lowercase().as_str() {
        "human" => 0,
        "highelf" => 1,
        "aman" => 2,
        "castanic" => 3,
        "popori" | "elin" => 4,
        "baraka" => 5,
        _ => return None,
    })
}

pub(crate) fn gender_index(gender: &str) -> Option<i32> {
    Some(match gender.to_ascii_lowercase().as_str() {
        "male" => 0,
        "female" => 1,
        _ => return None,
    })
}

fn selector(row: &Attributes) -> Option<(i32, i32, i32)> {
    let class = row.text("class").trim();
    let class = if class.eq_ignore_ascii_case("common") {
        -1
    } else {
        class_index(class)?
    };
    let race = row.text("race").trim();
    let gender = if race.eq_ignore_ascii_case("elin") {
        1
    } else {
        gender_index(row.text("gender").trim()).unwrap_or(-1)
    };
    let race = race_index(race).unwrap_or(-1);
    Some((class, race, gender))
}

pub(crate) fn skills(doc: &Document) -> io::Result<HashMap<i32, Vec<SkillGrant>>> {
    // Value: (required_level, auto_learn, cost, prev_skill_id)
    let mut grants = BTreeMap::<_, (i32, bool, u32, u64)>::new();
    let mut record = |(class, race, gender),
                      id,
                      active,
                      level: i32,
                      auto_learn: bool,
                      cost: u32,
                      prev_skill_id: u64| {
        if id != 0 {
            let level = level.max(1);
            grants
                .entry((class, id, active, race, gender))
                .and_modify(|saved| {
                    saved.0 = saved.0.min(level);
                    if auto_learn {
                        saved.1 = true;
                        saved.2 = 0;
                    } else if !saved.1 {
                        if cost > 0 && saved.2 == 0 {
                            saved.2 = cost;
                        }
                        if prev_skill_id != 0 && saved.3 == 0 {
                            saved.3 = prev_skill_id;
                        }
                    }
                })
                .or_insert((
                    level,
                    auto_learn,
                    if auto_learn { 0 } else { cost },
                    prev_skill_id,
                ));
        }
    };
    rows(doc, "DefaultSkillSet", |row| {
        if let Some(selection) = selector(&row) {
            for (field, active) in [("activeSkillIdList", true), ("passiveSkillIdList", false)] {
                for id in row
                    .text(field)
                    .split(';')
                    .filter_map(|id| id.trim().parse::<u64>().ok())
                {
                    record(selection, id, active, 1, true, 0, 0);
                }
            }
        }
    })?;
    rows(doc, "SkillGetConList", |row| {
        if let Some((class, race, gender)) = selector(&row)
            && (class >= 0 || race >= 0)
        {
            let is_active = row.flag("isActive");
            // Passives of a system that enhances Slayers and Archers, which the server does not
            // know: nobody learns them. Some repeat others that are learned.
            if !is_active && row.text("learnType").trim() == "classEnhance" {
                return;
            }
            let level = row.number("level") as i32;
            let cost = row.number("cost");
            let prev_skill_id = u64::from(row.number("prevSkillId"));
            let starting_level = if class == 8 { 50 } else { 1 };
            // The GF client DataCenter strips DefaultSkillSet.passiveSkillIdList, so
            // starting racial/class passives only appear in SkillGetConList with
            // cost=0 and learnType="npc".
            let auto_learn = row.text("learnType").trim().eq_ignore_ascii_case("level")
                || (!is_active && cost == 0 && prev_skill_id == 0 && level <= starting_level);
            record(
                (class, race, gender),
                u64::from(row.number("skillId")),
                is_active,
                level,
                auto_learn,
                cost,
                prev_skill_id,
            );
        }
    })?;
    let mut skills = HashMap::<_, Vec<_>>::new();
    for (
        (class, skill_id, is_active, race, gender),
        (required_level, auto_learn, cost, prev_skill_id),
    ) in grants
    {
        skills.entry(class).or_default().push(SkillGrant {
            skill_id,
            is_active,
            race,
            gender,
            required_level,
            auto_learn,
            cost,
            prev_skill_id,
        });
    }
    for class_skills in skills.values_mut() {
        class_skills.sort_by_key(|skill| (skill.required_level, skill.skill_id));
    }
    Ok(skills)
}
