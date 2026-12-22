// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeSet, HashMap, hash_map::Entry},
    io,
};

use serde::Serialize;

use crate::{Document, Element, QuestArea, QuestPosition, Value};

use super::{
    fields,
    quests::{Area, Node, pair, position, progress_conditions},
    sheets,
};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Unresolved {
    InvalidReference,
    ProgressCondition,
    MissingTerritory,
    DuplicateTerritory,
    MissingContinent,
    AmbiguousContinent,
    InvalidTrackerContinent,
    TrackerContinentMismatch,
    UnsupportedFenceHeight,
    InvalidFence,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ContinentSource {
    Tracker,
    UniqueHuntingZone,
    ChannelingContinent,
    PegasusArrival,
    QuestDungeon,
}

pub(super) struct Geography<'a> {
    doc: &'a Document,
    continents: HashMap<i32, BTreeSet<i32>>,
    channeling: HashMap<i32, BTreeSet<i32>>,
    territories: HashMap<(i32, i32), Option<Element<'a>>>,
    pegasus_markers: HashMap<i32, Vec<QuestPosition>>,
    dungeons: BTreeSet<i32>,
}

impl<'a> Geography<'a> {
    pub(super) fn read(doc: &'a Document) -> io::Result<Self> {
        let mut continents = HashMap::<_, BTreeSet<_>>::new();
        let mut channeling = HashMap::<_, BTreeSet<_>>::new();
        let mut dungeons = BTreeSet::new();
        for sheet in sheets(doc, "ContinentData")? {
            for continent in Node::new(doc, sheet).named_children("Continent")? {
                let Some(zone) = continent.number::<i32>("id")?.filter(|&id| id > 0) else {
                    continue;
                };
                if continent.value("channelType")? == "dungeon" {
                    dungeons.insert(zone);
                }
                let aliases = continent.value("inChannelingContinent")?;
                let aliases: Option<BTreeSet<_>> = aliases
                    .split(',')
                    .map(|value| {
                        value
                            .trim()
                            .parse::<i32>()
                            .ok()
                            .filter(|&id| id > 0 && id != zone)
                    })
                    .collect();
                if let Some(aliases) = aliases {
                    channeling.entry(zone).or_default().extend(aliases);
                }
                for hunting in continent.named_children("HuntingZone")? {
                    if let Some(id) = hunting.number::<i32>("id")?.filter(|&id| id > 0) {
                        continents.entry(id).or_default().insert(zone);
                    }
                }
            }
        }

        let mut territories = HashMap::new();
        for sheet in sheets(doc, "TerritoryData")? {
            let hunting_zone = fields(doc, Some(sheet))?.integer("huntingZoneId", 0);
            if hunting_zone <= 0 {
                continue;
            }
            for group in doc.children(sheet)? {
                if doc.name(group)? != "TerritoryGroup" {
                    continue;
                }
                for list in doc.children(group)? {
                    if doc.name(list)? != "TerritoryList" {
                        continue;
                    }
                    for row in doc.children(list)? {
                        if doc.name(row)? != "Territory" {
                            continue;
                        }
                        let id = fields(doc, Some(row))?.integer("id", 0);
                        if id <= 0 {
                            continue;
                        }
                        match territories.entry((hunting_zone, id)) {
                            Entry::Vacant(entry) => {
                                entry.insert(Some(row));
                            }
                            Entry::Occupied(mut entry) => {
                                entry.insert(None);
                            }
                        }
                    }
                }
            }
        }
        let mut pegasus_markers = HashMap::<_, Vec<_>>::new();
        for sheet in sheets(doc, "NewWorldMapData")? {
            for world in Node::new(doc, sheet).named_children("World")? {
                for guard in world.named_children("Guard")? {
                    for section in guard.named_children("Section")? {
                        for marker in section.named_children("Npc")? {
                            if marker.value("type")? != "MARKER_PEGASUS" {
                                continue;
                            }
                            let Some(zone) =
                                marker.number::<i32>("continentId")?.filter(|&id| id > 0)
                            else {
                                continue;
                            };
                            if let Some(marker) = position(zone, &marker.value("pos")?) {
                                pegasus_markers.entry(zone).or_default().push(marker);
                            }
                        }
                    }
                }
            }
        }
        Ok(Self {
            doc,
            continents,
            channeling,
            territories,
            pegasus_markers,
            dungeons,
        })
    }

    /// The goal territory of a task.
    pub(super) fn resolve(
        &self,
        task: Node<'a>,
        tasks: &[Node<'a>],
    ) -> io::Result<Result<(Area, ContinentSource), Unresolved>> {
        let body = task.child("Body")?;
        let header = task.child("Header")?;
        let target = body.text("목표지역")?;
        let Some((hunting_zone, territory_id)) =
            pair::<i32, i32>(&target).filter(|&(zone, id)| zone > 0 && id > 0)
        else {
            return Ok(Err(Unresolved::InvalidReference));
        };
        if progress_conditions(body)? {
            return Ok(Err(Unresolved::ProgressCondition));
        }
        let territory = match self.territories.get(&(hunting_zone, territory_id)) {
            Some(Some(row)) => *row,
            Some(None) => return Ok(Err(Unresolved::DuplicateTerritory)),
            None => return Ok(Err(Unresolved::MissingTerritory)),
        };
        let tracker = header.text("ContinentId")?;
        let tracker_zone = match tracker.trim() {
            "" => 0,
            value => match value.parse::<i32>() {
                Ok(id) if id >= 0 => id,
                _ => return Ok(Err(Unresolved::InvalidTrackerContinent)),
            },
        };
        let candidates = self.continents.get(&hunting_zone);
        let selection = continent(candidates, tracker_zone, self.channeling.get(&tracker_zone));
        let (zone_id, via) = match selection {
            Ok(selection) => selection,
            Err(Unresolved::TrackerContinentMismatch) => {
                let Some(&zone) = candidates
                    .filter(|zones| zones.len() == 1)
                    .and_then(BTreeSet::first)
                else {
                    return Ok(Err(Unresolved::TrackerContinentMismatch));
                };
                if self.dungeons.contains(&zone) {
                    // The tracker leads to the entrance of the dungeon the territory is in.
                    (zone, ContinentSource::QuestDungeon)
                } else if self.pegasus_markers.contains_key(&zone)
                    && self.arrival_delivery(task, tasks, hunting_zone, zone)?
                {
                    (zone, ContinentSource::PegasusArrival)
                } else {
                    return Ok(Err(Unresolved::TrackerContinentMismatch));
                }
            }
            Err(reason) => return Ok(Err(reason)),
        };
        if !matches!(
            fields(self.doc, Some(territory))?.value("absoluteFenceZ"),
            None | Some(Value::Float(0.0) | Value::Integer(0))
        ) {
            return Ok(Err(Unresolved::UnsupportedFenceHeight));
        }
        let mut fence = Vec::new();
        for node in self.doc.children(territory)? {
            if self.doc.name(node)? == "Fence" {
                let attrs = fields(self.doc, Some(node))?;
                let Some(point) = position(zone_id, attrs.text("pos")) else {
                    return Ok(Err(Unresolved::InvalidFence));
                };
                fence.push(point);
            }
        }
        let Some(area) = area(zone_id, territory_id, fence) else {
            return Ok(Err(Unresolved::InvalidFence));
        };
        if via == ContinentSource::PegasusArrival && !self.contains_pegasus(&area) {
            return Ok(Err(Unresolved::TrackerContinentMismatch));
        }
        Ok(Ok((area, via)))
    }

    fn arrival_delivery(
        &self,
        task: Node<'a>,
        tasks: &[Node<'a>],
        hunting_zone: i32,
        zone: i32,
    ) -> io::Result<bool> {
        let id = task.number::<i32>("id")?.unwrap_or(0);
        let next = task.child("Header")?.number_at("다음Task")?;
        if next <= id {
            return Ok(false);
        }
        for &candidate in tasks {
            if candidate.number::<i32>("id")? != Some(next) {
                continue;
            }
            let header = candidate.child("Header")?;
            if header.text("이름")? != "아이템전달Task" {
                return Ok(false);
            }
            let tracker = header.number_at("ContinentId")?;
            let recipient = candidate.child("Body")?.text("대상NPC지정")?;
            return Ok(pair::<i32, i32>(&recipient)
                .is_some_and(|(hunt, npc)| hunt == hunting_zone && npc > 0)
                && (tracker == zone
                    || self
                        .channeling
                        .get(&tracker)
                        .is_some_and(|zones| zones.contains(&zone))));
        }
        Ok(false)
    }

    fn contains_pegasus(&self, area: &Area) -> bool {
        let polygon = QuestArea::new(
            area.zone_id,
            area.territory_id,
            area.fence.iter().map(|point| (point.x, point.y)).collect(),
            area.min_z,
            area.max_z,
        );
        self.pegasus_markers[&area.zone_id]
            .iter()
            .any(|marker| polygon.contains((marker.zone_id, [marker.x, marker.y, marker.z])))
    }
}

fn continent(
    continents: Option<&BTreeSet<i32>>,
    tracker_zone: i32,
    channeling: Option<&BTreeSet<i32>>,
) -> Result<(i32, ContinentSource), Unresolved> {
    let continents = continents.ok_or(Unresolved::MissingContinent)?;
    if tracker_zone > 0 {
        if continents.contains(&tracker_zone) {
            return Ok((tracker_zone, ContinentSource::Tracker));
        }
        if let Some(channeling) = channeling {
            let mut matching = continents.intersection(channeling);
            if let Some(&zone) = matching.next() {
                return if matching.next().is_none() {
                    Ok((zone, ContinentSource::ChannelingContinent))
                } else {
                    Err(Unresolved::AmbiguousContinent)
                };
            }
        }
        return Err(Unresolved::TrackerContinentMismatch);
    }
    if continents.len() == 1 {
        Ok((
            *continents.first().expect("one continent"),
            ContinentSource::UniqueHuntingZone,
        ))
    } else {
        Err(Unresolved::AmbiguousContinent)
    }
}

fn area(zone_id: i32, territory_id: i32, fence: Vec<QuestPosition>) -> Option<Area> {
    if fence.len() < 3 {
        return None;
    }
    let twice_area: f64 = fence
        .iter()
        .zip(fence.iter().cycle().skip(1))
        .map(|(a, b)| f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y))
        .sum();
    if twice_area.abs() <= f64::EPSILON {
        return None;
    }
    let (min, max) = fence
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(min, max), p| {
            (min.min(p.z), max.max(p.z))
        });
    Some(Area {
        zone_id,
        territory_id,
        fence,
        min_z: min - 230.0,
        max_z: max + 200.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_only_a_compatible_continent_and_non_degenerate_polygon() {
        let singleton = BTreeSet::from([5]);
        let shared = BTreeSet::from([5, 9827]);
        assert_eq!(
            continent(Some(&singleton), 0, None),
            Ok((5, ContinentSource::UniqueHuntingZone))
        );
        assert_eq!(
            continent(Some(&shared), 9827, None),
            Ok((9827, ContinentSource::Tracker))
        );
        assert_eq!(
            continent(Some(&shared), 1, Some(&singleton)),
            Ok((5, ContinentSource::ChannelingContinent))
        );
        assert_eq!(
            continent(Some(&shared), 1, Some(&shared)),
            Err(Unresolved::AmbiguousContinent)
        );
        assert_eq!(
            continent(Some(&shared), 7002, None),
            Err(Unresolved::TrackerContinentMismatch)
        );
        assert_eq!(
            continent(Some(&shared), 0, None),
            Err(Unresolved::AmbiguousContinent)
        );
        let point = |(x, y, z)| QuestPosition {
            zone_id: 5,
            x,
            y,
            z,
        };
        let valid = [(1.0, 1.0, 5.0), (3.0, 1.0, 20.0), (2.0, 3.0, 15.0)];
        let polygon = area(5, 100, valid.into_iter().map(point).collect()).unwrap();
        assert_eq!((polygon.min_z, polygon.max_z), (-225.0, 220.0));
        let invalid = [(1.0, 1.0, 5.0), (3.0, 3.0, 20.0), (2.0, 2.0, 15.0)];
        assert!(area(5, 100, invalid.into_iter().map(point).collect()).is_none());
    }
}
