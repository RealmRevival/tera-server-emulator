// SPDX-License-Identifier: AGPL-3.0-only

//! Imports the doors and shuttles of `DynamicGeo_<continent>.xml`.

use std::{io, path::Path};

use serde_json::Value;

use super::{children, files, integer, number, xml, xml_text};
use crate::{GeoDoor, GeoShuttle, ShuttleStop, runtime_extraction::read_position};

pub(super) fn import(directory: &Path) -> io::Result<(Vec<Value>, Vec<Value>)> {
    let mut doors = Vec::new();
    let mut shuttles = Vec::new();
    for (zone, path) in files(directory, "DynamicGeo_")? {
        let text = xml_text(&path)?;
        let doc = xml(&text, &path)?;
        let root = doc.root_element();
        for door in children(root, "DoorList").flat_map(|list| children(list, "Door")) {
            let Ok(id) = u32::try_from(integer(door, "id")) else {
                continue;
            };
            doors.push(serde_json::to_value(GeoDoor {
                zone_id: zone,
                id,
                open: door
                    .attribute("auto")
                    .is_some_and(|value| value.eq_ignore_ascii_case("true")),
            })?);
        }
        for shuttle in children(root, "ShuttleList").flat_map(|list| children(list, "Shuttle")) {
            let Ok(id) = u32::try_from(integer(shuttle, "id")) else {
                continue;
            };
            let mut stops: Vec<ShuttleStop> = Vec::new();
            for step in shuttle.descendants().filter(|row| row.has_tag_name("Step")) {
                match step
                    .attribute("pos")
                    .and_then(|pos| read_position(&mut pos.split(',')))
                {
                    Some([x, y, z]) => stops.push(ShuttleStop {
                        x,
                        y,
                        z,
                        stop_ms: integer(step, "stopMSec").max(0) as u32,
                        move_ms: 0,
                    }),
                    None => {
                        if let Some(last) = stops.last_mut() {
                            last.move_ms = integer(step, "moveMSec").max(0) as u32;
                        }
                    }
                }
            }
            if stops.len() < 2 {
                continue;
            }
            let heading =
                (number(shuttle.attribute("dir")).unwrap_or(0.0) * 65_536.0 / 360.0) as i32 as i16;
            let flag = |name| {
                shuttle
                    .attribute(name)
                    .is_some_and(|value| value.eq_ignore_ascii_case("true"))
            };
            shuttles.push(serde_json::to_value(GeoShuttle {
                zone_id: zone,
                id,
                heading,
                stops,
                manual: shuttle
                    .attribute("auto")
                    .is_some_and(|value| value.eq_ignore_ascii_case("false")),
                step_on: flag("moveWhenStepOn"),
            })?);
        }
    }
    Ok((doors, shuttles))
}
