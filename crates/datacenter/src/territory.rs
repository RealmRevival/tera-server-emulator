// SPDX-License-Identifier: AGPL-3.0-only

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct QuestArea {
    pub zone_id: i32,
    pub territory_id: i32,
    fence: Vec<Vertex>,
    min_z: f32,
    max_z: f32,
}

#[derive(Deserialize)]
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
