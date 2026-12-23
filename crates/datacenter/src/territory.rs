// SPDX-License-Identifier: AGPL-3.0-only

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestArea {
    pub zone_id: i32,
    pub territory_id: i32,
    fence: Vec<Vertex>,
    min_z: f32,
    max_z: f32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Vertex {
    x: f32,
    y: f32,
}

impl QuestArea {
    pub fn new(
        zone_id: i32,
        territory_id: i32,
        fence: Vec<(f32, f32)>,
        min_z: f32,
        max_z: f32,
    ) -> Self {
        Self {
            zone_id,
            territory_id,
            fence: fence.into_iter().map(|(x, y)| Vertex { x, y }).collect(),
            min_z,
            max_z,
        }
    }

    pub fn contains(&self, (zone, xyz): (i32, [f32; 3])) -> bool {
        zone == self.zone_id
            && (self.min_z..=self.max_z).contains(&xyz[2])
            && self.fence.len() >= 3
            && fence_contains(self.fence.iter().map(|vertex| (vertex.x, vertex.y)), xyz)
    }

    /// A place inside the area: the middle of the longest inner stretch over half its depth.
    pub fn point_inside(&self) -> Option<[f32; 3]> {
        let bound = |pick: fn(f32, f32) -> f32, axis: fn(&Vertex) -> f32| {
            self.fence.iter().map(axis).reduce(pick)
        };
        let (west, east) = (bound(f32::min, |v| v.x)?, bound(f32::max, |v| v.x)?);
        let (south, north) = (bound(f32::min, |v| v.y)?, bound(f32::max, |v| v.y)?);
        let z = (self.min_z + self.max_z) / 2.0;
        // The rows nearest the middle come first.
        [32, 24, 40, 16, 48, 8, 56, 4, 60]
            .into_iter()
            .find_map(|row| {
                let y = south + (north - south) * row as f32 / 64.0;
                let inside: Vec<_> = (0..=64)
                    .map(|column| [west + (east - west) * column as f32 / 64.0, y, z])
                    .collect();
                inside
                    .split(|&point| !self.contains((self.zone_id, point)))
                    .max_by_key(|stretch| stretch.len())
                    .and_then(|stretch| stretch.get(stretch.len() / 2).copied())
            })
    }

    pub fn entered(&self, before: Option<(i32, [f32; 3])>, now: (i32, [f32; 3])) -> bool {
        self.contains(now) && before.is_none_or(|location| !self.contains(location))
    }
}

/// Even-odd point-in-polygon test of `xyz` on the ground against the fence outline.
pub fn fence_contains(
    fence: impl Iterator<Item = (f32, f32)> + Clone,
    [x, y, _]: [f32; 3],
) -> bool {
    let Some(mut previous) = fence.clone().last() else {
        return false;
    };
    let mut inside = false;
    for vertex in fence {
        if (vertex.1 > y) != (previous.1 > y)
            && x < (previous.0 - vertex.0) * (y - vertex.1) / (previous.1 - vertex.1) + vertex.0
        {
            inside = !inside;
        }
        previous = vertex;
    }
    inside
}

/// The horizontal distance from a place to the nearest side of a fence; endless without one.
pub(crate) fn fence_distance(fence: &[[f32; 2]], [x, y, _]: [f32; 3]) -> f32 {
    let sides = fence.iter().zip(fence.iter().cycle().skip(1));
    sides
        .map(|(a, b)| {
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let along = (x - a[0]) * dx + (y - a[1]) * dy;
            let share = (along / (dx * dx + dy * dy).max(f32::EPSILON)).clamp(0.0, 1.0);
            (x - a[0] - dx * share).hypot(y - a[1] - dy * share)
        })
        .fold(f32::INFINITY, f32::min)
}
