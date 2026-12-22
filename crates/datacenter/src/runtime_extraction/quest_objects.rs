// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
};

use serde::Serialize;

use crate::{
    Document, QuestPosition, QuestWorkObject,
    cache::{QuestCollectionEntry, QuestItemAmount},
};

use super::{fields, first_child, quests, read_position, rows, sheets};

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Teleport {
    id: i32,
    zone_id: i32,
    destination: Option<QuestPosition>,
    heading: Option<i16>,
}

pub(crate) struct QuestObjects {
    pub(crate) work_objects: Vec<QuestWorkObject>,
    pub(crate) collections: Vec<QuestCollectionEntry>,
    pub(crate) teleports: Vec<Teleport>,
}

impl QuestObjects {
    pub(crate) fn read(
        doc: &Document,
        quests: &BTreeMap<i32, quests::Quest>,
        collections: Vec<QuestCollectionEntry>,
    ) -> io::Result<Self> {
        let teleports = teleports(doc)?;
        Ok(Self {
            work_objects: work_objects(doc, quests, &teleports, &script_playing_times(doc)?)?,
            collections,
            teleports: teleports.into_values().collect(),
        })
    }

    pub(crate) fn work_locations(&self) -> usize {
        self.work_objects
            .iter()
            .map(|record| record.locations.len())
            .sum()
    }
}

pub(super) fn object_positions(
    doc: &Document,
    sheet: &str,
) -> io::Result<HashMap<i32, Vec<QuestPosition>>> {
    let mut positions = HashMap::<_, Vec<_>>::new();
    rows(doc, sheet, |row| {
        let locations = positions.entry(row.integer("templateId", 0)).or_default();
        for token in row.text("string").split('|') {
            let Some((zone, coordinates)) = token.split_once('#') else {
                continue;
            };
            let Ok(zone_id) = zone.trim().parse::<i32>() else {
                continue;
            };
            if let Some(position) = exact_position(zone_id, coordinates) {
                locations.push(position);
            }
        }
    })?;
    for locations in positions.values_mut() {
        let mut seen = HashSet::new();
        locations.retain(|p| {
            let bits = [p.x, p.y, p.z].map(|coordinate| {
                if coordinate == 0.0 {
                    0
                } else {
                    coordinate.to_bits()
                }
            });
            seen.insert((p.zone_id, bits))
        });
    }
    Ok(positions)
}

pub(super) fn exact_position(zone_id: i32, text: &str) -> Option<QuestPosition> {
    let mut coordinates = text.split(',');
    let [x, y, z] = read_position(&mut coordinates)?;
    coordinates
        .next()
        .is_none()
        .then_some(QuestPosition { zone_id, x, y, z })
}

pub(super) fn packed_heading(text: &str) -> Option<i16> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|deg| (deg % 360.0 * (65536.0 / 360.0)) as i32 as i16)
}

/// `S1ActionScripts.Script@playingTime` by script ID, for scripts with an authored length.
fn script_playing_times(doc: &Document) -> io::Result<HashMap<u32, u64>> {
    let mut times = HashMap::new();
    rows(doc, "S1ActionScripts", |row| {
        let (id, ms) = (row.integer("id", 0), row.integer("playingTime", 0));
        if id > 0 && ms > 0 {
            times.insert(id as u32, ms as u64);
        }
    })?;
    Ok(times)
}

fn teleports(doc: &Document) -> io::Result<BTreeMap<i32, Teleport>> {
    let mut teleports = BTreeMap::new();
    for sheet in sheets(doc, "TeleportData")? {
        for group in doc.children(sheet)? {
            for entry in doc.children(group)? {
                let attrs = fields(doc, Some(entry))?;
                let id = attrs.integer("uniqueId", 0);
                let zone_id = attrs.integer("continentId", 0);
                if id > 0 && zone_id > 0 {
                    let heading = packed_heading(attrs.text("dir"));
                    teleports.entry(id).or_insert_with(|| Teleport {
                        id,
                        zone_id,
                        destination: exact_position(zone_id, attrs.text("pos")),
                        heading,
                    });
                }
            }
        }
    }
    Ok(teleports)
}

fn work_objects(
    doc: &Document,
    quests: &BTreeMap<i32, quests::Quest>,
    teleports: &BTreeMap<i32, Teleport>,
    script_times: &HashMap<u32, u64>,
) -> io::Result<Vec<QuestWorkObject>> {
    let positions = object_positions(doc, "StrSheet_WorkObjectLoc")?;
    let task_scopes = quests::work_task_scopes(quests);
    let mut work_objects = BTreeMap::new();
    let mut scoped_by_task = BTreeMap::new();
    for sheet in sheets(doc, "WorkObjectData")? {
        for item in doc.children(sheet)? {
            let attrs = fields(doc, Some(item))?;
            let template_id = attrs.integer("templateId", 0);
            let mut quest_id = attrs.integer("isForQuestId", 0);
            let authored_scope = quest_id > 0;
            let mut first_task = attrs.integer("firstTaskId", 0);
            let mut last_task = attrs.integer("lastTaskId", 0);
            let Some(locations) = positions
                .get(&template_id)
                .filter(|locations| !locations.is_empty())
            else {
                continue;
            };
            let script = fields(doc, first_child(doc, Some(item), "ActionScript")?)?;
            let mut effect_groups = Vec::new();
            for child in doc.children(item)? {
                if doc.name(child)? == "WorkGroup" {
                    effect_groups.push(child);
                }
            }
            if !authored_scope {
                let Some(&(owner, task)) = task_scopes.get(&template_id).and_then(Option::as_ref)
                else {
                    continue;
                };
                if first_task != 0 || last_task != 0 || !effect_groups.is_empty() {
                    continue;
                }
                quest_id = owner;
                first_task = task;
                last_task = task;
            }
            let mut teleport = None;
            let mut grant_items = Vec::new();
            if let [group] = effect_groups.as_slice()
                && fields(doc, Some(*group))?.float("prob", 1.0) == 1.0
            {
                for effect in doc.children(*group)? {
                    let attrs = fields(doc, Some(effect))?;
                    if attrs.float("prob", 1.0) != 1.0 {
                        continue;
                    }
                    match attrs.text("type") {
                        "teleport" if teleport.is_none() => {
                            teleport = Some((
                                attrs.integer("teleportId", 0),
                                attrs.integer("pcDespawnScriptId", 0).max(0) as u32,
                            ));
                        }
                        "item" => {
                            let id = attrs.integer("itemId", 0);
                            let amount = attrs.integer("amountMin", 0);
                            if id > 0 && amount > 0 && amount == attrs.integer("amountMax", 0) {
                                grant_items.push(QuestItemAmount {
                                    item_id: id as u32,
                                    amount,
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            let (teleport_id, departure_script_id) = teleport.unwrap_or_default();
            let record = teleports.get(&teleport_id);
            let destination = record.and_then(|teleport| {
                teleport.destination.or_else(|| {
                    quests.get(&quest_id)?.work_destination(
                        template_id,
                        first_task..=last_task,
                        teleport.zone_id,
                    )
                })
            });
            let projected = if authored_scope {
                &mut work_objects
            } else {
                &mut scoped_by_task
            };
            projected.insert(
                template_id,
                QuestWorkObject {
                    teleport_id,
                    template_id,
                    quest_id,
                    first_task,
                    last_task,
                    despawn_after_work: attrs
                        .value("despawnAfterWork")
                        .map(|_| attrs.flag("despawnAfterWork")),
                    prepare_ms: attrs.integer("prepareDuration", 0).max(0) as u64,
                    interaction_distance: attrs.float("volumeInteractionDist", 0.0).max(0.0),
                    locations: locations.clone(),
                    social_motion_id: attrs.integer("socialMotionId", 0),
                    visual_npc: None,
                    start_script_id: script.integer("start", 0).max(0) as u32,
                    end_script_id: script.integer("end", 0).max(0) as u32,
                    departure_script_id,
                    departure_script_ms: script_times
                        .get(&departure_script_id)
                        .copied()
                        .unwrap_or_default(),
                    destination,
                    teleport_heading: record.and_then(|teleport| teleport.heading),
                    grant_items,
                    outcomes: Vec::new(),
                },
            );
        }
    }
    for (template, work) in scoped_by_task {
        work_objects.entry(template).or_insert(work);
    }
    Ok(work_objects.into_values().collect())
}

pub(crate) fn collections(doc: &Document) -> io::Result<Vec<QuestCollectionEntry>> {
    let positions = object_positions(doc, "StrSheet_CollectionLoc")?;
    let mut collections = BTreeMap::new();
    rows(doc, "Collections", |row| {
        let template_id = row.integer("collectionId", 0);
        if let Some(locations) = positions
            .get(&template_id)
            .filter(|locations| !locations.is_empty())
        {
            collections.insert(
                template_id,
                QuestCollectionEntry {
                    template_id,
                    locations: locations.clone(),
                },
            );
        }
    })?;
    Ok(collections.into_values().collect())
}
