// SPDX-License-Identifier: AGPL-3.0-only
//! Buying more inventory slots (contract 37), eight at a time, for money or tickets in the bag and
//! for tickets alone in an extra pocket; and opening extra pockets (contract 38). Two of these
//! cost a ticket each, a third one is the reward of an achievement.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, ExpandOutcome, ExpansionCost, PocketOutcome};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

const CONTRACT: i32 = 37;
const POCKET_CONTRACT: i32 = 38;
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
            let kind = C_REQUEST_CONTRACT::decode(packet)?.Type;
            if !matches!(kind, CONTRACT | POCKET_CONTRACT) {
                return Ok(None);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.expansion = Some((kind, id));
            let contract = S_REQUEST_CONTRACT {
                SenderName: visit.character().Name.clone(),
                SenderId: visit.game_id(),
                Type: kind,
                Id: id,
                ..Default::default()
            };
            Ok(Some(vec![contract.encode()?]))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if !matches!(request.Type, CONTRACT | POCKET_CONTRACT) {
                return Ok(None);
            }
            if visit.contracts.expansion != Some((request.Type, request.Id)) {
                return Ok(Some(Vec::new()));
            }
            close(visit, (request.Type, request.Id)).map(|frame| Some(vec![frame]))
        }
        opcode::C_EXPAND_INVEN_POCKET => {
            let request = C_EXPAND_INVEN_POCKET::decode(packet)?;
            let contract = (CONTRACT, request.ContractId);
            if visit.contracts.expansion != Some(contract) {
                return Ok(Some(Vec::new()));
            }
            // The contract ends whether or not the expansion succeeds.
            let mut frames = expand(db, catalog, visit, &request).await?;
            frames.push(close(visit, contract)?);
            Ok(Some(frames))
        }
        opcode::C_UNLOCK_POCKET => {
            let contract = (POCKET_CONTRACT, C_UNLOCK_POCKET::decode(packet)?.ContractId);
            if visit.contracts.expansion != Some(contract) {
                return Ok(Some(Vec::new()));
            }
            let mut frames = open_pocket(db, catalog, visit).await?;
            frames.push(close(visit, contract)?);
            Ok(Some(frames))
        }
        _ => Ok(None),
    }
}

fn close(visit: &mut Visit, (kind, id): (i32, i32)) -> io::Result<Vec<u8>> {
    visit.contracts.expansion = None;
    S_CANCEL_CONTRACT {
        SenderId: visit.game_id(),
        Type: kind,
        Id: id,
        ..Default::default()
    }
    .encode()
}

/// Opens the next extra pocket for a ticket.
async fn open_pocket(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let outcome = with_database(db.clone(), move |store| {
        let price = tera_assets::constant("pocket_ticket_price") as u32;
        let prices = vec![price; tera_assets::constant("pockets_for_tickets") as usize];
        store
            .buy_pocket(owner, tera_assets::pocket_tickets(), &prices)
            .map_err(io::Error::other)
    });
    match outcome.await? {
        PocketOutcome::Opened(slots) => opened(db, catalog, visit, slots).await,
        // The client offers no third one for a ticket.
        PocketOutcome::Limit => Ok(Vec::new()),
        PocketOutcome::CannotPay => system_message("SMT_INVEN_EXTENSION_FAILED_MONEY", &[]),
    }
}

/// Opens the pocket of an achievement that the character accomplished before there was one.
pub(crate) async fn settle(db: Database, visit: &Visit) -> io::Result<()> {
    let owner = visit.character().Id;
    let achievement = tera_assets::constant("pocket_achievement") as i32;
    with_database(db, move |store| {
        store
            .settle_pocket(owner, achievement)
            .map_err(io::Error::other)
    })
    .await?;
    Ok(())
}

async fn opened(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    slots: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let count = slots.to_string();
    let mut frames = system_message("SMT_INVEN_EXTENSION_SUCCESS", &[("SlotCount", &count)])?;
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

async fn expand(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    request: &C_EXPAND_INVEN_POCKET,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (container, tickets) = match (Container::bag(request.Pocket), request.CostType) {
        (Some(Container::Inventory), GOLD) => (Container::Inventory, false),
        (Some(container), TICKETS) => (container, true),
        _ => return Ok(Vec::new()),
    };
    let pocket = request.Pocket;
    let rules = catalog.clone();
    let outcome = with_database(db.clone(), move |store| {
        let pockets = store.pockets(owner).map_err(io::Error::other)?;
        if pocket as usize > pockets.len() {
            return Ok(None);
        }
        let prices = &rules.inventory_expansion;
        let cost = match (container, tickets) {
            (_, false) => ExpansionCost::Gold(&prices.bag_gold),
            (container, true) if container.is_pocket() => ExpansionCost::Tickets {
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
        Some(ExpandOutcome::Expanded(slots)) => opened(db, catalog, visit, slots).await,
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
