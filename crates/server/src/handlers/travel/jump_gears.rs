// SPDX-License-Identifier: AGPL-3.0-only
//! Jump gears throw whoever uses them to another place of the map (`area/jump_gears.tsv`).

use super::*;
use crate::social::system_message;

/// The player presses the key on a gear.
pub(crate) fn jump(visit: &mut Visit, packet: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let request = C_USE_JUMPGEAR::decode(packet)?;
    let zone = visit.location().0;
    let gear = tera_assets::jump_gear(zone, request.Gear)
        .filter(|gear| gear.kind == request.Kind && visit.stands_on(gear));
    let Some(gear) = gear.filter(|_| !occupied(visit) && visit.reacting().is_none()) else {
        return Ok(Vec::new());
    };
    if let Some(&missing) = gear.needs.iter().find(|&&id| !visit.has_abnormality(id)) {
        let name = format!("@creature:{}#{}", gear.npc.0, gear.npc.1);
        let missing = format!("@abnormal:{missing}");
        return system_message(
            "SMT_JUMPGEAR_REQUIRED_ABNORMALITY",
            &[("JumpGearName", &name), ("AbnormalName", &missing)],
        );
    }
    let mut frames = end_dealings(visit)?;
    frames.extend(visit.set_mount(0, 0)?);
    if gear.ends_needs {
        frames.extend(visit.end_abnormalities(|id| gear.needs.contains(&id))?);
    }
    visit.jump_off(gear);
    let [x, y, z] = gear.landing;
    let thrown = S_USE_JUMPGEAR {
        GameId: visit.game_id(),
        Kind: gear.kind,
        DestX: x,
        DestY: y,
        DestZ: z,
    }
    .encode()?;
    visit.broadcast_space_except(&thrown);
    frames.push(thrown);
    Ok(frames)
}

/// The jumper tells how far it is. Others see it at the same point of its arc; where that is, the
/// server knows better.
pub(crate) fn follow(visit: &mut Visit, packet: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let report = C_JUMPGEAR_LOCATION::decode(packet)?;
    let Some(gear) = visit
        .follow_jump()?
        .filter(|_| (0.0..=1.0).contains(&report.Progress))
    else {
        return Ok(Vec::new());
    };
    let ([x, y, z], [to_x, to_y, to_z]) = (visit.location().1, gear.landing);
    let frame = S_JUMPGEAR_LOCATION {
        GameId: visit.game_id(),
        Kind: gear.kind,
        State: report.State,
        X: x,
        Y: y,
        Z: z,
        DestX: to_x,
        DestY: to_y,
        DestZ: to_z,
        Unknown: 0.0,
        Progress: report.Progress,
    }
    .encode()?;
    visit.broadcast_space_except(&frame);
    Ok(Vec::new())
}

/// The jumper stands on the ground again.
pub(crate) fn land(visit: &mut Visit, packet: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let report = C_ARRIVE_AT_JUMPGEAR_DESTINATION::decode(packet)?;
    let Some(gear) = visit.land_jump(report.Heading)? else {
        return Ok(Vec::new());
    };
    let [x, y, z] = gear.landing;
    let frame = S_ARRIVE_AT_JUMPGEAR_DESTINATION {
        GameId: visit.game_id(),
        Kind: gear.kind,
        Heading: report.Heading,
        X: x,
        Y: y,
        Z: z,
    }
    .encode()?;
    visit.broadcast_space_except(&frame);
    let mut frames = vec![frame];
    frames.extend(visit.fetch_followers()?);
    Ok(frames)
}
