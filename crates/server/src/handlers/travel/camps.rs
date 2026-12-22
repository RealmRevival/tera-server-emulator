// SPDX-License-Identifier: AGPL-3.0-only
//! Camps an NPC sends players to for a fee: contract 17 with the list of its menu. Every camp
//! can be chosen, visited before or not.

use std::io;

use tera_database::Fare;
use tera_protocol::{packets::*, wire::Packet};

use super::{Offer, close};
use crate::{persistence::Database, social::system_message, world::Visit};

/// Opens the camp list `menu`.
pub(crate) fn open(visit: &mut Visit, menu: i32) -> io::Result<Vec<Vec<u8>>> {
    let camps = tera_assets::camp_menu(menu);
    let mut frames = super::open(visit, Offer::Camps { menu })?;
    let (_, [x, y, z]) = visit.location();
    frames.push(
        S_TELEPORT_TO_CAMP {
            Camps: camps
                .iter()
                .map(|camp| CampEntry {
                    Id: camp.id,
                    X: camp.xyz[0],
                    Y: camp.xyz[1],
                    Z: camp.xyz[2],
                    Fee: camp.fee,
                    Usable: true,
                })
                .collect(),
            X: x,
            Y: y,
            Z: z,
            ..Default::default()
        }
        .encode()?,
    );
    Ok(frames)
}

/// `C_TELEPORT_TO_CAMP`: the choice from the open list. The list stays open when the player
/// cannot pay.
pub(super) async fn choose(
    db: Database,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let id = C_TELEPORT_TO_CAMP::decode(packet)?.Camp;
    let Some(Offer::Camps { menu }) = visit.contracts.travel.map(|open| open.offer) else {
        return Ok(Vec::new());
    };
    let Some(camp) = tera_assets::camp_menu(menu)
        .iter()
        .find(|camp| camp.id == id)
    else {
        return close(visit);
    };
    if visit.vitals().hp <= 0 || visit.combat.active_skill_id().is_some() {
        return Ok(Vec::new());
    }
    // The contract ends with the journey; its frames go out before the map loads.
    let open = visit.contracts.travel;
    let place = (camp.continent, camp.xyz);
    let heading = visit.heading();
    let fare = vec![Fare::Gold(camp.fee)];
    let Some(travel) = crate::teleports::travel_for(db, visit, place, heading, fare).await? else {
        return system_message("SMT_INVEN_NOT_ENOUGH_MONEY", &[]);
    };
    visit.contracts.travel = open;
    let mut frames = close(visit)?;
    frames.extend(travel);
    Ok(frames)
}
