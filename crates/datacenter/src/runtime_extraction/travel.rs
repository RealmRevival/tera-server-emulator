// SPDX-License-Identifier: AGPL-3.0-only
//! Travel data the client ships: region names by position.

use std::{collections::HashMap, io};

use crate::{Document, Element, QuestArea};

use super::{fields, read_position, sheets};

/// An area or one of its nested sections.
struct Section {
    name: i32,
    priority: i32,
    fence: Option<QuestArea>,
    children: Vec<Section>,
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
    }
}
