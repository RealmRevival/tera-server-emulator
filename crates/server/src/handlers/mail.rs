// SPDX-License-Identifier: AGPL-3.0-only
//! Sending parcels. The client opens the send window with contract 8, attaches an item
//! (`C_SET_SEND_PARCEL_ITEM`) and sends (`C_SEND_PARCEL`). Money, cash on delivery and the
//! window's own answers have no known layouts, so results show as system messages.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{NewParcel, SendParcel};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    online::Players,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// The contract type of the client's send window.
const CONTRACT: i32 = 8;
/// Parcels a mailbox holds, and the longest title and body kept (emulator limits).
const MAILBOX: u32 = 100;
const TITLE: usize = 64;
const BODY: usize = 1_000;
static NEXT_ID: AtomicI32 = AtomicI32::new(30_000);

/// A parcel being written: its contract and the attached stack (instance, item, amount).
#[derive(Clone, Copy)]
pub struct Draft {
    id: i32,
    item: Option<(i64, u32, u32)>,
}

impl Draft {
    pub(crate) fn holds(&self, stack: i64) -> bool {
        self.item.is_some_and(|(attached, _, _)| attached == stack)
    }
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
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
            visit.contracts.parcel = Some(Draft { id, item: None });
            Ok(Some(vec![
                S_REQUEST_CONTRACT {
                    SenderName: visit.character().Name.clone(),
                    SenderId: visit.game_id(),
                    Type: CONTRACT,
                    Id: id,
                    ..Default::default()
                }
                .encode()?,
            ]))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if visit
                .contracts
                .parcel
                .take_if(|draft| draft.id == request.Id)
                .is_none()
            {
                return Ok(Some(Vec::new()));
            }
            Ok(Some(vec![cancelled(visit, request.Id)?]))
        }
        opcode::C_SET_SEND_PARCEL_ITEM => {
            let request = C_SET_SEND_PARCEL_ITEM::decode(packet)?;
            if let Some(draft) = &mut visit.contracts.parcel
                && draft.id == request.ContractId
            {
                draft.item = (request.DbId != 0 && request.Amount > 0).then_some((
                    request.DbId as i64,
                    request.ItemId,
                    request.Amount,
                ));
                if draft.item.is_some() && !catalog.items.is_tradable(request.ItemId) {
                    draft.item = None;
                    return system_message("SMT_CANNOT_PARCEL_THISITEM", &[]).map(Some);
                }
            }
            Ok(Some(Vec::new()))
        }
        opcode::C_SEND_PARCEL => {
            let request = C_SEND_PARCEL::decode(packet)?;
            let Some(draft) = visit
                .contracts
                .parcel
                .filter(|draft| draft.id == request.ContractId)
            else {
                return Ok(Some(Vec::new()));
            };
            let character = visit.character();
            let (owner, sender) = (character.Id, character.Name.clone());
            let kept = |text: &str, most: usize| -> String { text.chars().take(most).collect() };
            let (title, body) = (kept(&request.Title, TITLE), kept(&request.Body, BODY));
            let result = with_database(db.clone(), move |store| {
                let (stack, item_id, item_amount) =
                    draft.item.map_or((None, 0, 0), |(stack, item, amount)| {
                        (Some(stack), item, amount)
                    });
                store
                    .send_parcel(
                        owner,
                        request.Recipient.trim(),
                        &NewParcel {
                            sender: &sender,
                            title: &title,
                            body: &body,
                            money: 0,
                            item_id,
                            item_amount,
                        },
                        stack,
                        MAILBOX,
                    )
                    .map_err(io::Error::other)
            })
            .await?;
            let message = match result {
                SendParcel::Sent(_) => "SMT_SENDPARCEL_SUCCESS",
                SendParcel::NoRecipient => "SMT_CANNOT_SENDPARCEL_NO_RECEIVER",
                SendParcel::Myself => "SMT_CANNOT_SENDPARCEL_MYSELF",
                SendParcel::Full => "SMT_CANNOT_SENDPARCEL_LIST_FULL",
                SendParcel::BadItem => "SMT_CANNOT_PARCEL_THISITEM",
            };
            let mut frames = system_message(message, &[])?;
            if let SendParcel::Sent(target) = result {
                let (unread, inside) = with_database(db.clone(), move |store| {
                    store.waiting_parcels(target).map_err(io::Error::other)
                })
                .await?;
                let notice = S_PARCEL_READ_RECV_STATUS {
                    Unread: unread,
                    ReadUnclaimed: inside,
                }
                .encode()?;
                if let Some(player) = players.lock().players.values().find(|p| p.id == target) {
                    let _ = player.mailbox.try_send(notice);
                }
                visit.contracts.parcel = None;
                frames.push(cancelled(visit, draft.id)?);
                if draft.item.is_some() {
                    frames.extend(inventory::initial(db, catalog, visit).await?);
                }
            }
            Ok(Some(frames))
        }
        _ => Ok(None),
    }
}

/// Closes the send window.
fn cancelled(visit: &Visit, id: i32) -> io::Result<Vec<u8>> {
    S_CANCEL_CONTRACT {
        SenderId: visit.game_id(),
        Type: CONTRACT,
        Id: id,
        ..Default::default()
    }
    .encode()
}
