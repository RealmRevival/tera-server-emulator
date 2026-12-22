// SPDX-License-Identifier: AGPL-3.0-only
//! "Unstuck" of the system menu (`C_MAIN_MENU_COMMAND_EXEC`). The client asks where it leads,
//! requests contract 16 after a yes, counts down (`WorldData/NearTown@countDownSec`, 10 s) and
//! reports the end; the player then goes to the revive point of the section.

use std::io;

use tera_assets::RevivePoint;
use tera_protocol::{packets::*, wire::Packet};

use super::{Offer, close};
use crate::{persistence::Database, social::system_message, world::Visit};

/// The menu entry in the client's commands.
const UNSTUCK: i32 = 1;
const ASK: i32 = 0;
const COUNT_DOWN: i32 = 1;
const LEAVE: i32 = 2;

fn town(visit: &Visit) -> Option<RevivePoint> {
    let (zone, xyz) = visit.location();
    tera_assets::revive_point(zone, xyz)
}

/// The server's step `action`, or a message where no town is known.
fn step(visit: &Visit, action: i32) -> io::Result<Vec<Vec<u8>>> {
    let Some(town) = town(visit) else {
        return system_message("SMT_ESCAPE_FAILED_REGION", &[]);
    };
    Ok(vec![
        S_MAIN_MENU_COMMAND {
            Menu: UNSTUCK,
            Action: action,
            DelaySec: 0,
            Region: town.region,
        }
        .encode()?,
    ])
}

pub(super) async fn command(
    db: Database,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let request = C_MAIN_MENU_COMMAND_EXEC::decode(packet)?;
    match (request.Menu, request.Action) {
        (UNSTUCK, ASK) => step(visit, ASK),
        (UNSTUCK, LEAVE) => {
            let counting = visit
                .contracts
                .travel
                .is_some_and(|open| matches!(open.offer, Offer::Unstuck));
            if !counting || visit.vitals().hp <= 0 {
                return Ok(Vec::new());
            }
            let mut frames = close(visit)?;
            if let Some(town) = town(visit) {
                let heading = visit.heading();
                frames.extend(
                    crate::teleports::travel(db, visit, town.continent, town.xyz, heading).await?,
                );
            }
            Ok(frames)
        }
        _ => Ok(Vec::new()),
    }
}

/// The contract request after the player's yes: starts the countdown. A fighting, dead or
/// casting player is too busy.
pub(super) fn count_down(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0
        || visit.combat.in_combat()
        || visit.combat.active_skill_id().is_some()
    {
        return system_message("SMT_ESCAPE_FAILED_BUSY", &[]);
    }
    if town(visit).is_none() {
        return system_message("SMT_ESCAPE_FAILED_REGION", &[]);
    }
    let mut frames = super::open(visit, Offer::Unstuck)?;
    frames.extend(step(visit, COUNT_DOWN)?);
    Ok(frames)
}
