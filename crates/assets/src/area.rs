// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::{Row, rows};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;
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

/// A section of a map on which riding is forbidden somewhere (`area/riding.tsv`).
struct RidingSection {
    /// The priority, and how deep the section lies in others.
    rank: (i32, i32),
    ride: bool,
    heights: (f32, f32),
    /// Empty for a map without sections: it is all one.
    fence: Vec<[f32; 2]>,
}

/// Whether GF allows riding at `xyz` (`Section@ride`, which goes by its area where it says
/// nothing). The section of the highest priority there decides, the innermost of several.
pub fn may_ride(continent: i32, xyz: [f32; 3]) -> bool {
    static TABLE: OnceLock<HashMap<i32, Vec<RidingSection>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<i32, Vec<_>> = HashMap::new();
        for row in rows(crate::tables::RIDING) {
            let sections = row.text(8) != "-";
            let height = |column| if sections { row.get(column) } else { 0.0 };
            table.entry(row.get(0)).or_default().push(RidingSection {
                rank: (row.get(3), row.get(4)),
                ride: row.get::<u8>(5) != 0,
                heights: (height(6), height(7)),
                fence: if sections { fence(&row, 8) } else { Vec::new() },
            });
        }
        table
    });
    let sections = table.get(&continent).into_iter().flatten();
    sections
        .filter(|section| section.fence.is_empty() || fenced(&section.fence, section.heights, xyz))
        .max_by_key(|section| section.rank)
        .is_none_or(|section| section.ride)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn riding_goes_by_the_section_a_player_is_in() {
        // Section 71 of Velika, and the square above the city.
        assert!(!may_ride(7005, [-5_300.0, 9_700.0, 2_200.0]));
        assert!(may_ride(7005, [-543.0, 8_673.0, 2_181.0]));
        // The Bastion of Lok forbids it as an area, but its sections do not.
        assert!(may_ride(3001, [65_640.0, 10_515.0, -40.0]));
        // A map without sections goes by its area, any other place is free.
        assert!(!may_ride(3102, [0.0; 3]));
        assert!(may_ride(7004, [0.0; 3]));
    }
}

/// A jump gear of a map (`area/jump_gears.tsv`): whoever stands on it can be thrown to another
/// place of the same map.
#[derive(Debug)]
pub struct JumpGear {
    /// `JumpGearData` ID, which tells the client how the jump looks.
    pub kind: i32,
    heights: (f32, f32),
    fence: Vec<[f32; 2]>,
    pub landing: [f32; 3],
    /// From the use to the take-off, in the air, and from the touchdown to the first step.
    pub standby_ms: u32,
    pub jump_ms: u32,
    pub landing_ms: u32,
    /// Abnormalities without which it throws nobody.
    pub needs: Vec<u32>,
    /// The jump takes them away.
    pub ends_needs: bool,
    /// The hunting zone and template of the NPC that is the gear.
    pub npc: (u32, u32),
}

impl JumpGear {
    /// Whether `xyz` lies on the gear, or no farther than `margin` beside it.
    pub fn reaches(&self, xyz: [f32; 3], margin: f32) -> bool {
        let heights = (self.heights.0 - margin, self.heights.1 + margin);
        if fenced(&self.fence, heights, xyz) {
            return true;
        }
        let last = self.fence.last().copied().into_iter();
        let ends = last.chain(self.fence.iter().copied());
        (heights.0..=heights.1).contains(&xyz[2])
            && ends
                .zip(&self.fence)
                .any(|(from, &to)| beside([xyz[0], xyz[1]], from, to) <= margin)
    }
}

/// How far `point` is from the line between `from` and `to`.
fn beside(point: [f32; 2], from: [f32; 2], to: [f32; 2]) -> f32 {
    let (way, off) = (
        [to[0] - from[0], to[1] - from[1]],
        [point[0] - from[0], point[1] - from[1]],
    );
    let length = way[0] * way[0] + way[1] * way[1];
    let along = if length > 0.0 {
        ((off[0] * way[0] + off[1] * way[1]) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (off[0] - way[0] * along).hypot(off[1] - way[1] * along)
}

/// The jump gear in `territory` of `continent`.
pub fn jump_gear(continent: i32, territory: i32) -> Option<&'static JumpGear> {
    static TABLE: OnceLock<HashMap<(i32, i32), JumpGear>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::JUMP_GEARS)
            .map(|row| {
                let needs = match row.text(12) {
                    "-" => Vec::new(),
                    ids => ids.split(',').map(|id| id.parse().unwrap()).collect(),
                };
                let (zone, template) = row.text(14).split_once(':').unwrap();
                let gear = JumpGear {
                    kind: row.get(2),
                    heights: (row.get(3), row.get(4)),
                    fence: fence(&row, 5),
                    landing: [row.get(6), row.get(7), row.get(8)],
                    standby_ms: row.get(9),
                    jump_ms: row.get(10),
                    landing_ms: row.get(11),
                    needs,
                    ends_needs: row.get::<u8>(13) != 0,
                    npc: (zone.parse().unwrap(), template.parse().unwrap()),
                };
                ((row.get(0), row.get(1)), gear)
            })
            .collect()
    });
    table.get(&(continent, territory))
}

/// A campfire that an item lights (`area/campfires.tsv`), and what resting there gives.
#[derive(Debug)]
pub struct Campfire {
    /// The client's `Relax` ID of it.
    pub kind: u32,
    /// How far before its maker it burns.
    pub ahead: f32,
    pub radius: f32,
    pub height: f32,
    pub lasts: Duration,
    /// It looks weak for so long before it goes out.
    pub weak: Duration,
    /// How much faster skills cool down.
    pub cooldown_speed: f32,
    pub heals_every: Duration,
    /// The share of the maximum HP that comes back each time.
    pub heals: f64,
}

/// The campfire in `item`.
pub fn campfire_of(item: u32) -> Option<&'static Campfire> {
    static TABLE: OnceLock<HashMap<u32, Campfire>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let time = |row: &Row, column| Duration::from_millis(row.get(column));
        rows(crate::tables::CAMPFIRES)
            .map(|row| {
                let fire = Campfire {
                    kind: row.get(1),
                    ahead: row.get(2),
                    radius: row.get(3),
                    height: row.get(4),
                    lasts: time(&row, 5),
                    weak: time(&row, 6),
                    cooldown_speed: row.get(7),
                    heals_every: time(&row, 8),
                    heals: row.get(9),
                };
                (row.get(0), fire)
            })
            .collect()
    });
    table.get(&item)
}

/// Whether the time of an abnormality stands still at a campfire
/// (`combat/abnormality_rests.tsv`).
pub fn rests_at_campfire(abnormality: u32) -> bool {
    static TABLE: OnceLock<HashSet<u32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::ABNORMALITY_RESTS);
        rows.map(|row| row.get(0)).collect()
    });
    table.contains(&abnormality)
}
