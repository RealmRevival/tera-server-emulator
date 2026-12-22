// SPDX-License-Identifier: AGPL-3.0-only
//! Buying more inventory slots (contract 37): eight at a time, for money or tickets in the
//! bag and for tickets alone in an extra pocket.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, ExpandOutcome, ExpansionCost};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

pub(super) const CONTRACT: i32 = 37;
/// `C_EXPAND_INVEN_POCKET@CostType`.
const TICKETS: i32 = 0;
const GOLD: i32 = 1;
static NEXT_ID: AtomicI32 = AtomicI32::new(50_000);

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.expansion = Some(id);
            let contract = S_REQUEST_CONTRACT {
                SenderName: visit.character().Name.clone(),
                SenderId: visit.game_id(),
                Type: CONTRACT,
                Id: id,
                ..Default::default()
            };
            Ok(Some(vec![contract.encode()?]))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if visit.contracts.expansion != Some(request.Id) {
                return Ok(Some(Vec::new()));
            }
            close(visit, request.Id).map(|frame| Some(vec![frame]))
        }
        opcode::C_EXPAND_INVEN_POCKET => {
            let request = C_EXPAND_INVEN_POCKET::decode(packet)?;
            if visit.contracts.expansion != Some(request.ContractId) {
                return Ok(Some(Vec::new()));
            }
            // The contract ends whether or not the expansion succeeds.
            let mut frames = expand(db, catalog, visit, &request).await?;
            frames.push(close(visit, request.ContractId)?);
            Ok(Some(frames))
        }
        _ => Ok(None),
    }
}

fn close(visit: &mut Visit, id: i32) -> io::Result<Vec<u8>> {
    visit.contracts.expansion = None;
    S_CANCEL_CONTRACT {
        SenderId: visit.game_id(),
        Type: CONTRACT,
        Id: id,
        ..Default::default()
    }
    .encode()
}

async fn expand(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    request: &C_EXPAND_INVEN_POCKET,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (container, tickets) = match (request.Pocket, request.CostType) {
        (0, GOLD) => (Container::Inventory, false),
        (0, TICKETS) => (Container::Inventory, true),
        (1, TICKETS) => (Container::Pocket, true),
        _ => return Ok(Vec::new()),
    };
    let rules = catalog.clone();
    let outcome = with_database(db.clone(), move |store| {
        if container == Container::Pocket
            && store
                .pocket_filter(owner)
                .map_err(io::Error::other)?
                .is_none()
        {
            return Ok(None);
        }
        let prices = &rules.inventory_expansion;
        let cost = match (container, tickets) {
            (_, false) => ExpansionCost::Gold(&prices.bag_gold),
            (Container::Pocket, true) => ExpansionCost::Tickets {
                items: &rules.items.pocket_slot_tickets,
                amounts: &prices.pocket_tickets,
            },
            (_, true) => ExpansionCost::Tickets {
                items: &rules.items.bag_slot_tickets,
                amounts: &prices.bag_tickets,
            },
        };
        store
            .expand_container(owner, container, cost)
            .map(Some)
            .map_err(io::Error::other)
    })
    .await?;
    match outcome {
        None => Ok(Vec::new()),
        Some(ExpandOutcome::Expanded(slots)) => {
            let mut frames = system_message(
                "SMT_INVEN_EXTENSION_SUCCESS",
                &[("SlotCount", &slots.to_string())],
            )?;
            frames.extend(inventory::initial(db, catalog, visit).await?);
            Ok(frames)
        }
        Some(ExpandOutcome::Limit) => system_message("SMT_INVEN_EXTENSION_FAILED_LIMIT120", &[]),
        Some(ExpandOutcome::CannotPay) => {
            let mut frames = if tickets {
                Vec::new()
            } else {
                system_message("SMT_INVEN_NOT_ENOUGH_MONEY", &[])?
            };
            frames.extend(system_message("SMT_INVEN_EXTENSION_FAILED_MONEY", &[])?);
            Ok(frames)
        }
    }
}
