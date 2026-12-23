// SPDX-License-Identifier: AGPL-3.0-only
//! Binding an item (contract 32): gear and clothes of partners that bind when they are worn, and
//! crystals that bind to their gear. The client asks for the contract instead of moving such an item as long as it is
//! not bound, shows its own question once the server agrees, and a bar of five seconds after the
//! answer. Then the item is worn or sits in the gear, and is bound.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Clothes, Container};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{
    opcode,
    packets::*,
    wire::{Cursor, Packet, Record},
};

use super::enchanting::{cancelled, may_work};
use crate::{
    companions,
    inventory::{self, Consent},
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(super) const CONTRACT: i32 = 32;
/// Size of a [`BindItemContract`]. The client takes no other.
const DATA: usize = 24;
static NEXT_ID: AtomicI32 = AtomicI32::new(20000);

/// An item the player was asked about.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Binding {
    pub id: i32,
    item: i64,
    /// The same item as other contracts name it.
    stack: StackRef,
    consent: Agreed,
}

/// What the player agrees to.
#[derive(Clone, Copy, Debug)]
enum Agreed {
    /// The character uses the item itself.
    Own(Consent),
    /// The partner with this ID puts it on.
    Dress(u64, Clothes),
}

impl Binding {
    /// Whether this stack waits for the player's answer.
    pub(crate) fn holds(&self, stack: StackRef) -> bool {
        self.stack.overlaps(stack)
    }
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let current = visit.contracts.binding;
    let open = |id| current.filter(|contract| contract.id == id);
    match code {
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            request_binding(db, catalog, visit, request.Data)
                .await
                .map(Some)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if open(request.Id).is_none() {
                return Ok(Some(Vec::new()));
            }
            visit.contracts.binding = None;
            Ok(Some(vec![cancelled(visit, CONTRACT, request.Id)?]))
        }
        // The bar runs in the client; nothing has happened yet.
        opcode::C_BIND_ITEM_BEGIN_PROGRESS => {
            C_BIND_ITEM_BEGIN_PROGRESS::decode(packet)?;
            Ok(Some(Vec::new()))
        }
        opcode::C_BIND_ITEM_EXECUTE => {
            let request = C_BIND_ITEM_EXECUTE::decode(packet)?;
            let Some(contract) = open(request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            visit.contracts.binding = None;
            let mut frames = match contract.consent {
                _ if !may_work(visit) => system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[])?,
                Agreed::Own(consent) => {
                    inventory::bind(db, catalog, visit, contract.item, consent).await?
                }
                Agreed::Dress(partner, clothes) => {
                    companions::dress(db, catalog, visit, clothes, Some(partner)).await?
                }
            };
            frames.push(cancelled(visit, CONTRACT, contract.id)?);
            Ok(Some(frames))
        }
        _ => Ok(None),
    }
}

/// Whether the player can be asked now. Moving later does not take the question back.
fn may_ask(visit: &Visit) -> bool {
    may_work(visit) && !visit.moving() && visit.reacting().is_none() && !visit.airborne()
}

async fn request_binding(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    data: Vec<u8>,
) -> io::Result<Vec<Vec<u8>>> {
    if data.len() != DATA {
        return Ok(Vec::new());
    }
    let asked = BindItemContract::read(&data, &mut Cursor::at(&data, 0))?;
    if !may_ask(visit) {
        return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
    }
    let slot = u32::try_from(asked.EquipmentSlot).unwrap_or(0);
    let item = asked.DbId as i64;
    let owner = visit.character().Id;
    let found = with_database(db.clone(), move |store| {
        store.item(owner, item).map_err(io::Error::other)
    })
    .await?;
    let Some(found) = found else {
        return Ok(Vec::new());
    };
    let stack = StackRef::new(item, found.template);
    // An older question does not stand in the way of asking again.
    let older = visit.contracts.binding.take();
    let used = visit.contracts.holds(stack);
    visit.contracts.binding = older;
    if used {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let consent = if catalog.items.companion_style(found.template).is_some() {
        let bag = [Container::Inventory, Container::Pocket];
        if found.soulbound || !bag.contains(&found.position.container) {
            return Ok(Vec::new());
        }
        let clothes = Clothes {
            db_id: item,
            template: found.template,
        };
        match companions::may_dress(&catalog, visit, found.template)? {
            Ok(partner) => Agreed::Dress(partner, clothes),
            Err(refused) => return Ok(refused),
        }
    } else {
        match inventory::may_bind(db, catalog, visit, item, slot).await? {
            Some(Ok(consent)) => Agreed::Own(consent),
            Some(Err(refused)) => return Ok(refused.frames),
            None => return Ok(Vec::new()),
        }
    };
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.binding = Some(Binding {
        id,
        item,
        stack,
        consent,
    });
    let contract = S_REQUEST_CONTRACT {
        SenderName: visit.character().Name.clone(),
        SenderId: visit.game_id(),
        Type: CONTRACT,
        Id: id,
        Data: data,
        ..Default::default()
    };
    Ok(vec![contract.encode()?])
}
