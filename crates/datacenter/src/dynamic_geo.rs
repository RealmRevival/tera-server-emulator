// SPDX-License-Identifier: AGPL-3.0-only

//! Dynamic geometry restored from the historical `DynamicGeo_<continent>.xml` sheets: doors
//! that scripted events open and shuttles (lifts) that cycle through their stops or wait to be
//! called.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// A door of a continent. The client knows its mesh by `id`.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoDoor {
    pub zone_id: i32,
    pub id: u32,
    /// `auto`: the door starts open.
    #[serde(default, skip_serializing_if = "is_false")]
    pub open: bool,
}

/// A shuttle of a continent and the stops it cycles through.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoShuttle {
    pub zone_id: i32,
    pub id: u32,
    #[serde(default)]
    pub heading: i16,
    pub stops: Vec<ShuttleStop>,
    /// `auto="false"`: the shuttle rests until a dungeon event (`Shuttle`) or, with
    /// `step_on`, a passenger calls it; it then runs its stops to the end and the next call
    /// runs them back.
    #[serde(default, skip_serializing_if = "is_false")]
    pub manual: bool,
    /// `moveWhenStepOn`: a passenger getting in calls it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub step_on: bool,
}

/// A stop: where the shuttle waits `stop_ms`, then travels `move_ms` to the next stop.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShuttleStop {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub stop_ms: u32,
    #[serde(default)]
    pub move_ms: u32,
}

#[derive(Clone, Debug, Default)]
pub struct DynamicGeo {
    doors: HashMap<i32, Vec<GeoDoor>>,
    shuttles: HashMap<i32, Vec<GeoShuttle>>,
}

impl DynamicGeo {
    pub fn extend(&mut self, doors: Vec<GeoDoor>, shuttles: Vec<GeoShuttle>) {
        for door in doors {
            let list = self.doors.entry(door.zone_id).or_default();
            list.retain(|known| known.id != door.id);
            list.push(door);
        }
        for shuttle in shuttles
            .into_iter()
            .filter(|shuttle| !shuttle.stops.is_empty())
        {
            let list = self.shuttles.entry(shuttle.zone_id).or_default();
            list.retain(|known| known.id != shuttle.id);
            list.push(shuttle);
        }
    }

    pub fn doors(&self, zone_id: i32) -> &[GeoDoor] {
        self.doors.get(&zone_id).map_or(&[], Vec::as_slice)
    }

    pub fn shuttles(&self, zone_id: i32) -> &[GeoShuttle] {
        self.shuttles.get(&zone_id).map_or(&[], Vec::as_slice)
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}
