// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::BTreeMap, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{Document, QuestPosition, cache::read_json};

use super::{
    super::{
        quest_geography::{ContinentSource, Geography, Unresolved},
        quests::{Node, pair, position},
        sheets,
    },
    Records, Section, Source, status,
};

type QuestRecords<const N: usize> = Records<(i32, i32), N>;

#[derive(Serialize)]
pub(super) struct Report {
    movement: EventReport,
    movement_resolution: MovementReport,
    movies: EventReport,
    teleports: EventReport,
}

#[derive(Serialize)]
struct EventReport {
    projected_event_tasks: usize,
    #[serde(flatten)]
    coverage: Section<String>,
}

#[derive(Serialize)]
struct MovementReport {
    resolved: usize,
    resolved_by: BTreeMap<ContinentSource, usize>,
    unresolved: BTreeMap<Unresolved, usize>,
    records: BTreeMap<String, MovementResolution>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum MovementResolution {
    Resolved {
        zone_id: i32,
        territory_id: i32,
        via: ContinentSource,
    },
    Unresolved {
        reason: Unresolved,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<(i32, i32)>,
        #[serde(skip_serializing_if = "Option::is_none")]
        tracker_continent_id: Option<i32>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Quest {
    quest_id: i32,
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Task {
    id: i32,
    kind: u8,
    position: Option<QuestPosition>,
    area: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    movie_id: u32,
    destination: Option<QuestPosition>,
    arrival_heading: Option<i16>,
}

pub(super) fn report(doc: &Document, directory: &Path) -> io::Result<Report> {
    let geography = Geography::read(doc)?;
    let mut movement_resolution = MovementReport {
        resolved: 0,
        resolved_by: BTreeMap::new(),
        unresolved: BTreeMap::new(),
        records: BTreeMap::new(),
    };
    let (mut movement, mut movies, mut teleports) = (
        QuestRecords::<2>::default(),
        QuestRecords::<2>::default(),
        QuestRecords::<3>::default(),
    );
    let mut by_quest = BTreeMap::new();
    for sheet in sheets(doc, "Quest")? {
        let quest = Node::new(doc, sheet);
        if let Some(id) = quest.number("id")?.filter(|&id: &i32| id > 0) {
            by_quest.insert(id, quest);
        }
    }
    for (id, quest) in by_quest {
        let task_nodes = quest.child("Tasks")?.named_children("Task")?;
        for &task in &task_nodes {
            let Some(task_id) = task.number("id")?.filter(|&id: &i32| id > 0) else {
                continue;
            };
            let header = task.child("Header")?;
            let kind = header.text("이름")?;
            let body = task.child("Body")?;
            let tracker = task_position(header, "ContinentId", "Pos")?;
            let key = (id, task_id);
            match kind.as_str() {
                "PC이동Task" => {
                    let value = body.text("목표지역")?;
                    let target = pair::<i32, i32>(&value);
                    let valid = target.is_some_and(|(zone, territory)| zone > 0 && territory > 0);
                    movement.insert(key, [tracker, payload(body, "목표지역", valid)?], false);
                    let result = match geography.resolve(task, &task_nodes, false)? {
                        Ok((area, via)) => MovementResolution::Resolved {
                            zone_id: area.zone_id,
                            territory_id: area.territory_id,
                            via,
                        },
                        Err(reason) => MovementResolution::Unresolved {
                            reason,
                            target,
                            tracker_continent_id: header
                                .child("ContinentId")?
                                .number("__value__")?,
                        },
                    };
                    movement_resolution
                        .records
                        .insert(format!("{id}:{task_id}"), result);
                }
                "동영상재생Task" => {
                    movies.insert(
                        key,
                        [
                            tracker,
                            payload(body, "동영상Id", body.number_at("동영상Id")? > 0)?,
                        ],
                        false,
                    );
                }
                "텔레포트Task" => {
                    let heading = body
                        .text("방향")?
                        .trim()
                        .parse::<f32>()
                        .is_ok_and(f32::is_finite);
                    teleports.insert(
                        key,
                        [
                            tracker,
                            task_position(body, "대륙Id", "좌표")?,
                            payload(body, "방향", heading)?,
                        ],
                        false,
                    );
                }
                _ => {}
            }
        }
    }

    for resolution in movement_resolution.records.values() {
        match resolution {
            MovementResolution::Resolved { via, .. } => {
                movement_resolution.resolved += 1;
                *movement_resolution.resolved_by.entry(*via).or_default() += 1;
            }
            MovementResolution::Unresolved { reason, .. } => {
                *movement_resolution.unresolved.entry(*reason).or_default() += 1;
            }
        }
    }
    let catalog: BTreeMap<_, _> = read_json::<Vec<Quest>>(&directory.join("quests.json"))?
        .into_iter()
        .flat_map(|quest| {
            quest
                .tasks
                .into_iter()
                .map(move |task| ((quest.quest_id, task.id), task))
        })
        .collect();
    Ok(Report {
        movement: summarize(
            &movement,
            &catalog,
            8,
            ["tracker_position", "territory"],
            |task| [task.position.is_some(), task.area.is_some()],
        ),
        movement_resolution,
        movies: summarize(
            &movies,
            &catalog,
            9,
            ["tracker_position", "movie_id"],
            |task| [task.position.is_some(), task.movie_id > 0],
        ),
        teleports: summarize(
            &teleports,
            &catalog,
            10,
            ["tracker_position", "destination", "arrival_heading"],
            |task| {
                [
                    task.position.is_some(),
                    task.destination.is_some(),
                    task.arrival_heading.is_some(),
                ]
            },
        ),
    })
}

fn task_position(node: Node<'_>, zone_field: &str, position_field: &str) -> io::Result<Source> {
    let zone = node.number_at(zone_field)?;
    let usable = zone > 0 && position(zone, &node.text(position_field)?).is_some();
    payload(node, position_field, usable)
}

fn payload(node: Node<'_>, field: &str, usable: bool) -> io::Result<Source> {
    Ok(if usable {
        Source::Present
    } else if node.has_child(field)? {
        Source::Unusable
    } else {
        Source::Absent
    })
}

fn summarize<const N: usize>(
    source: &QuestRecords<N>,
    catalog: &BTreeMap<(i32, i32), Task>,
    kind: u8,
    names: [&'static str; N],
    present: impl Fn(&Task) -> [bool; N],
) -> EventReport {
    let mut coverage = Section::new(source, 0, names, &names);
    let mut projected_event_tasks = 0;
    for (&(quest, id), raw) in &source.rows {
        let Some(task) = catalog.get(&(quest, id)) else {
            continue;
        };
        let fields = present(task);
        coverage.catalog_records += 1;
        projected_event_tasks += usize::from(task.kind == kind);
        coverage.observe(
            Some(format!("{quest}:{id}")),
            std::array::from_fn::<_, N, _>(|index| {
                (names[index], status(Some(raw[index]), fields[index]))
            }),
        );
    }
    EventReport {
        projected_event_tasks,
        coverage,
    }
}
