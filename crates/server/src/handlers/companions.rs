// SPDX-License-Identifier: AGPL-3.0-only

use std::{io, time::Duration};

use tera_protocol::{packets::S_NPC_LOCATION, wire::Packet};
use tokio::time::Instant;

use crate::online::Online;

const TICK: Duration = Duration::from_millis(100);
const STOP_RANGE: f32 = 95.0;
const SPEED: i16 = 220;

pub fn follow(online: &mut Online, owner: i32) -> io::Result<Option<Vec<u8>>> {
    online.reconcile_companions(owner)?;
    let Some(player) = online.players.get_mut(&owner) else {
        return Ok(None);
    };
    let Some(actor) = &mut player.companion else {
        return Ok(None);
    };
    let delta = [player.x - actor.X, player.y - actor.Y, player.z - actor.Z];
    let distance = delta.iter().map(|value| value.powi(2)).sum::<f32>().sqrt();
    if distance <= STOP_RANGE + 0.01 {
        return Ok(None);
    }
    let step = (f32::from(SPEED) * TICK.as_secs_f32()).min(distance - STOP_RANGE);
    let offset = delta.map(|value| value * step / distance);
    let destination = [
        actor.X + offset[0],
        actor.Y + offset[1],
        actor.Z + offset[2],
    ];
    let angle = delta[1].atan2(delta[0]);
    let heading = (angle * (32768.0 / std::f32::consts::PI)) as i32 as i16;
    let frame = S_NPC_LOCATION {
        GameId: actor.GameId,
        X: actor.X,
        Y: actor.Y,
        Z: actor.Z,
        Heading: heading,
        Speed: SPEED,
        DestX: destination[0],
        DestY: destination[1],
        DestZ: destination[2],
        MoveType: 0,
    }
    .encode()?;
    [actor.X, actor.Y, actor.Z] = destination;
    actor.Heading = heading;
    let id = actor.GameId;
    for peer in online
        .players
        .values()
        .filter(|peer| peer.displayed_companions.get(&owner) == Some(&id))
    {
        let _ = peer.mailbox.try_send(frame.clone());
    }
    Ok(Some(frame))
}

pub fn next_tick() -> Instant {
    Instant::now() + TICK
}
