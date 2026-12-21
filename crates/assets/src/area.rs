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
    pub fn contains(&self, [x, y, z]: [f32; 3]) -> bool {
        if z < self.min_z || z > self.max_z {
            return false;
        }
        // Even-odd ray cast over the fence polygon.
        let mut inside = false;
        let mut previous = self.fence[self.fence.len() - 1];
        for &point in &self.fence {
            if (point[1] > y) != (previous[1] > y)
                && x < (previous[0] - point[0]) * (y - point[1]) / (previous[1] - point[1])
                    + point[0]
            {
                inside = !inside;
            }
            previous = point;
        }
        inside
    }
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
                let fence = row
                    .text(8)
                    .split(',')
                    .map(|point| {
                        point
                            .split_once(':')
                            .and_then(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]))
                            .unwrap_or_else(|| {
                                panic!("{}:{}: invalid point {point}", row.name, row.line)
                            })
                    })
                    .collect();
                table.entry(row.get(0)).or_default().push(ItemSection {
                    area: row.get(1),
                    section: row.get(2),
                    min_z: row.get(3),
                    max_z: row.get(4),
                    enabled: ids(&row, 5),
                    disabled: ids(&row, 6),
                    sellable: ids(&row, 7),
                    fence,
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
