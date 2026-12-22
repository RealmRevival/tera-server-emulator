// SPDX-License-Identifier: AGPL-3.0-only
//! The Village Atlas: using it opens contract 54 with the list of villages, and the player's
//! choice (`C_TELEPORT_TO_VILLAGE`) casts the item's skill like a teleport scroll. Neither works
//! in a fight.

use std::io;

use tera_datacenter::{RecallTarget, RuntimeCatalog};
use tera_protocol::{packets::*, wire::Packet};

use super::{Offer, close, scrolls};
use crate::{persistence::Database, social::system_message, world::Visit};

/// Opens the village list of the atlas `item`.
pub(super) async fn open(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    item: u32,
    db_id: Option<i64>,
) -> io::Result<Vec<Vec<u8>>> {
    if !scrolls::ready(catalog, visit, item) {
        return Ok(Vec::new());
    }
    if !scrolls::holds(db, visit, item, db_id).await? {
        return system_message("SMT_NO_ITEM", &[]);
    }
    if super::occupied(visit) || visit.combat.in_combat() {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let mut frames = super::open(visit, Offer::Villages { item, db_id })?;
    frames.push(
        S_VILLAGE_LIST_TO_TELEPORT {
            Villages: catalog
                .villages()
                .into_iter()
                .map(|village| VillageEntry {
                    Region: village.region,
                    Continent: village.continent,
                    X: village.xyz[0],
                    Y: village.xyz[1],
                    Z: village.xyz[2],
                })
                .collect(),
        }
        .encode()?,
    );
    Ok(frames)
}

/// `C_TELEPORT_TO_VILLAGE`: the choice from an open list, which it closes.
pub(super) fn choose(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let region = C_TELEPORT_TO_VILLAGE::decode(packet)?.Region;
    let Some(Offer::Villages { item, db_id }) = visit.contracts.travel.map(|open| open.offer)
    else {
        return Ok(Vec::new());
    };
    if super::occupied(visit) || visit.combat.in_combat() {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let mut frames = close(visit)?;
    if let Some(village) = catalog
        .villages()
        .into_iter()
        .find(|village| village.region == region)
    {
        let target = RecallTarget::Place {
            continent: village.continent,
            xyz: village.xyz,
            region,
        };
        frames.extend(scrolls::cast(catalog, visit, item, db_id, target)?);
    }
    Ok(frames)
}
