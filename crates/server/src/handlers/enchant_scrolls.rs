// SPDX-License-Identifier: AGPL-3.0-only
//! Enchantment scrolls (contract 94): one raises a piece of gear by the levels its row names. The
//! client asks for the contract when the player drops a scroll on gear, shows a bar, and names
//! both when it ends. Until then nothing has happened.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, Item, ItemCondition};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use super::enchanting::{
    PROGRESS_MOTION, SUCCESS_MOTION, cancelled, item_link, may_open, may_work, opened, play,
};
use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(crate) const CONTRACT: i32 = 94;
static NEXT_ID: AtomicI32 = AtomicI32::new(150_000);

const NOT_NOW: &str = "SMT_CANNOT_CONTINUE_CONTRACT";
const UNFIT: &str = "SMT_INVALID_ENCHANT_ITEM";

pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let frames = match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            if visit.combat.in_combat() || !may_open(visit) {
                return system_message(NOT_NOW, &[]).map(Some);
            }
            let mut frames = Vec::new();
            if let Some(older) = visit.contracts.scroll.take() {
                frames.push(cancelled(visit, CONTRACT, older)?);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.scroll = Some(id);
            frames.extend(opened(visit, CONTRACT, id)?);
            frames.push(play(visit, PROGRESS_MOTION)?);
            frames
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            match visit.contracts.scroll.take_if(|open| *open == request.Id) {
                Some(id) => vec![cancelled(visit, CONTRACT, id)?],
                None => Vec::new(),
            }
        }
        opcode::C_EQUIPMENT_ENCHANT_SCROLL_USE => {
            let request = C_EQUIPMENT_ENCHANT_SCROLL_USE::decode(packet)?;
            // Each use has a contract of its own, whatever comes of it.
            let Some(id) = visit.contracts.scroll.take() else {
                return Ok(Some(Vec::new()));
            };
            let mut frames = r#use(db, catalog, visit, request).await?;
            frames.push(cancelled(visit, CONTRACT, id)?);
            frames
        }
        _ => return Ok(None),
    };
    Ok(Some(frames))
}

/// The level that `scroll` gives `gear`, or the message for why it does nothing.
fn raised(catalog: &RuntimeCatalog, scroll: &Item, gear: &Item) -> Result<u32, &'static str> {
    let items = &catalog.items;
    if !items.is_enchant_scroll(scroll.template) {
        return Err(UNFIT);
    }
    if gear.position.container != Container::Inventory {
        return Err("SMT_CANT_ENCHANTER_EQUIPPED_ITEM");
    }
    let row = items.enchant_row(gear.template).filter(|row| row.1 > 0);
    let Some((_, most)) = row.filter(|_| gear.amount == 1) else {
        return Err(UNFIT);
    };
    if gear.state.traits.unidentified > 0 {
        return Err("SMT_CANT_ENCHANT_UNIDENTIFY_ITEM");
    }
    if gear.enchant >= most {
        return Err("SMT_CANT_ENCHANT_BECAUSE_ENCAHNT_LIMIT");
    }
    let raised = items.scrolled_level(scroll.template, gear.template, gear.enchant);
    let raised = raised.ok_or("SMT_CANNOT_USE_ENCHANTSCROLL")?;
    if gear.soulbound {
        Ok(raised)
    } else {
        Err("SMT_CANNOT_INHERITANCE_EQUIP_ITEM")
    }
}

async fn r#use(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_EQUIPMENT_ENCHANT_SCROLL_USE,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.in_combat() || !may_work(visit) {
        return system_message(NOT_NOW, &[]);
    }
    let owner = visit.character().Id;
    let named = [request.ScrollId, request.DbId].map(|id| id as i64);
    let found = with_database(db.clone(), move |store| {
        let read = |id| store.item(owner, id).map_err(io::Error::other);
        Ok((read(named[0])?, read(named[1])?))
    });
    let (Some(scroll), Some(gear)) = found.await? else {
        return system_message(UNFIT, &[]);
    };
    if scroll.position.container != Container::Inventory {
        return system_message(UNFIT, &[]);
    }
    for item in [&scroll, &gear] {
        // Any scroll of the kind pays.
        let id = if item.db_id == gear.db_id {
            item.db_id
        } else {
            0
        };
        let stack = StackRef::new(id, item.template);
        if visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack) {
            return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
        }
    }
    let level = match raised(&catalog, &scroll, &gear) {
        Ok(level) => level,
        Err(refusal) => return system_message(refusal, &[]),
    };
    let after = ItemCondition {
        enchant: level,
        ..gear.condition()
    };
    let (before, kind) = (gear.clone(), scroll.template);
    let done = with_database(db.clone(), move |store| {
        store
            .work_on_item(owner, &before, after, 0, &[(kind, 1)])
            .map_err(io::Error::other)
    });
    if !done.await? {
        return system_message(UNFIT, &[]);
    }
    let mut frames = inventory::refresh_after_upgrade(db, catalog, visit, false).await?;
    let name = item_link(&gear, level);
    frames.extend(system_message(
        "SMT_ENCHANT_SUCCEED",
        &[("ItemName", &name)],
    )?);
    frames.push(play(visit, SUCCESS_MOTION)?);
    let result = S_ENCHANT_SCROLL_RESULT {
        Success: true,
        DbId: gear.db_id as u64,
        ItemId: gear.template,
    };
    frames.push(result.encode()?);
    Ok(frames)
}
