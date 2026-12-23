// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::{Row, rows};
use std::collections::HashMap;
use std::sync::OnceLock;
/// An area section with item rules (`area/item_sections.tsv`).
#[derive(Clone, Debug, PartialEq)]
pub struct ItemSection {
    pub area: i32,
    pub section: i32,
    min_z: f32,
    max_z: f32,
    fence: Vec<[f32; 2]>,
    /// Territory-only items usable here.
    pub enabled: Vec<u32>,
    /// Items that cannot be used here.
    pub disabled: Vec<u32>,
    /// Items that can be sold here.
    pub sellable: Vec<u32>,
}

impl ItemSection {
    /// Whether `xyz` lies inside the section's fence and height bounds.
    pub fn contains(&self, xyz: [f32; 3]) -> bool {
        fenced(&self.fence, (self.min_z, self.max_z), xyz)
    }
}

/// Whether a point lies inside a fence polygon and its height bounds.
pub(crate) fn fenced(fence: &[[f32; 2]], (min_z, max_z): (f32, f32), [x, y, z]: [f32; 3]) -> bool {
    if z < min_z || z > max_z {
        return false;
    }
    let Some(&last) = fence.last() else {
        return false;
    };
    // Even-odd ray cast over the fence polygon.
    let mut inside = false;
    let mut previous = last;
    for &point in fence {
        if (point[1] > y) != (previous[1] > y)
            && x < (previous[0] - point[0]) * (y - point[1]) / (previous[1] - point[1]) + point[0]
        {
            inside = !inside;
        }
        previous = point;
    }
    inside
}

/// Reads a fence column: `x:y` points separated by commas.
pub(crate) fn fence(row: &Row, column: usize) -> Vec<[f32; 2]> {
    row.text(column)
        .split(',')
        .map(|point| {
            point
                .split_once(':')
                .and_then(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]))
                .unwrap_or_else(|| panic!("{}:{}: invalid point {point}", row.name, row.line))
        })
        .collect()
}

/// Sections with item rules on `continent`.
pub fn item_sections(continent: i32) -> &'static [ItemSection] {
    static TABLE: OnceLock<HashMap<i32, Vec<ItemSection>>> = OnceLock::new();
    fn ids(row: &Row, column: usize) -> Vec<u32> {
        match row.text(column) {
            "-" => Vec::new(),
            text => text
                .split(',')
                .map(|id| {
                    id.parse()
                        .unwrap_or_else(|_| panic!("{}:{}: invalid id {id}", row.name, row.line))
                })
                .collect(),
        }
    }
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<_>> = HashMap::new();
            for row in rows(crate::tables::ITEM_SECTIONS) {
                table.entry(row.get(0)).or_default().push(ItemSection {
                    area: row.get(1),
                    section: row.get(2),
                    min_z: row.get(3),
                    max_z: row.get(4),
                    enabled: ids(&row, 5),
                    disabled: ids(&row, 6),
                    sellable: ids(&row, 7),
                    fence: fence(&row, 8),
                });
            }
            table
        })
        .get(&continent)
        .map_or(&[], Vec::as_slice)
}

/// Whether some section enables `item`: such an item is usable only inside those sections.
pub fn territory_item(item: u32) -> bool {
    static ITEMS: OnceLock<std::collections::HashSet<u32>> = OnceLock::new();
    ITEMS
        .get_or_init(|| {
            rows(crate::tables::ITEM_SECTIONS)
                .flat_map(|row| {
                    match row.text(5) {
                        "-" => "",
                        text => text,
                    }
                    .split(',')
                    .filter_map(|id| id.parse().ok())
                    .collect::<Vec<u32>>()
                })
                .collect()
        })
        .contains(&item)
}

/// Where a continent recalls players who fall below it (`area/fall_teleport.tsv`):
/// the floating islands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FallTeleport {
    /// Players more than a unit below this height are recalled.
    pub check_height: f32,
    pub recall_continent: i32,
    pub recall: [f32; 3],
    /// Bounds of the wait before a predicted crossing recalls a falling player.
    pub delay_min_ms: u32,
    pub delay_max_ms: u32,
}

/// The fall recall of `continent`, if it has one.
pub fn fall_teleport(continent: i32) -> Option<FallTeleport> {
    static TABLE: OnceLock<HashMap<i32, FallTeleport>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::FALL_TELEPORTS)
                .map(|row: Row| {
                    (
                        row.get(0),
                        FallTeleport {
                            check_height: row.get(1),
                            recall_continent: row.get(2),
                            recall: [row.get(3), row.get(4), row.get(5)],
                            delay_min_ms: row.get(6),
                            delay_max_ms: row.get(7),
                        },
                    )
                })
                .collect()
        })
        .get(&continent)
        .copied()
}

/// Where a dead player returns (`area/revive_points.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevivePoint {
    pub continent: i32,
    pub xyz: [f32; 3],
    /// Name of the region around the point (`StrSheet_Region`), which the death window shows.
    pub region: i32,
}

/// Edge of the map blocks that say which areas are looked at.
const MAP_BLOCK: f32 = 15_360.0;

/// An area (parent 0) or one of its nested sections.
struct ReviveNode {
    id: i32,
    parent: i32,
    priority: i32,
    heights: (f32, f32),
    /// The corners of a section, or the map blocks an area covers.
    fence: Vec<[f32; 2]>,
    point: Option<RevivePoint>,
}

fn revive_nodes(continent: i32) -> &'static [ReviveNode] {
    static TABLE: OnceLock<HashMap<i32, Vec<ReviveNode>>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            let mut table: HashMap<i32, Vec<_>> = HashMap::new();
            for row in rows(crate::tables::REVIVE_POINTS) {
                let parent: i32 = row.get(2);
                let heights = if parent == 0 {
                    (f32::MIN, f32::MAX)
                } else {
                    (row.get(4), row.get(5))
                };
                let point = (row.text(6) != "-").then(|| RevivePoint {
                    continent: row.get(6),
                    xyz: [row.get(7), row.get(8), row.get(9)],
                    region: row.get(10),
                });
                table.entry(row.get(0)).or_default().push(ReviveNode {
                    id: row.get(1),
                    parent,
                    priority: row.get(3),
                    heights,
                    fence: fence(&row, 11),
                    point,
                });
            }
            table
        })
        .get(&continent)
        .map_or(&[], Vec::as_slice)
}

/// The section with the highest priority at `xyz`, where a subsection goes before the section
/// around it. Outside all sections the area of the map block counts, and on a block without an
/// area the first area of the continent.
fn section_at(continent: i32, xyz: [f32; 3]) -> Option<&'static ReviveNode> {
    /// The innermost section at `xyz` below `node`; `best` is the priority to reach.
    fn descend<'a>(
        nodes: &'a [ReviveNode],
        node: &'a ReviveNode,
        xyz: [f32; 3],
        best: &mut i32,
    ) -> &'a ReviveNode {
        let mut found = node;
        for child in nodes.iter().filter(|child| child.parent == node.id) {
            if child.priority >= *best && fenced(&child.fence, child.heights, xyz) {
                found = descend(nodes, child, xyz, best);
                *best = found.priority;
            }
        }
        found
    }
    let nodes = revive_nodes(continent);
    let areas = || nodes.iter().filter(|node| node.parent == 0);
    let block = [xyz[0], xyz[1]].map(|value| (value / MAP_BLOCK).floor());
    let mut best = 0;
    let mut section: Option<&ReviveNode> = None;
    for area in areas().filter(|area| area.fence.contains(&block)) {
        let found = descend(nodes, area, xyz, &mut best);
        if section.is_none_or(|known| known.priority <= found.priority) {
            section = Some(found);
        }
    }
    let first_block = |area: &&ReviveNode| (area.fence[0][0] as i32, area.fence[0][1] as i32);
    section.or_else(|| areas().min_by_key(first_block))
}

/// The revive point for a death at `xyz`. `None` where neither the section nor anything around
/// it names a point.
pub fn revive_point(continent: i32, xyz: [f32; 3]) -> Option<RevivePoint> {
    section_at(continent, xyz)?.point
}

/// Where a Safe Haven scroll read at `xyz` leads: the revive point, except in the sections of
/// `area/scroll_points.tsv`, such as dungeons, which send the reader back to a town.
pub fn scroll_point(continent: i32, xyz: [f32; 3]) -> Option<RevivePoint> {
    static TABLE: OnceLock<HashMap<i32, Option<RevivePoint>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::SCROLL_POINTS)
            .map(|row| {
                let point = (row.text(2) != "-").then(|| RevivePoint {
                    continent: row.get(2),
                    xyz: [row.get(3), row.get(4), row.get(5)],
                    region: row.get(6),
                });
                (row.get(1), point)
            })
            .collect()
    });
    let section = section_at(continent, xyz)?;
    table.get(&section.id).copied().unwrap_or(section.point)
}
