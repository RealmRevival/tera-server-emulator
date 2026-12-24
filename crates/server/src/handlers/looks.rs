// SPDX-License-Identifier: AGPL-3.0-only
//! Items that change how a character looks and what it is called.

mod names;

use std::{io, sync::Arc};

use tera_datacenter::{LookVoucher, RuntimeCatalog};
use tera_protocol::opcode;

use crate::{
    handlers::guild,
    persistence::Database,
    session::ServerContext,
    world::{StackRef, Visit},
};

/// What the character is about to change. The windows of these items tell the server nothing when
/// the player closes them, so an offer keeps nobody from anything else.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Offer {
    item: u32,
    instance: Option<i64>,
}

/// Uses a voucher; `None` for other items.
pub(crate) async fn use_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match catalog.items.looks().voucher(item) {
        Some(LookVoucher::Name) => names::open(db, visit, Offer { item, instance })
            .await
            .map(Some),
        _ => Ok(None),
    }
}

pub(crate) async fn dispatch(
    ctx: &ServerContext,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    match code {
        opcode::C_REQUEST_USABLE_CHARACTER_NAME => names::check(ctx, visit, packet).await,
        opcode::C_REQUEST_CHANGE_CHARACTER_NAME => names::change(ctx, visit, packet).await,
        _ => Ok(Vec::new()),
    }
}

/// Whether the player still has what `offer` was opened with, and nothing else uses it.
async fn holds(db: Database, visit: &Visit, offer: Offer) -> io::Result<bool> {
    let stack = StackRef::new(offer.instance.unwrap_or(0), offer.item);
    let owner = visit.character().Id;
    if visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack) {
        return Ok(false);
    }
    crate::persistence::with_database(db, move |store| {
        let bag = store.items(owner, tera_database::Container::Inventory);
        let bag = bag.map_err(io::Error::other)?;
        let fits = |id: i64| offer.instance.is_none_or(|wanted| wanted == id);
        Ok(bag
            .iter()
            .any(|entry| entry.template == offer.item && fits(entry.db_id)))
    })
    .await
}
