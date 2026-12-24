// SPDX-License-Identifier: AGPL-3.0-only
//! Mail. The client opens its mailbox window with contract 8 and asks for the lists itself. A
//! draft belongs to the window: the client fills its slots, money and fee only from the server's
//! answers. Nothing leaves the bag before `C_SEND_PARCEL`, which checks everything again.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{
    Attach, Attachment, Letter, MailLimits, MailPage, Mailbox, SendParcel, TakeParcel, TakenParcels,
};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    online::Players,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

/// The contract type of the client's mailbox window.
pub(super) const CONTRACT: i32 = 8;
// Curated limits and prices. The GF client data has none of them.
/// Mails from players a mailbox holds. The limit per account is this server's own: a mail costs
/// 50 copper, so without it one player could fill a mailbox for 5,000.
const LIMITS: MailLimits = MailLimits {
    mailbox: 100,
    account: 20,
};
const MOST_MONEY: i64 = 99_900_000_000;
/// What any mail costs. Money and items add one percent of their worth.
const BASE_FEE: i64 = 50;
/// How long a mail lasts, how often expired ones are looked for, and how many go at once.
const LIFETIME_S: i64 = 180 * 86_400;
const SWEEP: std::time::Duration = std::time::Duration::from_secs(20);
const SWEEP_SIZE: u32 = 50;
/// The longest title and text, in UTF-16 units.
const TITLE: usize = 64;
const BODY: usize = 500;
static NEXT_ID: AtomicI32 = AtomicI32::new(30_000);

/// Mails one request may name, and mails "take all" empties at once: everybody waits for the
/// database meanwhile. The client asks for the list again and shows what is left.
const MOST_NAMED: usize = 100;

/// The open mailbox window and the mail being written in it.
#[derive(Clone, Default)]
pub struct Draft {
    pub(super) id: i32,
    /// It may carry items and money (type 1).
    parcel: bool,
    items: Vec<Attachment>,
    money: i64,
}

impl Draft {
    /// Empties the draft; the window stays open.
    fn clear(&mut self) {
        self.items.clear();
        self.money = 0;
    }

    /// What sending it costs besides the money inside.
    fn fee(&self, catalog: &RuntimeCatalog) -> i64 {
        let worth = |entry: &Attachment| {
            i64::from(entry.amount).saturating_mul(catalog.items.buy_price(entry.item))
        };
        let items = self
            .items
            .iter()
            .map(worth)
            .fold(0_i64, i64::saturating_add);
        BASE_FEE + self.money / 100 + items / 100
    }

    fn fee_frame(&self, catalog: &RuntimeCatalog) -> io::Result<Vec<u8>> {
        S_SEND_PARCEL_TAX {
            ContractId: self.id,
            Fee: self.fee(catalog),
        }
        .encode()
    }

    fn money_frame(&self, success: bool) -> io::Result<Vec<u8>> {
        S_SET_SEND_PARCEL_MONEY {
            Success: success,
            ContractId: self.id,
            Money: self.money,
        }
        .encode()
    }

    /// Shows the emptied draft.
    fn cleared_frames(&self, catalog: &RuntimeCatalog) -> io::Result<Vec<Vec<u8>>> {
        Ok(vec![
            S_SET_SEND_PARCEL_ITEM {
                ContractId: self.id,
                ..Default::default()
            }
            .encode()?,
            self.money_frame(true)?,
            self.fee_frame(catalog)?,
        ])
    }

    /// Whether this stack is attached.
    pub(crate) fn holds(&self, stack: StackRef) -> bool {
        self.items
            .iter()
            .any(|entry| stack.overlaps(StackRef::new(entry.instance, entry.item)))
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
    let owner = visit.character().Id;
    match code {
        opcode::C_FINDNAME => {
            let request = C_FINDNAME::decode(packet)?;
            if !visit.name_questions.allows(tokio::time::Instant::now()) {
                return Ok(Some(Vec::new()));
            }
            let found = with_database(db, move |db| {
                let id = db.character_named(request.Name.trim());
                id.and_then(|id| id.map_or(Ok(None), |id| db.character_name(id)))
                    .map_err(io::Error::other)
            })
            .await?;
            let Some(name) = found else {
                return system_message("SMT_CANNOT_SENDPARCEL_NO_RECEIVER", &[]).map(Some);
            };
            let answer = S_FINDNAME {
                Name: name,
                Kind: request.Kind,
                ..Default::default()
            };
            Ok(Some(vec![answer.encode()?]))
        }
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.parcel = Some(Draft {
                id,
                ..Default::default()
            });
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
        opcode::C_RECV_PARCEL_EX => {
            let request = C_RECV_PARCEL_EX::decode(packet)?;
            if !is_open(visit, request.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let mut ids: Vec<u32> = request.Ids.into_iter().map(|entry| entry.Id).collect();
            ids.truncate(MOST_NAMED);
            let taken = take(db, catalog, visit, ids.clone()).await?;
            let mut frames = vec![
                S_RECV_PARCEL_EX {
                    Parcels: ids
                        .into_iter()
                        .map(|id| TakenParcelEntry {
                            Success: taken.ids.contains(&id),
                            Id: id,
                        })
                        .collect(),
                }
                .encode()?,
            ];
            frames.extend(taken.frames);
            Ok(Some(frames))
        }
        opcode::C_RECV_PARCEL_ALL => {
            if !is_open(visit, C_RECV_PARCEL_ALL::decode(packet)?.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let ids = with_database(db.clone(), move |store| {
                store
                    .full_parcels(owner, MOST_NAMED as u32)
                    .map_err(io::Error::other)
            })
            .await?;
            let taken = take(db, catalog, visit, ids).await?;
            let mut frames = vec![
                S_RECV_PARCEL_ALL {
                    Success: taken.complete,
                }
                .encode()?,
            ];
            frames.extend(taken.frames);
            Ok(Some(frames))
        }
        // Only cash on delivery goes back, and the client cannot ask for a price.
        opcode::C_RETURN_PARCEL => {
            let request = C_RETURN_PARCEL::decode(packet)?;
            if !is_open(visit, request.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let mut frames = vec![
                S_RETURN_PARCEL {
                    Success: false,
                    Id: request.Id,
                }
                .encode()?,
            ];
            frames.extend(system_message("SMT_PARCEL_CANT_SENDING_BACK", &[])?);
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
            let entries = request.Ids.into_iter().take(MOST_NAMED);
            let ids: Vec<u32> = entries.map(|entry| entry.Id).collect();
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
        opcode::C_SET_SEND_PARCEL_TYPE => {
            let request = C_SET_SEND_PARCEL_TYPE::decode(packet)?;
            let Some(draft) = draft(visit, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            // Type 2 is cash on delivery.
            if !matches!(request.Type, 0 | 1) {
                return Ok(Some(Vec::new()));
            }
            draft.parcel = request.Type == 1;
            draft.clear();
            draft.cleared_frames(&catalog).map(Some)
        }
        opcode::C_CLEAR_SEND_PARCEL => {
            let request = C_CLEAR_SEND_PARCEL::decode(packet)?;
            let Some(draft) = draft(visit, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            draft.parcel = false;
            draft.clear();
            Ok(Some(vec![draft.fee_frame(&catalog)?]))
        }
        opcode::C_CLOSE_SEND_PARCEL => {
            let request = C_CLOSE_SEND_PARCEL::decode(packet)?;
            if let Some(draft) = draft(visit, request.ContractId) {
                draft.clear();
            }
            Ok(Some(Vec::new()))
        }
        opcode::C_SET_SEND_PARCEL_MONEY => {
            let request = C_SET_SEND_PARCEL_MONEY::decode(packet)?;
            let purse = with_database(db, move |store| {
                store.money(owner).map_err(io::Error::other)
            })
            .await?;
            let Some(draft) = draft(visit, request.ContractId).filter(|draft| draft.parcel) else {
                return Ok(Some(Vec::new()));
            };
            let accepted = (0..=purse.min(MOST_MONEY)).contains(&request.Money);
            if accepted {
                draft.money = request.Money;
            }
            Ok(Some(vec![
                draft.money_frame(accepted)?,
                draft.fee_frame(&catalog)?,
            ]))
        }
        opcode::C_SET_SEND_PARCEL_ITEM => {
            let request = C_SET_SEND_PARCEL_ITEM::decode(packet)?;
            attach(db, &catalog, players, visit, request)
                .await
                .map(Some)
        }
        opcode::C_SEND_PARCEL => {
            let request = C_SEND_PARCEL::decode(packet)?;
            send(db, catalog, players, visit, request).await.map(Some)
        }
        _ => Ok(None),
    }
}

/// Whether `contract` is the mailbox window this player has open.
fn is_open(visit: &Visit, contract: i32) -> bool {
    let window = visit.contracts.parcel.as_ref();
    window.is_some_and(|draft| draft.id == contract)
}

/// The draft in the window `contract`, if it is open.
fn draft(visit: &mut Visit, contract: i32) -> Option<&mut Draft> {
    let window = visit.contracts.parcel.as_mut();
    window.filter(|draft| draft.id == contract)
}

/// Puts an item into a slot of the draft, or takes copies out again when the amount is negative.
async fn attach(
    db: Database,
    catalog: &RuntimeCatalog,
    players: &Players,
    visit: &mut Visit,
    request: C_SET_SEND_PARCEL_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let instance = request.DbId as i64;
    // Copies come from any stack of the item, so none of its stacks may be in use elsewhere.
    let stackable = catalog.items.max_stack(request.ItemId) > 1;
    let stack = StackRef::new(if stackable { 0 } else { instance }, request.ItemId);
    let in_use = visit.contracts.works_on(stack) || players.lock().offers(owner, stack);
    let Some(draft) = draft(visit, request.ContractId).filter(|draft| draft.parcel) else {
        return Ok(Vec::new());
    };
    let mut answer = S_SET_SEND_PARCEL_ITEM {
        ContractId: draft.id,
        DbId: instance,
        ItemId: request.ItemId as i32,
        Amount: request.Amount,
        ..Default::default()
    };
    let mut frames = Vec::new();
    if request.Amount < 0 {
        // The client names copies of a stackable item by instance 0, as they were answered.
        let removed = request.Amount.unsigned_abs();
        let named = |instance| {
            draft.items.iter().position(|entry| {
                (entry.instance, entry.item) == (instance, request.ItemId)
                    && entry.amount >= removed
            })
        };
        let entry = named(instance).or_else(|| named(0));
        if let Some(entry) = entry.map(|index| &mut draft.items[index]) {
            entry.amount -= removed;
            answer.DbId = entry.instance;
        } else {
            answer.Success = false;
        }
        draft.items.retain(|entry| entry.amount > 0);
    } else if in_use {
        answer.Success = false;
        frames.extend(system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[])?);
    } else {
        let wanted = Attachment {
            instance,
            item: request.ItemId,
            amount: request.Amount as u32,
        };
        let letter = draft.items.clone();
        let allowed = if catalog.items.is_tradable(request.ItemId) {
            with_database(db, move |store| {
                store
                    .may_attach(owner, &letter, wanted)
                    .map_err(io::Error::other)
            })
            .await?
        } else {
            Attach::Missing
        };
        match allowed {
            Attach::Yes(added, enchant, unidentified) => {
                answer.DbId = added.instance;
                answer.EnchantCount = enchant as i32;
                answer.UnidentifiedGrade = unidentified as i32;
                let same = |entry: &&mut Attachment| {
                    (entry.instance, entry.item) == (added.instance, added.item)
                };
                match draft.items.iter_mut().find(same) {
                    Some(entry) => entry.amount += added.amount,
                    None => draft.items.push(added),
                }
            }
            Attach::Missing => {
                answer.Success = false;
                let name = format!("@item:{}", request.ItemId);
                frames.extend(system_message(
                    "SMT_CANNOT_PARCEL_THISITEM",
                    &[("ItemName", &name)],
                )?);
            }
            Attach::NoRoom => {
                answer.Success = false;
                frames.extend(system_message("SMT_GENERAL_CANT_REG_ITEM_LIMIT", &[])?);
            }
        }
    }
    frames.push(answer.encode()?);
    frames.push(draft.fee_frame(catalog)?);
    Ok(frames)
}

/// Sends the draft. The window stays open for the next letter; a refused one keeps its contents.
async fn send(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
    visit: &mut Visit,
    request: C_SEND_PARCEL,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let Some(draft) = draft(visit, request.ContractId).map(|draft| draft.clone()) else {
        return Ok(Vec::new());
    };
    let fee = draft.fee(&catalog);
    let (money, items) = (draft.money, draft.items);
    let result = with_database(db.clone(), move |store| {
        let letter = Letter {
            recipient: request.Recipient.trim(),
            title: &cut(&request.Title, TITLE),
            body: &cut(&request.Body, BODY),
            money,
            fee,
            attachments: &items,
        };
        store
            .send_parcel(owner, &letter, LIMITS)
            .map_err(io::Error::other)
    })
    .await?;
    let (error, message) = match result {
        SendParcel::Myself => return system_message("SMT_CANNOT_SENDPARCEL_MYSELF", &[]),
        SendParcel::Sent(_) => (0, "SMT_SENDPARCEL_OK"),
        SendParcel::NoRecipient => (1, "SMT_CANNOT_SENDPARCEL_NO_RECEIVER"),
        SendParcel::Full => (2, "SMT_CANNOT_SENDPARCEL_LIST_FULL"),
        SendParcel::NoMoney => (3, "SMT_CANNOT_SENDPARCEL_LOW_MONEY"),
        SendParcel::BadItem => (0, "SMT_SENDPARCEL_FAIL"),
    };
    let mut frames = vec![
        S_SEND_PARCEL {
            Success: matches!(result, SendParcel::Sent(_)),
            Error: error,
        }
        .encode()?,
    ];
    frames.extend(system_message(message, &[])?);
    if let SendParcel::Sent(target) = result {
        notify(db.clone(), players, target).await?;
        if let Some(draft) = &mut visit.contracts.parcel {
            draft.clear();
            frames.extend(draft.cleared_frames(&catalog)?);
        }
        frames.extend(inventory::initial(db, catalog, visit).await?);
    }
    Ok(frames)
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
                    UnidentifiedGrade: item.unidentified as i32,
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
    /// Nothing stopped it.
    complete: bool,
    /// The bag, what the player got, why it stopped, and the counters.
    frames: Vec<Vec<u8>>,
}

/// Takes the contents of one mail after the other, up to the first that fails.
async fn take(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    ids: Vec<u32>,
) -> io::Result<Taken> {
    let owner = visit.character().Id;
    let (result, slots) = with_database(db.clone(), move |store| {
        let before = inventory::bag_snapshot(store, owner)?;
        let result = store.claim_parcels(owner, &ids).map_err(io::Error::other)?;
        let after = inventory::bag_snapshot(store, owner)?;
        Ok((result, inventory::changed_slots(&before, &after)))
    })
    .await?;
    let TakenParcels { taken, stopped } = result;
    let mut frames = Vec::new();
    if !taken.is_empty() {
        frames.extend(inventory::initial(db.clone(), catalog, visit).await?);
        frames.extend(inventory::changed_slot_frames(slots)?);
    }
    for parcel in &taken {
        for item in &parcel.items {
            frames.push(crate::combat::loot::item_popup(
                &visit.character().Name,
                (item.item, item.amount as i32),
                item.enchant,
                item.unidentified,
            )?);
        }
        if parcel.money > 0 {
            let money = parcel.money.to_string();
            frames.extend(system_message("SMT_LOOTED_MONEY", &[("Money", &money)])?);
        }
    }
    let complete = stopped.is_none();
    if let Some(reason) = stopped {
        let message = match reason {
            TakeParcel::AlreadyTaken => "SMT_PARCEL_PE_PAID",
            TakeParcel::BagFull => "SMT_INVEN_FULL",
            _ => "SMT_CANNOT_RECEIVE_ITEM",
        };
        frames.extend(system_message(message, &[])?);
    }
    frames.push(counters(db, owner).await?);
    Ok(Taken {
        ids: taken.into_iter().map(|parcel| parcel.id).collect(),
        complete,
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

/// Removes expired mails until `closing` changes.
pub(crate) async fn sweep(
    db: Database,
    players: Players,
    mut closing: tokio::sync::watch::Receiver<bool>,
) {
    let mut interval = tokio::time::interval(SWEEP);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = closing.changed() => break,
            _ = interval.tick() => {}
        }
        if let Err(error) = expire(db.clone(), &players).await {
            tracing::warn!("Expired mail: {error}");
        }
    }
}

async fn expire(db: Database, players: &Players) -> io::Result<()> {
    let recipients: std::collections::BTreeSet<i32> = with_database(db.clone(), move |store| {
        // Here because it happens as often, not because it belongs to mail.
        store.keep_time().map_err(io::Error::other)?;
        store.delete_ended(SWEEP_SIZE).map_err(io::Error::other)?;
        store
            .expire_parcels(store.clock().now() - LIFETIME_S, SWEEP_SIZE)
            .map_err(io::Error::other)
    })
    .await?
    .into_iter()
    .collect();
    for recipient in recipients {
        notify(db.clone(), players, recipient).await?;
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
