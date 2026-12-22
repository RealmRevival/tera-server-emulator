// SPDX-License-Identifier: AGPL-3.0-only
//! Travel data the client ships: region names by position, Pegasus flight paths and the
//! destinations of NPC teleports. Where the destinations lie is a curated table.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    path::Path,
};

use crate::{
    Document, Element, FlightPath, FlightStage, FlightStep, QuestArea, TeleportCondition,
    TeleportDestination, export::write_json,
};

use super::{fields, read_position, rows, sheets};

pub(crate) fn write(
    doc: &Document,
    directory: &Path,
    counts: &mut BTreeMap<&'static str, usize>,
) -> io::Result<()> {
    let paths = flight_paths(doc)?;
    let destinations = destinations(doc)?;
    write_json(&directory.join("flight_paths.json"), &paths)?;
    write_json(&directory.join("teleport_destinations.json"), &destinations)?;
    counts.extend([
        ("flight_paths", paths.len()),
        ("teleport_destinations", destinations.len()),
    ]);
    Ok(())
}

/// An area or one of its nested sections.
struct Section {
    name: i32,
    priority: i32,
    fence: Option<QuestArea>,
    children: Vec<Section>,
}

impl Section {
    /// Whether one of its sections contains a place.
    fn covers(&self, place: (i32, [f32; 3])) -> bool {
        self.children.iter().any(|child| {
            child
                .fence
                .as_ref()
                .is_some_and(|fence| fence.contains(place))
                || child.covers(place)
        })
    }
}

/// The names of the areas and sections of every continent (`Area@nameId`, `Section@nameId`).
pub(crate) struct Regions(HashMap<i32, Vec<Section>>);

impl Regions {
    pub(crate) fn read(doc: &Document) -> io::Result<Self> {
        let mut areas = HashMap::<_, Vec<_>>::new();
        for sheet in sheets(doc, "Area")? {
            let continent = fields(doc, Some(sheet))?.integer("continentId", 0);
            areas
                .entry(continent)
                .or_default()
                .push(section(doc, sheet, continent)?);
        }
        Ok(Self(areas))
    }

    /// The `StrSheet_Region` name at a position: that of the section with the highest priority
    /// there, where a subsection goes before the section around it, else of the area.
    pub(crate) fn name(&self, continent: i32, xyz: [f32; 3]) -> i32 {
        fn descend<'a>(
            node: &'a Section,
            place: (i32, [f32; 3]),
            best: &mut i32,
        ) -> Option<&'a Section> {
            let mut found = None;
            for child in &node.children {
                if child.priority >= *best
                    && child
                        .fence
                        .as_ref()
                        .is_some_and(|fence| fence.contains(place))
                {
                    let inner = descend(child, place, best).unwrap_or(child);
                    *best = inner.priority;
                    found = Some(inner);
                }
            }
            found
        }
        let areas = self.0.get(&continent).map_or(&[][..], Vec::as_slice);
        let mut best = 0;
        let mut found: Option<&Section> = None;
        for area in areas {
            if let Some(section) = descend(area, (continent, xyz), &mut best)
                && found.is_none_or(|known| known.priority <= section.priority)
            {
                found = Some(section);
            }
        }
        found.or(areas.first()).map_or(0, |section| section.name)
    }
}

/// The field continents of a continent they make up (`Continent@inChannelingContinent`). They
/// share its map and its coordinates, but NPCs stand on the field continents.
struct Fields {
    regions: Regions,
    parts: HashMap<i32, Vec<i32>>,
}

impl Fields {
    fn read(doc: &Document) -> io::Result<Self> {
        let mut parts = HashMap::new();
        rows(doc, "ContinentData", |row| {
            let ids: Vec<i32> = row
                .text("inChannelingContinent")
                .split(',')
                .filter_map(|id| id.trim().parse().ok())
                .collect();
            if !ids.is_empty() {
                parts.insert(row.integer("id", 0), ids);
            }
        })?;
        Ok(Self {
            regions: Regions::read(doc)?,
            parts,
        })
    }

    /// The field continent at a place of `continent`, which is itself outside all of them.
    fn at(&self, continent: i32, xyz: [f32; 3]) -> i32 {
        let covers = |id: &&i32| {
            self.regions
                .0
                .get(*id)
                .is_some_and(|areas| areas.iter().any(|area| area.covers((**id, xyz))))
        };
        self.parts
            .get(&continent)
            .and_then(|parts| parts.iter().find(covers))
            .copied()
            .unwrap_or(continent)
    }
}

fn section(doc: &Document, node: Element<'_>, continent: i32) -> io::Result<Section> {
    let attrs = fields(doc, Some(node))?;
    let mut fence = Vec::new();
    let mut children = Vec::new();
    for child in doc.children(node)? {
        match doc.name(child)?.as_str() {
            "Fence" => {
                let point = fields(doc, Some(child))?;
                fence.extend(read_position(&mut point.text("pos").split(',')));
            }
            "Section" => children.push(section(doc, child, continent)?),
            _ => {}
        }
    }
    let heights = || fence.iter().map(|point| point[2]);
    let area = (fence.len() >= 3).then(|| {
        QuestArea::new(
            continent,
            0,
            fence.iter().map(|point| (point[0], point[1])).collect(),
            heights().fold(f32::INFINITY, f32::min) - attrs.float("subtractMinZ", 0.0),
            heights().fold(f32::NEG_INFINITY, f32::max) + attrs.float("addMaxZ", 0.0),
        )
    });
    Ok(Section {
        name: attrs.integer("nameId", 0),
        priority: attrs.integer("priority", 0),
        fence: area,
        children,
    })
}

/// The client's paths have a step every 100 ms; the server keeps one per second and the last.
const STEP_MS: u32 = 1_000;

fn flight_paths(doc: &Document) -> io::Result<Vec<FlightPath>> {
    let continents = Fields::read(doc)?;
    let mut paths = BTreeMap::<i32, FlightPath>::new();
    // A flight to another continent has two entries with the same index: the way out of the
    // first continent (`normal`) and the arrival in the second (`high_after`).
    for sheet in sheets(doc, "PegasusPaths")? {
        for path in doc.children(sheet)? {
            let id = fields(doc, Some(path))?.integer("index", 0);
            for stage in doc.children(path)? {
                let arrival = match fields(doc, Some(stage))?.text("type") {
                    "normal" => false,
                    "high_after" => true,
                    kind => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("flight path {id}: unknown stage {kind}"),
                        ));
                    }
                };
                if let Some(stage) = flight_stage(doc, stage, &continents)? {
                    let path = paths.entry(id).or_insert(FlightPath {
                        id,
                        dungeon: false,
                        stages: Vec::new(),
                    });
                    let place = if arrival { path.stages.len() } else { 0 };
                    path.stages.insert(place, stage);
                }
            }
        }
    }
    let dungeons = dungeons(doc)?;
    for path in paths.values_mut() {
        path.dungeon = path
            .stages
            .last()
            .is_some_and(|stage| dungeons.contains(&stage.continent));
    }
    Ok(paths.into_values().collect())
}

/// The continents that are dungeons (`Continent@channelType`).
fn dungeons(doc: &Document) -> io::Result<HashSet<i32>> {
    let mut dungeons = HashSet::new();
    rows(doc, "ContinentData", |row| {
        if row.text("channelType") == "dungeon" {
            dungeons.insert(row.integer("id", 0));
        }
    })?;
    Ok(dungeons)
}

fn flight_stage(
    doc: &Document,
    stage: Element<'_>,
    continents: &Fields,
) -> io::Result<Option<FlightStage>> {
    let mut steps: Vec<FlightStep> = Vec::new();
    let mut last = None;
    let mut heading = 0;
    for step in doc.children(stage)? {
        let attrs = fields(doc, Some(step))?;
        let Some(xyz) = read_position(&mut attrs.text("loc").split(',')) else {
            continue;
        };
        let step = FlightStep {
            time_ms: attrs.number("time"),
            xyz,
        };
        // `rot` is pitch, yaw, roll in 1/65,536 of a turn.
        heading = attrs
            .text("rot")
            .split(',')
            .nth(1)
            .and_then(|yaw| yaw.trim().parse::<i32>().ok())
            .map_or(heading, |yaw| yaw as i16);
        if steps
            .last()
            .is_none_or(|known| step.time_ms >= known.time_ms + STEP_MS)
        {
            steps.push(step);
        }
        last = Some(step);
    }
    let Some(last) = last else {
        return Ok(None);
    };
    if steps.last() != Some(&last) {
        steps.push(last);
    }
    let continent = fields(doc, Some(stage))?.integer("continentId", 0);
    Ok(Some(FlightStage {
        continent: continents.at(continent, last.xyz),
        heading,
        steps,
    }))
}

fn destinations(doc: &Document) -> io::Result<Vec<TeleportDestination>> {
    let dungeons = dungeons(doc)?;
    let mut destinations = BTreeMap::new();
    for sheet in sheets(doc, "TeleportData")? {
        for list in doc.children(sheet)? {
            for teleport in doc.children(list)? {
                let attrs = fields(doc, Some(teleport))?;
                let id = attrs.integer("uniqueId", 0);
                if id <= 0 || destinations.contains_key(&id) {
                    continue;
                }
                let mut conditions = Vec::new();
                for condition in doc.children(teleport)? {
                    let attrs = fields(doc, Some(condition))?;
                    let value = attrs.number("value");
                    match attrs.text("type").to_ascii_lowercase().as_str() {
                        "gold" => conditions.push(TeleportCondition::Gold(value)),
                        "item" => conditions.push(TeleportCondition::Item(value)),
                        "festival" => conditions.push(TeleportCondition::Festival(value)),
                        kind => {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!("teleport {id}: unknown condition {kind}"),
                            ));
                        }
                    }
                }
                let continent = attrs.integer("continentId", 0);
                destinations.insert(
                    id,
                    TeleportDestination {
                        id,
                        continent,
                        name: attrs.text("stringId").to_owned(),
                        dungeon: dungeons.contains(&continent),
                        conditions,
                    },
                );
            }
        }
    }
    Ok(destinations.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(name: i32, priority: i32, half: f32, children: Vec<Section>) -> Section {
        let fence = vec![(-half, -half), (half, -half), (half, half), (-half, half)];
        Section {
            name,
            priority,
            fence: Some(QuestArea::new(13, 0, fence, -100.0, 100.0)),
            children,
        }
    }

    #[test]
    fn a_place_is_named_after_its_innermost_section_of_the_highest_priority() {
        let camp = square(13_031, 5, 10.0, Vec::new());
        let garden = square(13_001, 0, 100.0, vec![camp]);
        let ruins = square(13_003, 3, 50.0, Vec::new());
        let area = Section {
            name: 202,
            priority: 0,
            fence: None,
            children: vec![garden, ruins],
        };
        let regions = Regions(HashMap::from([(13, vec![area])]));
        assert_eq!(regions.name(13, [0.0; 3]), 13_031);
        assert_eq!(regions.name(13, [30.0, 0.0, 0.0]), 13_003);
        assert_eq!(regions.name(13, [80.0, 0.0, 0.0]), 13_001);
        // Above every section only the area is left; an unknown continent has no name.
        assert_eq!(regions.name(13, [0.0, 0.0, 500.0]), 202);
        assert_eq!(regions.name(14, [0.0; 3]), 0);

        // The fields of a larger continent take the places inside their sections.
        let continents = Fields {
            regions,
            parts: HashMap::from([(1, vec![12, 13])]),
        };
        assert_eq!(continents.at(1, [80.0, 0.0, 0.0]), 13);
        assert_eq!(continents.at(1, [800.0, 0.0, 0.0]), 1);
        assert_eq!(continents.at(5, [80.0, 0.0, 0.0]), 5);
    }
}
