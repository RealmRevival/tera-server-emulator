// SPDX-License-Identifier: AGPL-3.0-only
//! Items that light a campfire. What resting at one gives is in `state/world/rest.rs`.

use std::{io, sync::Arc};

use tera_database::Container;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::C_USE_ITEM, wire::Packet};

use crate::{
    inventory,
    npcs::WorldNpcs,
    persistence::{Database, with_database},
    session::ServerContext,
    social::system_message,
    world::Visit,
};

/// Answers the use of an item that holds a campfire, and nothing else.
pub(crate) async fn dispatch(
    ctx: &ServerContext,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if code != opcode::C_USE_ITEM {
        return Ok(None);
    }
    let request = C_USE_ITEM::decode(packet)?;
    if tera_assets::campfire_of(request.ItemId).is_none() {
        return Ok(None);
    }
    if !crate::item_sections::allows(visit, request.ItemId) {
        return system_message("SMT_CANT_USE_ITEM_MISS_AREA", &[]).map(Some);
    }
    let id = i64::try_from(request.DbId).ok().filter(|&id| id != 0);
    let bag = (ctx.db.clone(), &ctx.npcs);
    light(bag, ctx.catalog.clone(), visit, (request.ItemId, id)).await
}

/// Lights the campfire of `item`; `None` when it holds none.
async fn light(
    (db, npcs): (Database, &WorldNpcs),
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (item, id): (u32, Option<i64>),
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(fire) = tera_assets::campfire_of(item) else {
        return Ok(None);
    };
    let busy = visit.combat.in_combat() || visit.combat.active_skill_id().is_some();
    if visit.vitals().hp <= 0 || busy || visit.reacting().is_some() {
        return system_message("SMT_BATTLE_CONNOT_CAMPFIRE", &[]).map(Some);
    }
    let (space, (zone, [x, y, z])) = (visit.world_space(), visit.location());
    let (sin, cos) = crate::game::hit_area::facing(visit.heading()).sin_cos();
    let ahead = [x + fire.ahead * cos, y + fire.ahead * sin, z];
    let floor = crate::game::terrain::snap_z(zone, ahead);
    if visit.airborne() || visit.mount_id != 0 {
        return system_message("SMT_REST_CAMPFIRE_NOT_USE", &[]).map(Some);
    }
    let place = [ahead[0], ahead[1], floor.unwrap_or(z)];
    if npcs.lock().campfire_near(space, place, fire) {
        return system_message("SMT_REST_CAMPFIRE_EXIST", &[]).map(Some);
    }
    let owner = visit.character().Id;
    let taken = with_database(db.clone(), move |store| {
        let bag = store
            .items(owner, Container::Inventory)
            .map_err(io::Error::other)?;
        let held = bag
            .iter()
            .find(|held| held.template == item && id.is_none_or(|id| id == held.db_id));
        match held {
            Some(held) => store
                .remove_inventory_amount(owner, held.position.slot, 1)
                .map_err(io::Error::other),
            None => Ok(false),
        }
    })
    .await?;
    if !taken {
        return Ok(Some(Vec::new()));
    }
    {
        let mut npcs = npcs.lock();
        let online = visit.online().lock();
        npcs.light_campfire(&online, space, place, fire);
    }
    inventory::initial(db, catalog, visit).await.map(Some)
}
