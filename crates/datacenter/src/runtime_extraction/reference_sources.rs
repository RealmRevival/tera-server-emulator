// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
};

use serde::Serialize;

use super::{combat_skills, fields, quest_objects, rows, sheets};
use crate::{
    Document,
    catalog::references::{Key, MissingReference},
};

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum SourceStatus {
    Absent,
    Present,
    NotInspected,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum ProjectionGap {
    OutsidePlayerTemplateRange,
    NoUsableWorkObjectPlacement,
    WorkObjectNotQuestOwned,
}

#[derive(Serialize)]
struct Finding<'a> {
    #[serde(flatten)]
    reference: &'a MissingReference,
    source_status: SourceStatus,
    source_sheets: &'static [&'static str],
    #[serde(skip_serializing_if = "Option::is_none")]
    projection_gap: Option<ProjectionGap>,
}

#[derive(Serialize)]
pub(crate) struct Report<'a> {
    datacenter_revision: u32,
    totals: BTreeMap<SourceStatus, usize>,
    references: Vec<Finding<'a>>,
}

pub(crate) fn report<'a>(
    doc: &Document,
    references: &'a [MissingReference],
) -> io::Result<Report<'a>> {
    let mut targets = BTreeMap::<_, HashSet<_>>::new();
    for reference in references {
        targets
            .entry(reference.target_table)
            .or_default()
            .insert(reference.target);
    }
    let sources = targets
        .into_iter()
        .map(|(target, wanted)| Ok((target, source_keys(doc, target, &wanted)?)))
        .collect::<io::Result<HashMap<_, _>>>()?;
    let mut totals = BTreeMap::new();
    let mut findings = Vec::with_capacity(references.len());
    for reference in references {
        let sources = &sources[reference.target_table];
        let found = sources.keys.get(&reference.target);
        let source_status = if sources.sheets.is_empty() {
            SourceStatus::NotInspected
        } else if found.is_some() {
            SourceStatus::Present
        } else {
            SourceStatus::Absent
        };
        *totals.entry(source_status).or_default() += 1;
        findings.push(Finding {
            reference,
            source_status,
            source_sheets: sources.sheets,
            projection_gap: found.copied().flatten(),
        });
    }
    Ok(Report {
        datacenter_revision: doc.version,
        totals,
        references: findings,
    })
}

struct Sources {
    sheets: &'static [&'static str],
    keys: HashMap<Key, Option<ProjectionGap>>,
}

fn source_keys(doc: &Document, target: &str, wanted: &HashSet<Key>) -> io::Result<Sources> {
    let mut keys = HashMap::new();
    let mut record = |key, gap: Option<ProjectionGap>| {
        if wanted.contains(&key) {
            keys.entry(key)
                .and_modify(|saved| {
                    if gap.is_none() {
                        *saved = None;
                    }
                })
                .or_insert(gap);
        }
    };
    let names: &'static [&'static str] = match target {
        "npcs.tsv" => {
            for sheet in sheets(doc, "NpcData")? {
                let zone = i64::from(fields(doc, Some(sheet))?.integer("huntingZoneId", 0));
                for row in doc.children(sheet)? {
                    let id = i64::from(fields(doc, Some(row))?.integer("id", 0));
                    record(Key::Pair([zone, id]), None);
                }
            }
            &["NpcData"]
        }
        "player skill IDs" | "player_skills.json" => {
            for sheet in sheets(doc, "SkillData")? {
                if fields(doc, Some(sheet))?.integer("huntingZoneId", 0) != 0 {
                    continue;
                }
                for row in doc.children(sheet)? {
                    let attrs = fields(doc, Some(row))?;
                    let id = i64::from(attrs.integer("id", 0));
                    let template = i64::from(attrs.integer("templateId", 0));
                    let key = if target == "player skill IDs" {
                        Key::Id(id)
                    } else {
                        Key::Pair([template, id])
                    };
                    let gap = (!combat_skills::is_player_skill(template as u32, id as u32))
                        .then_some(ProjectionGap::OutsidePlayerTemplateRange);
                    record(key, gap);
                }
            }
            &["SkillData"]
        }
        "quests.json" => {
            for sheet in sheets(doc, "Quest")? {
                let id = fields(doc, Some(sheet))?.integer("id", 0);
                record(Key::Id(i64::from(id)), None);
            }
            &["Quest"]
        }
        "work_objects.json" => {
            let positions = quest_objects::object_positions(doc, "StrSheet_WorkObjectLoc")?;
            rows(doc, "WorkObjectData", |row| {
                let id = row.integer("templateId", 0);
                let gap = if positions.get(&id).is_none_or(Vec::is_empty) {
                    Some(ProjectionGap::NoUsableWorkObjectPlacement)
                } else if row.integer("isForQuestId", 0) <= 0 {
                    Some(ProjectionGap::WorkObjectNotQuestOwned)
                } else {
                    None
                };
                record(Key::Id(i64::from(id)), gap);
            })?;
            &["WorkObjectData", "StrSheet_WorkObjectLoc"]
        }
        "teleports.json" => {
            for sheet in sheets(doc, "TeleportData")? {
                for group in doc.children(sheet)? {
                    for row in doc.children(group)? {
                        let id = fields(doc, Some(row))?.integer("uniqueId", 0);
                        record(Key::Id(i64::from(id)), None);
                    }
                }
            }
            &["TeleportData"]
        }
        _ => {
            let (names, field): (&'static [&'static str], _) = match target {
                "item index" => (&["ItemData"], "id"),
                "quest_collections.json" => (&["Collections"], "collectionId"),
                "abnormalities.json" => (&["Abnormality"], "id"),
                _ => (&[], "id"),
            };
            for sheet in names {
                rows(doc, sheet, |row| {
                    record(Key::Id(i64::from(row.integer(field, 0))), None)
                })?;
            }
            names
        }
    };
    Ok(Sources {
        sheets: names,
        keys,
    })
}
