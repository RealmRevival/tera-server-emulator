// SPDX-License-Identifier: AGPL-3.0-only
//! Mail. The client opens its mailbox window with contract 8 and asks for the lists itself. It
//! attaches an item with `C_SET_SEND_PARCEL_ITEM` and sends with `C_SEND_PARCEL`.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Letter, MailPage, Mailbox, SendParcel, TakeParcel};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    online::Players,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// The contract type of the client's mailbox window.
const CONTRACT: i32 = 8;
/// Mails from players a mailbox holds.
const MOST_MAILS: u32 = 100;
/// Days until a mail expires.
const LIFETIME_S: i64 = 180 * 86_400;
/// The longest title and text, in UTF-16 units.
const TITLE: usize = 64;
const BODY: usize = 500;
static NEXT_ID: AtomicI32 = AtomicI32::new(30_000);

/// A parcel being written: its contract and the attached stack (instance, item, amount).
#[derive(Clone, Copy)]
pub struct Draft {
    id: i32,
    item: Option<(i64, u32, u32)>,
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let owner = visit.character().Id;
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
        opcode::C_LIST_PARCEL => list(db, owner, C_LIST_PARCEL::decode(packet)?)
            .await
            .map(Some),
        opcode::C_SHOW_PARCEL_MESSAGE => {
            let id = C_SHOW_PARCEL_MESSAGE::decode(packet)?.Id;
            let body = with_database(db.clone(), move |store| {
                store.open_parcel(owner, id).map_err(io::Error::other)
            })
            .await?;
            let Some(body) = body else {
                return Ok(Some(Vec::new()));
            };
            Ok(Some(vec![
                S_SHOW_PARCEL_MESSAGE { Body: body, Id: id }.encode()?,
                counters(db, owner).await?,
            ]))
        }
        opcode::C_RECV_PARCEL => {
            let request = C_RECV_PARCEL::decode(packet)?;
            if !is_open(visit, request.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let taken = take(db, catalog, visit, vec![request.Id]).await?;
            let mut frames = vec![
                S_RECV_PARCEL {
                    Success: taken.ids == [request.Id],
                    Id: request.Id,
                }
                .encode()?,
            ];
            frames.extend(taken.frames);
            Ok(Some(frames))
        }
        opcode::C_DELETE_PARCEL => {
            let request = C_DELETE_PARCEL::decode(packet)?;
            if !is_open(visit, request.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let mailbox = if request.SentBox {
                Mailbox::Sent
            } else {
                Mailbox::Received
            };
            let ids: Vec<u32> = request.Ids.into_iter().map(|entry| entry.Id).collect();
            let all = with_database(db.clone(), move |store| {
                store
                    .delete_parcels(owner, mailbox, &ids)
                    .map_err(io::Error::other)
            })
            .await?;
            let mut frames = vec![
                S_DELETE_PARCEL {
                    SentBox: request.SentBox,
                    Success: all,
                }
                .encode()?,
            ];
            frames.extend(system_message(
                if all {
                    "SMT_PARCEL_DELETE_PARCEL"
                } else {
                    "SMT_CANT_CHECK_BECAUSE_REG_ITEM"
                },
                &[],
            )?);
            frames.push(counters(db, owner).await?);
            Ok(Some(frames))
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
            let result = with_database(db.clone(), move |store| {
                let attachments = draft
                    .item
                    .map(|(instance, item, amount)| store.attachment(instance, item, amount))
                    .transpose()
                    .map_err(io::Error::other)?;
                let letter = Letter {
                    recipient: request.Recipient.trim(),
                    title: &cut(&request.Title, TITLE),
                    body: &cut(&request.Body, BODY),
                    money: 0,
                    fee: 0,
                    attachments: attachments.as_slice(),
                };
                store
                    .send_parcel(owner, &letter, MOST_MAILS)
                    .map_err(io::Error::other)
            })
            .await?;
            let message = match result {
                SendParcel::Sent(_) => "SMT_SENDPARCEL_OK",
                SendParcel::NoRecipient => "SMT_CANNOT_SENDPARCEL_NO_RECEIVER",
                SendParcel::Myself => "SMT_CANNOT_SENDPARCEL_MYSELF",
                SendParcel::Full => "SMT_CANNOT_SENDPARCEL_LIST_FULL",
                SendParcel::NoMoney => "SMT_CANNOT_SENDPARCEL_LOW_MONEY",
                SendParcel::BadItem => "SMT_CANNOT_PARCEL_THISITEM",
            };
            let mut frames = system_message(message, &[])?;
            if let SendParcel::Sent(target) = result {
                notify(db.clone(), players, target).await?;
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

/// Whether `contract` is the mailbox window this player has open.
fn is_open(visit: &Visit, contract: i32) -> bool {
    visit
        .contracts
        .parcel
        .as_ref()
        .is_some_and(|draft| draft.id == contract)
}

/// `text` without what follows its first `most` UTF-16 units.
fn cut(text: &str, most: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|character| {
            units += character.len_utf16();
            units <= most
        })
        .collect()
}

async fn list(db: Database, owner: i32, request: C_LIST_PARCEL) -> io::Result<Vec<Vec<u8>>> {
    let mailbox = match request.Box {
        0 => Mailbox::Received,
        1 => Mailbox::Sent,
        _ => return Ok(Vec::new()),
    };
    let MailPage {
        page,
        pages,
        total,
        parcels,
    } = with_database(db, move |store| {
        store
            .mail_page(owner, mailbox, request.Page, request.OnlyUnfinished)
            .map_err(io::Error::other)
    })
    .await?;
    let parcels = parcels
        .into_iter()
        .map(|parcel| ParcelListEntry {
            Items: parcel
                .items
                .into_iter()
                .map(|item| ParcelItemEntry {
                    DbId: item.instance,
                    Item: item.item as i32,
                    Amount: item.amount as i32,
                    EnchantCount: item.enchant as i32,
                    ..Default::default()
                })
                .collect(),
            Other: match mailbox {
                Mailbox::Received => parcel.sender,
                Mailbox::Sent => parcel.recipient,
            },
            Title: parcel.title,
            Id: parcel.id,
            Type: parcel.kind as i32,
            Status: parcel.status as i32,
            SentAt: parcel.sent_at,
            Money: parcel.money,
            AskedMoney: 0,
            ExpiresAt: parcel.sent_at + LIFETIME_S,
            WasRead: parcel.was_read,
        })
        .collect();
    Ok(vec![
        S_LIST_PARCEL_EX {
            Parcels: parcels,
            Box: request.Box,
            Page: page,
            Pages: pages,
            Total: total,
        }
        .encode()?,
    ])
}

/// What came out of the mailbox.
struct Taken {
    /// The emptied mails, in the order they were asked for.
    ids: Vec<u32>,
    /// The bag, what the player got, why it stopped, and the counters.
    frames: Vec<Vec<u8>>,
}

/// Takes the contents of one mail after the other. It stops at the first that fails and keeps
/// what it has.
async fn take(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    ids: Vec<u32>,
) -> io::Result<Taken> {
    let owner = visit.character().Id;
    let (taken, failure, slots) = with_database(db.clone(), move |store| {
        let before = inventory::bag_snapshot(store, owner)?;
        let mut taken = Vec::new();
        let mut failure = None;
        for id in ids {
            match store.claim_parcel(owner, id).map_err(io::Error::other)? {
                TakeParcel::Taken { money, items } => taken.push((id, money, items)),
                TakeParcel::AlreadyTaken => failure = Some("SMT_PARCEL_PE_PAID"),
                TakeParcel::BagFull => failure = Some("SMT_INVEN_FULL"),
                TakeParcel::Refused => failure = Some("SMT_CANNOT_RECEIVE_ITEM"),
            }
            if failure.is_some() {
                break;
            }
        }
        let after = inventory::bag_snapshot(store, owner)?;
        Ok((taken, failure, inventory::changed_slots(&before, &after)))
    })
    .await?;
    let mut frames = Vec::new();
    if !taken.is_empty() {
        frames.extend(inventory::initial(db.clone(), catalog, visit).await?);
        frames.extend(inventory::changed_slot_frame(slots)?);
    }
    for (_, money, items) in &taken {
        for item in items {
            frames.push(crate::combat::loot::enchanted_item_popup(
                &visit.character().Name,
                item.item,
                item.amount as i32,
                item.enchant,
            )?);
        }
        if *money > 0 {
            let money = money.to_string();
            frames.extend(system_message("SMT_LOOTED_MONEY", &[("Money", &money)])?);
        }
    }
    if let Some(failure) = failure {
        frames.extend(system_message(failure, &[])?);
    }
    frames.push(counters(db, owner).await?);
    Ok(Taken {
        ids: taken.into_iter().map(|(id, _, _)| id).collect(),
        frames,
    })
}

/// Unread mails and opened ones with contents: sent on entering the world and after every change.
pub(crate) async fn counters(db: Database, owner: i32) -> io::Result<Vec<u8>> {
    let (unread, inside) = with_database(db, move |store| {
        store.waiting_parcels(owner).map_err(io::Error::other)
    })
    .await?;
    S_PARCEL_READ_RECV_STATUS {
        Unread: unread,
        ReadUnclaimed: inside,
        Silent: false,
    }
    .encode()
}

/// The counters, when a mail is unread.
pub(crate) async fn unread(db: Database, owner: i32) -> io::Result<Option<Vec<u8>>> {
    let frame = counters(db, owner).await?;
    Ok((S_PARCEL_READ_RECV_STATUS::decode(&frame)?.Unread > 0).then_some(frame))
}

/// Tells `target`, if online, that its mailbox changed.
pub(crate) async fn notify(db: Database, players: &Players, target: i32) -> io::Result<()> {
    let notice = counters(db, target).await?;
    if let Some(player) = players.lock().players.values().find(|p| p.id == target) {
        let _ = player.mailbox.try_send(notice);
    }
    Ok(())
}

/// Closes the mailbox window.
fn cancelled(visit: &Visit, id: i32) -> io::Result<Vec<u8>> {
    S_CANCEL_CONTRACT {
        SenderId: visit.game_id(),
        Type: CONTRACT,
        Id: id,
        ..Default::default()
    }
    .encode()
}
