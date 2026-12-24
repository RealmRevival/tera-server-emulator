// SPDX-License-Identifier: AGPL-3.0-only
//! Dyes (contract 43): the player puts a dye and a piece of gear or a costume into a window,
//! chooses a colour, and the dye is used up. The colour stays for some time or for good.
//!
//! The client chooses the colour, also the one of a dye that says it is random. The server draws
//! that one itself and takes only colours of the list for the others.

use std::sync::atomic::{AtomicI32, Ordering};

use tera_database::{Container, DyeOutcome, Item, Voucher};
use tera_datacenter::DyeChoice;
use tera_protocol::{packets::*, wire::Packet};

use super::*;
use crate::{
    handlers::{enchanting, inventory::details::ItemDetails},
    inventory,
    persistence::with_database,
    social::system_message,
};

pub(crate) const CONTRACT: i32 = 43;
static NEXT_ID: AtomicI32 = AtomicI32::new(80_000);

/// What lies in the window. The client may close it without a word, so it never counts as taken.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Window {
    pub id: i32,
    dye: Option<u32>,
    piece: Option<i64>,
    colour: u32,
}

/// Opens the window with a dye in it.
pub(super) async fn open(
    db: Database,
    visit: &mut Visit,
    offer: Offer,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 || !holds(db.clone(), visit, offer).await? {
        return Ok(Vec::new());
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let window = Window {
        id,
        dye: Some(offer.item),
        ..Default::default()
    };
    visit.contracts.dyeing = Some(window);
    let mut frames = enchanting::opened(visit, CONTRACT, id)?;
    frames.push(contents(db, visit, window).await?);
    Ok(frames)
}

pub(super) fn cancel(visit: &mut Visit, packet: &[u8]) -> io::Result<Option<Vec<Vec<u8>>>> {
    let request = C_CANCEL_CONTRACT::decode(packet)?;
    if request.Type != CONTRACT {
        return Ok(None);
    }
    let open = visit.contracts.dyeing.take_if(|open| open.id == request.Id);
    let ended = open.map(|open| enchanting::cancelled(visit, CONTRACT, open.id));
    ended.transpose().map(|frame| Some(Vec::from_iter(frame)))
}

async fn owned(db: Database, visit: &Visit, id: i64) -> io::Result<Option<Item>> {
    let owner = visit.character().Id;
    let item = with_database(db, move |store| {
        store.item(owner, id).map_err(io::Error::other)
    });
    let here = |item: &Item| {
        matches!(
            item.position.container,
            Container::Inventory | Container::Equipment
        )
    };
    Ok(item.await?.filter(here))
}

/// Shows what lies in the window.
async fn contents(db: Database, visit: &Visit, window: Window) -> io::Result<Vec<u8>> {
    let mut shown = S_ITEM_COLORING_BAG {
        Dye: window.dye.unwrap_or(0) as i32,
        ..Default::default()
    };
    if let Some(id) = window.piece
        && let Some(item) = owned(db, visit, id).await?
    {
        let (colour, left, ..) = ItemDetails(&item).dye(visit.clock.now());
        shown.DbId = item.db_id as u64;
        shown.Item = item.template as i32;
        shown.Enchant = item.enchant as i32;
        shown.Colour = colour;
        shown.SecondsLeft = left;
    }
    shown.encode()
}

pub(super) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let Some(mut window) = visit.contracts.dyeing else {
        return Ok(Vec::new());
    };
    match code {
        opcode::C_ITEM_COLORING_ADD_ITEM => {
            let id = C_ITEM_COLORING_ADD_ITEM::decode(packet)?.DbId as i64;
            let item = owned(db.clone(), visit, id).await?;
            let Some(item) = item.filter(|item| fits(&catalog, visit, item.template)) else {
                return system_message("SMT_CANNOT_REGISTER_ITEM", &[]);
            };
            window.piece = Some(item.db_id);
        }
        opcode::C_ITEM_COLORING_REMOVE_ITEM => {
            let id = C_ITEM_COLORING_REMOVE_ITEM::decode(packet)?.DbId as i64;
            window.piece = window.piece.filter(|&piece| piece != id);
        }
        opcode::C_CHANGE_ITEM_COLORING_POTION => {
            let item = C_CHANGE_ITEM_COLORING_POTION::decode(packet)?.Dye as u32;
            let offer = Offer {
                item,
                instance: None,
            };
            let known = catalog.items.looks().dye(item).is_some();
            if !known || !holds(db.clone(), visit, offer).await? {
                return Ok(Vec::new());
            }
            window.dye = Some(item);
        }
        opcode::C_REMOVE_COLORING_POTION => window.dye = None,
        opcode::C_ITEM_COLORING_SET_COLOR => {
            // The answer comes to the request that follows at once.
            window.colour = C_ITEM_COLORING_SET_COLOR::decode(packet)?.Colour;
            visit.contracts.dyeing = Some(window);
            return Ok(Vec::new());
        }
        _ => return dye(db, catalog, visit, window).await,
    }
    visit.contracts.dyeing = Some(window);
    Ok(vec![contents(db, visit, window).await?])
}

/// Whether `item` takes a dye, and is made for the class of the character.
fn fits(catalog: &RuntimeCatalog, visit: &Visit, item: u32) -> bool {
    let classes = catalog.items.wearers(item).classes;
    let own = u32::try_from(visit.character().Class).map_or(0, |class| 1 << class);
    catalog.items.looks().is_dyeable(item) && (classes == 0 || classes & own != 0)
}

async fn dye(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    mut window: Window,
) -> io::Result<Vec<Vec<u8>>> {
    let failed = || Ok(vec![S_RESULT_ITEM_COLORING { Success: false }.encode()?]);
    let (Some(kind), Some(id)) = (window.dye, window.piece) else {
        return failed();
    };
    let Some(list) = catalog.items.looks().dye(kind) else {
        return failed();
    };
    let colour = match list.choice {
        DyeChoice::Random => Some(
            catalog
                .items
                .looks()
                .drawn(getrandom::u32().unwrap_or_default()),
        ),
        _ => list.nearest(window.colour),
    };
    let Some(colour) = colour else {
        return failed();
    };
    let Some(item) = owned(db.clone(), visit, id).await? else {
        return failed();
    };
    let offer = Offer {
        item: kind,
        instance: None,
    };
    let owner = visit.character().Id;
    let piece = StackRef::new(id, item.template);
    let busy = visit.contracts.holds(piece) || visit.online().lock().offers(owner, piece);
    if visit.vitals().hp <= 0
        || busy
        || !fits(&catalog, visit, item.template)
        || !holds(db.clone(), visit, offer).await?
    {
        return failed();
    }
    let voucher = Voucher {
        item: kind,
        instance: None,
    };
    let (template, seconds) = (item.template, list.hours.map(|hours| hours * 3_600));
    let outcome = with_database(db.clone(), move |store| {
        store
            .dye(owner, voucher, (template, id), colour, seconds)
            .map_err(io::Error::other)
    });
    match outcome.await? {
        DyeOutcome::Dyed => {}
        DyeOutcome::SameColour => return system_message("SMT_CAN_NOT_CHANGE_SAME_COLOR", &[]),
        DyeOutcome::Lasting => {
            let message = "SMT_ITEM_COLORING_MSGBOX_CANNOT_EXECUTE_MESSAGE";
            return system_message(message, &[]);
        }
        DyeOutcome::Missing => return failed(),
    }
    let mut frames = vec![S_RESULT_ITEM_COLORING { Success: true }.encode()?];
    let name = format!("@item:{template}");
    frames.extend(system_message(
        "SMT_CHANGE_COLOR_PROGRESS_SUCCESS",
        &[("ItemName", &name)],
    )?);
    let worn = item.position.container == Container::Equipment;
    frames.extend(inventory::refresh_after_upgrade(db.clone(), catalog, visit, worn).await?);
    // The next dye of the kind lies ready, if there is one.
    if !holds(db.clone(), visit, offer).await? {
        window.dye = None;
    }
    window.colour = 0;
    visit.contracts.dyeing = Some(window);
    frames.push(contents(db, visit, window).await?);
    Ok(frames)
}
