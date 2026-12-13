// SPDX-License-Identifier: AGPL-3.0-only

use std::{io, time::Duration};

use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::S_NPC_LOCATION, wire::Packet};
use tokio::time::Instant;

use crate::{
    actors,
    online::Online,
    persistence::{Database, with_database},
    social::system_chat,
    world::Visit,
};

const TICK: Duration = Duration::from_millis(100);
const STOP_RANGE: f32 = 95.0;
const SPEED: i16 = 220;

pub async fn command(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    message: &str,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let mut args = message.split_whitespace();
    if !args
        .next()
        .is_some_and(|command| command.eq_ignore_ascii_case("!companion"))
    {
        return Ok(None);
    }
    if visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    let arg = args.next();
    if args.next().is_some() || arg.is_some_and(|word| word.parse::<u32>().is_err()) {
        return system_chat("Use !companion, !companion <id> or !companion 0.").map(Some);
    }
    let item = arg.and_then(|word| word.parse::<u32>().ok());
    if item == Some(0) {
        let mut frames = visit.set_companion(None)?;
        frames.extend(system_chat("Companion dismissed.")?);
        return Ok(Some(frames));
    }
    let owner = visit.character().Id;
    let learned =
        with_database(db, move |db| db.companions(owner).map_err(io::Error::other)).await?;
    let Some(item) = item else {
        let message = if learned.is_empty() {
            "You have no registered companions.".to_owned()
        } else {
            let ids = learned
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            format!("Companions: {ids}. Use !companion <id> or !companion 0.")
        };
        return system_chat(&message).map(Some);
    };
    if let Some(template) = catalog.companion(item).filter(|_| learned.contains(&item)) {
        let (_, [x, y, z]) = visit.location();
        let mut actor = actors::spawn(template, [x - 80.0, y, z]);
        actor.Owner = visit.game_id();
        actor.Heading = visit.heading();
        actor.RunSpeed = SPEED;
        let mut frames = visit.set_companion(Some(actor))?;
        frames.extend(system_chat(&format!("Summoned companion #{item}."))?);
        return Ok(Some(frames));
    }
    system_chat("That companion is unavailable.").map(Some)
}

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
