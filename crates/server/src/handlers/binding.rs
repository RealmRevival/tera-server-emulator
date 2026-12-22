// SPDX-License-Identifier: AGPL-3.0-only
//! Binding a crystal to gear (contract 32). The client asks for it instead of moving a crystal
//! that binds, shows its own question once the server agrees, and a bar of five seconds after
//! the answer. The crystal then sits in the gear and belongs to its kind.
//!
//! The client uses the same contract for gear that binds when it is worn, which is not handled.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_datacenter::RuntimeCatalog;
use tera_protocol::{
    opcode,
    packets::*,
    wire::{Packet, Record},
};

use super::enchanting::{cancelled, may_open, may_work};
use crate::{
    inventory::{self, crystals::Gear},
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(super) const CONTRACT: i32 = 32;
/// Size of a [`BindItemContract`]. The client takes no other.
const DATA: usize = 24;
static NEXT_ID: AtomicI32 = AtomicI32::new(20000);

/// A crystal the player was asked about.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Binding {
    pub id: i32,
    crystal: i64,
    /// The same crystal as other contracts name it.
    stack: StackRef,
    gear: Gear,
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
            let mut frames = if may_work(visit) {
                inventory::bind_crystal(db, catalog, visit, contract.crystal, contract.gear).await?
            } else {
                system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[])?
            };
            frames.push(cancelled(visit, CONTRACT, contract.id)?);
            Ok(Some(frames))
        }
        _ => Ok(None),
    }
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
    let asked = BindItemContract::read(&data, &mut 0)?;
    if !may_open(visit) {
        return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
    }
    if visit.combat.in_combat() {
        return system_message("SMT_BATTLE_CANNOT_CUSTOMIZING_ITEM_USE", &[]);
    }
    let slot = u32::try_from(asked.EquipmentSlot).unwrap_or(0);
    let crystal = asked.DbId as i64;
    let owner = visit.character().Id;
    let found = with_database(db.clone(), move |store| {
        store.item(owner, crystal).map_err(io::Error::other)
    })
    .await?;
    let Some(found) = found else {
        return Ok(Vec::new());
    };
    let stack = StackRef::new(crystal, found.template);
    if visit.contracts.attached(stack) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let gear = match inventory::may_bind_crystal(db, catalog, visit, crystal, slot).await? {
        Some(Ok(gear)) => gear,
        Some(Err(refusal)) => return system_message(refusal, &[]),
        None => return Ok(Vec::new()),
    };
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.binding = Some(Binding {
        id,
        crystal,
        stack,
        gear,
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
