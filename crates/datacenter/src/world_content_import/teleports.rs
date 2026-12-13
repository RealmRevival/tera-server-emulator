// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn read_teleport(row: Node, native_zones: &HashMap<i32, i32>) -> Option<Value> {
    let (id, zone) = (integer(row, "uniqueId"), integer(row, "continentId"));
    if zone <= 0 || native_zones.get(&id).is_some_and(|native| *native != zone) {
        return None;
    }
    let mut position = row.attribute("pos")?.split(',');
    let (x, y, z) = (
        number(position.next())?,
        number(position.next())?,
        number(position.next())?,
    );
    if position.next().is_some() {
        return None;
    }
    let mut teleport =
        json!({"id": id, "zoneId": zone, "destination": {"zoneId": zone, "x": x, "y": y, "z": z}});
    if let Some(degrees) = number(row.attribute("dir")) {
        teleport["heading"] = json!(((degrees % 360.0 * (65536.0 / 360.0)) as i32) as i16);
    }
    Some(teleport)
}
