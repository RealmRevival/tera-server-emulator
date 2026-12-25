// SPDX-License-Identifier: AGPL-3.0-only
//! Mail between characters and from the system.
//!
//! An attached item keeps its inventory row: it moves into the container [`Container::Mail`] of
//! the recipient and leaves it for the bag when it is taken. `parcel_items` remembers what was
//! attached, since both mailboxes still list it afterwards.

use crate::{
    Store,
    inventory::{
        Container, Crystal, IN_BAG,
        changes::{
            Arrival, WriteScope, change_balance, max_stack, plain_copies, put_in_bag, take_plain,
        },
        state::{plain, roll},
    },
};
use rusqlite::{
    Connection, OptionalExtension, Result, Row, Transaction, TransactionBehavior, params,
};

#[cfg(test)]
mod tests;

/// Attachments a parcel has room for.
pub const PARCEL_SLOTS: usize = 5;
/// Mails the client shows on a page.
const PAGE: usize = 10;

/// What a parcel is for the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum ParcelKind {
    Letter = 0,
    /// With items or money.
    Present = 1,
}

/// How far the recipient is with a parcel. Its number is the one the client uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum ParcelStatus {
    Unread = 0,
    /// Read, with its contents still inside.
    Opened = 1,
    /// Nothing is left to do: the contents are taken, or a letter is read.
    Finished = 2,
    /// The recipient deleted it. Only the sender still sees it.
    Deleted = 4,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParcelItem {
    pub instance: i64,
    pub item: u32,
    pub amount: u32,
    pub enchant: u32,
    /// Grade of an item that is unidentified now; 0 for all others.
    pub unidentified: u32,
}

#[derive(Clone, Debug)]
pub struct Parcel {
    pub id: u32,
    pub kind: ParcelKind,
    pub status: ParcelStatus,
    pub sender: String,
    pub recipient: String,
    pub title: String,
    pub body: String,
    pub money: i64,
    /// Unix seconds.
    pub sent_at: i64,
    /// The recipient has opened it.
    pub was_read: bool,
    pub items: Vec<ParcelItem>,
}

/// Which mailbox of a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mailbox {
    Received,
    Sent,
}

/// One page of a mailbox, newest first.
pub struct MailPage {
    /// The page that was read; a page beyond the end gives the last one.
    pub page: i32,
    pub pages: i32,
    /// Mails in the whole box, filtered or not.
    pub total: i32,
    pub parcels: Vec<Parcel>,
}

/// A parcel from the system, with new copies of one item.
#[derive(Clone, Copy)]
pub struct NewParcel<'a> {
    pub sender: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub money: i64,
    pub item_id: u32,
    pub item_amount: u32,
}

/// An item to attach. Plain copies of a stackable item count without an instance (0). Everything
/// else is named by its instance and keeps what is on it: enchant, wear, damage, crystals and
/// options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attachment {
    pub instance: i64,
    pub item: u32,
    pub amount: u32,
}

/// Whether an item may join the attachments of a letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attach {
    /// It may, as this attachment. Its instance has this enchant and this unidentified grade.
    Yes(Attachment, u32, u32),
    /// The bag does not hold it, or it is bound.
    Missing,
    /// Every slot of the parcel is taken.
    NoRoom,
}

/// What a character writes to another one.
pub struct Letter<'a> {
    pub recipient: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub money: i64,
    /// What sending costs, besides `money`.
    pub fee: i64,
    pub attachments: &'a [Attachment],
}

/// How many mails from players a mailbox takes. Mail counts until its recipient deletes it.
#[derive(Clone, Copy)]
pub struct MailLimits {
    pub mailbox: u32,
    /// From all characters of one other account together.
    pub account: u32,
}

/// What became of a parcel a character sent. Everything but [`SendParcel::Sent`] changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendParcel {
    /// Delivered to this character.
    Sent(i32),
    NoRecipient,
    Myself,
    /// The recipient's mailbox takes no more, or nothing from this sender. A blocked sender is
    /// not told which.
    Full,
    /// The purse does not hold the money and the fee.
    NoMoney,
    /// An attached item is gone, short, bound, or more than a parcel has room for.
    BadItem,
}

/// What became of the contents of a parcel. Everything but [`TakeParcel::Taken`] changed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakeParcel {
    Taken {
        money: i64,
        items: Vec<ParcelItem>,
    },
    /// They were taken before.
    AlreadyTaken,
    BagFull,
    /// A letter; there is nothing to take.
    Empty,
    /// It is not in this character's mailbox, or the purse cannot hold its money.
    Refused,
}

/// The contents of one emptied mail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenParcel {
    pub id: u32,
    pub money: i64,
    pub items: Vec<ParcelItem>,
}

/// What became of several mails, emptied one after the other.
#[derive(Clone, Debug, Default)]
pub struct TakenParcels {
    pub taken: Vec<TakenParcel>,
    /// Why the next one was not taken; it and those after it are as they were.
    pub stopped: Option<TakeParcel>,
}

/// The most copies of `item` one parcel holds: a full stack in every slot. An empty bag always
/// has room for that, so whatever is mailed can be taken.
pub(crate) fn parcel_holds(connection: &Connection, item: u32) -> Result<u32> {
    let most = max_stack(connection, item)?.saturating_mul(PARCEL_SLOTS as u32);
    Ok(most.min(i32::MAX as u32))
}

const COLUMNS: &str = "id,status,sender,recipient,title,body,money,sent_at,was_read,
     (money>0 OR EXISTS (SELECT 1 FROM parcel_items WHERE parcel=id))";

fn read_parcel(row: &Row<'_>) -> Result<Parcel> {
    Ok(Parcel {
        id: row.get(0)?,
        status: match row.get(1)? {
            0 => ParcelStatus::Unread,
            1 => ParcelStatus::Opened,
            2 => ParcelStatus::Finished,
            4 => ParcelStatus::Deleted,
            _ => return Err(rusqlite::Error::InvalidQuery),
        },
        sender: row.get(2)?,
        recipient: row.get(3)?,
        title: row.get(4)?,
        body: row.get(5)?,
        money: row.get(6)?,
        sent_at: row.get(7)?,
        was_read: row.get(8)?,
        kind: if row.get(9)? {
            ParcelKind::Present
        } else {
            ParcelKind::Letter
        },
        items: Vec::new(),
    })
}

fn items_of(connection: &Connection, parcel: u32) -> Result<Vec<ParcelItem>> {
    connection
        .prepare_cached(&format!(
            "SELECT instance,item_id,amount,enchant,{} FROM parcel_items WHERE parcel=?1
                 ORDER BY slot",
            grade_of("parcel_items.instance")
        ))?
        .query_map([parcel], |row| {
            Ok(ParcelItem {
                instance: row.get(0)?,
                item: row.get(1)?,
                amount: row.get(2)?,
                enchant: row.get(3)?,
                unidentified: row.get(4)?,
            })
        })?
        .collect()
}

/// SQL expression: the unidentified grade of the item instance `id`.
fn grade_of(id: &str) -> String {
    format!("COALESCE((SELECT unidentified FROM item_traits WHERE item_traits.instance={id}),0)")
}

impl Mailbox {
    /// The rows of this box that `?1` sees.
    fn filter(self) -> &'static str {
        match self {
            Self::Received => "character_id=?1 AND status<4",
            Self::Sent => "sender_id=?1 AND sender_lists=1",
        }
    }
}

impl Store {
    /// Puts a parcel from the system into the mailbox of `owner`. `None` when nobody could ever
    /// take its item out: none of it, or more than a parcel holds.
    pub fn create_parcel(&mut self, owner: i32, parcel: &NewParcel<'_>) -> Result<Option<u32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = insert_parcel(&tx, owner, parcel)?;
        if id.is_some() {
            tx.commit()?;
        }
        Ok(id)
    }

    /// Mails `letter` from `sender`: the money, the fee and the attachments leave the sender in
    /// the transaction that delivers them.
    pub fn send_parcel(
        &mut self,
        sender: i32,
        letter: &Letter<'_>,
        limits: MailLimits,
    ) -> Result<SendParcel> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let target: Option<(i32, String)> = tx
            .query_row(
                "SELECT id,name FROM characters WHERE name = ?1 COLLATE NOCASE",
                [letter.recipient],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((target, recipient)) = target else {
            return Ok(SendParcel::NoRecipient);
        };
        if target == sender {
            return Ok(SendParcel::Myself);
        }
        if !accepts_mail(&tx, target, sender, limits)? {
            return Ok(SendParcel::Full);
        }
        let cost = letter
            .money
            .checked_add(letter.fee)
            .filter(|_| letter.money >= 0 && letter.fee >= 0);
        let Some(cost) = cost else {
            return Ok(SendParcel::NoMoney);
        };
        if change_balance(&tx, sender, -cost)?.is_none() {
            return Ok(SendParcel::NoMoney);
        }
        let name: String =
            tx.query_row("SELECT name FROM characters WHERE id=?1", [sender], |row| {
                row.get(0)
            })?;
        tx.execute(
            "INSERT INTO character_parcels
             (character_id,recipient,sender_id,sender,sender_lists,title,body,money,sent_at)
             VALUES (?1,?2,?3,?4,1,?5,?6,?7,server_time())",
            params![
                target,
                recipient,
                sender,
                name,
                letter.title,
                letter.body,
                letter.money
            ],
        )?;
        let mut parcel = Filling::new(&tx, target)?;
        for attachment in letter.attachments {
            let added = if attachment.instance != 0 {
                attachment.amount == 1 && parcel.add_instance(sender, attachment)?
            } else {
                take_plain(&tx, sender, attachment.item, attachment.amount)?
                    && parcel.add_copies(attachment.item, attachment.amount)?
            };
            if !added {
                return Ok(SendParcel::BadItem);
            }
        }
        tx.commit()?;
        Ok(SendParcel::Sent(target))
    }

    /// Whether `wanted`, an instance in the bag of `owner`, may join `letter`. Copies of a
    /// stackable item may come from any of its stacks, so only their number counts.
    pub fn may_attach(
        &self,
        owner: i32,
        letter: &[Attachment],
        wanted: Attachment,
    ) -> Result<Attach> {
        let Attachment {
            instance,
            item,
            amount,
        } = wanted;
        let row: Option<(u32, bool, u32)> = self
            .connection
            .query_row(
                &format!(
                    "SELECT enchant,{},{} FROM inventory_items
                     WHERE character_id=?1 AND db_id=?2 AND item_id=?3 AND {IN_BAG}
                       AND soulbound=0",
                    plain(),
                    grade_of("db_id")
                ),
                params![owner, instance, item],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((enchant, plain, unidentified)) = row.filter(|_| amount > 0) else {
            return Ok(Attach::Missing);
        };
        let most = max_stack(&self.connection, item)?;
        let copies = plain && most > 1;
        let attachment = Attachment {
            instance: if copies { 0 } else { instance },
            ..wanted
        };
        let (same, others): (Vec<&Attachment>, Vec<_>) = letter
            .iter()
            .partition(|entry| (entry.instance, entry.item) == (attachment.instance, item));
        let already: u32 = same.iter().map(|entry| entry.amount).sum();
        let available = if copies {
            plain_copies(&self.connection, owner, item)?
        } else {
            1
        };
        let total = u64::from(already) + u64::from(amount);
        if total > available {
            return Ok(Attach::Missing);
        }
        let mut slots = total.div_ceil(u64::from(most));
        for entry in others {
            let most = max_stack(&self.connection, entry.item)?;
            slots += u64::from(entry.amount.div_ceil(most));
        }
        Ok(if slots as usize > PARCEL_SLOTS {
            Attach::NoRoom
        } else {
            Attach::Yes(attachment, enchant, unidentified)
        })
    }

    /// Unread parcels of `owner`, and opened ones whose contents are still inside.
    pub fn waiting_parcels(&self, owner: i32) -> Result<(i32, i32)> {
        self.connection.query_row(
            "SELECT COALESCE(SUM(status=0),0),COALESCE(SUM(status=1),0)
             FROM character_parcels WHERE character_id=?1",
            [owner],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    /// Page `page` (from 0) of a mailbox. `unfinished` leaves out finished mails.
    pub fn mail_page(
        &self,
        owner: i32,
        mailbox: Mailbox,
        page: i32,
        unfinished: bool,
    ) -> Result<MailPage> {
        let of_box = mailbox.filter();
        let count = |filter: &str| -> Result<i32> {
            let sql = format!("SELECT COUNT(*) FROM character_parcels WHERE {of_box}{filter}");
            self.connection.query_row(&sql, [owner], |row| row.get(0))
        };
        let filter = if unfinished { " AND status<2" } else { "" };
        let pages = (count(filter)? - 1).max(0) / PAGE as i32 + 1;
        let page = page.clamp(0, pages - 1);
        let mut parcels: Vec<Parcel> = self
            .connection
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM character_parcels WHERE {of_box}{filter}
                 ORDER BY id DESC LIMIT ?2 OFFSET ?3"
            ))?
            .query_map(
                params![owner, PAGE as i64, i64::from(page) * PAGE as i64],
                read_parcel,
            )?
            .collect::<Result<_>>()?;
        for parcel in &mut parcels {
            parcel.items = items_of(&self.connection, parcel.id)?;
        }
        Ok(MailPage {
            page,
            pages,
            total: count("")?,
            parcels,
        })
    }

    /// Everything in the mailbox of received mails, newest first.
    pub fn list_parcels(&self, owner: i32) -> Result<Vec<Parcel>> {
        let mut parcels: Vec<Parcel> = self
            .connection
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM character_parcels WHERE {} ORDER BY id DESC",
                Mailbox::Received.filter()
            ))?
            .query_map([owner], read_parcel)?
            .collect::<Result<_>>()?;
        for parcel in &mut parcels {
            parcel.items = items_of(&self.connection, parcel.id)?;
        }
        Ok(parcels)
    }

    /// Opens a mail for its text. The first look of its recipient marks it read, which finishes
    /// a letter. `None` when `reader` neither received nor sent it.
    pub fn open_parcel(&self, reader: i32, id: u32) -> Result<Option<String>> {
        self.connection.execute(
            "UPDATE character_parcels SET was_read=1,
                 status=CASE WHEN money>0 OR EXISTS (SELECT 1 FROM parcel_items WHERE parcel=id)
                             THEN 1 ELSE 2 END
             WHERE character_id=?1 AND id=?2 AND status=0",
            params![reader, id],
        )?;
        self.connection
            .query_row(
                "SELECT body FROM character_parcels WHERE id=?2
                 AND ((character_id=?1 AND status<4) OR (sender_id=?1 AND sender_lists=1))",
                params![reader, id],
                |row| row.get(0),
            )
            .optional()
    }

    /// At most `most` mails of `owner` whose contents are still inside, newest first.
    pub fn full_parcels(&self, owner: i32, most: u32) -> Result<Vec<u32>> {
        self.connection
            .prepare_cached(
                "SELECT id FROM character_parcels WHERE character_id=?1 AND status<2
                 AND (money>0 OR EXISTS (SELECT 1 FROM parcel_items WHERE parcel=id))
                 ORDER BY id DESC LIMIT ?2",
            )?
            .query_map([i64::from(owner), i64::from(most)], |row| row.get(0))?
            .collect()
    }

    /// Removes at most `most` mails sent before `limit` (Unix seconds) from both mailboxes, oldest
    /// first, and returns who had received them. A mail whose items were not taken stays; one
    /// with only text or money goes, and its money with it.
    pub fn expire_parcels(&mut self, limit: i64, most: u32) -> Result<Vec<i32>> {
        self.connection
            .prepare_cached(EXPIRE)?
            .query_map(params![limit, most], |row| row.get(0))?
            .collect()
    }

    /// Moves all contents of a mail into the bag and the purse, or nothing.
    pub fn claim_parcel(&mut self, owner: i32, id: u32) -> Result<TakeParcel> {
        let TakenParcels { mut taken, stopped } = self.claim_parcels(owner, &[id])?;
        Ok(match taken.pop() {
            Some(TakenParcel { money, items, .. }) => TakeParcel::Taken { money, items },
            None => stopped.unwrap_or(TakeParcel::Refused),
        })
    }

    /// Empties one mail after the other, each entirely or not at all, up to the first that cannot
    /// be. All of it is one commit, because everybody waits while the disk confirms one. Letters
    /// among several mails are passed over.
    pub fn claim_parcels(&mut self, owner: i32, ids: &[u32]) -> Result<TakenParcels> {
        self.collect_parcels(owner, ids, false)
    }

    /// Receive all also removes each collected mail from the inbox. Letters stay.
    pub fn receive_all_parcels(&mut self, owner: i32, most: u32) -> Result<TakenParcels> {
        let ids = self.full_parcels(owner, most)?;
        self.collect_parcels(owner, &ids, true)
    }

    fn collect_parcels(&mut self, owner: i32, ids: &[u32], remove: bool) -> Result<TakenParcels> {
        let mut tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut result = TakenParcels::default();
        for &id in ids {
            // Rolls back unless it is committed.
            let step = tx.savepoint()?;
            match empty_parcel(&step, owner, id)? {
                TakeParcel::Taken { money, items } => {
                    if remove {
                        hide_mail(&step, owner, Mailbox::Received, id)?;
                    }
                    step.commit()?;
                    result.taken.push(TakenParcel { id, money, items });
                }
                TakeParcel::Empty if ids.len() > 1 => {}
                refused => {
                    result.stopped = Some(refused);
                    break;
                }
            }
        }
        tx.commit()?;
        Ok(result)
    }

    /// Deletes mails from one mailbox. A received mail with contents stays, and so does any mail
    /// that is not in this box; `false` when there was one.
    pub fn delete_parcels(&mut self, owner: i32, mailbox: Mailbox, ids: &[u32]) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut all = true;
        for &id in ids {
            all &= hide_mail(&tx, owner, mailbox, id)?;
        }
        tx.commit()?;
        Ok(all)
    }
}

fn hide_mail(tx: &Connection, owner: i32, mailbox: Mailbox, id: u32) -> Result<bool> {
    let hide = match mailbox {
        Mailbox::Received => {
            "UPDATE character_parcels SET status=4 WHERE id=?2 AND character_id=?1
                 AND (status=2 OR (status=0 AND money=0
                      AND NOT EXISTS (SELECT 1 FROM parcel_items WHERE parcel=id)))"
        }
        Mailbox::Sent => {
            "UPDATE character_parcels SET sender_lists=0
                 WHERE id=?2 AND sender_id=?1 AND sender_lists=1"
        }
    };
    let hidden = tx.execute(hide, params![owner, id])? == 1;
    if hidden {
        tx.execute(
            "DELETE FROM character_parcels WHERE id=?1 AND status=4 AND sender_lists=0",
            [id],
        )?;
    }
    Ok(hidden)
}

const EXPIRE: &str = "DELETE FROM character_parcels WHERE id IN (
         SELECT id FROM character_parcels WHERE sent_at<?1
         AND NOT (status<2 AND EXISTS (SELECT 1 FROM parcel_items WHERE parcel=id))
         ORDER BY sent_at LIMIT ?2)
     RETURNING character_id";

const ACCEPTS: &str = "WITH sender AS (SELECT name,account_name FROM characters WHERE id=?2)
         SELECT NOT EXISTS (SELECT 1 FROM character_blocked_users
                            WHERE character_id=?1 AND blocked_name=(SELECT name FROM sender))
            AND (SELECT COUNT(*) FROM character_parcels
                 WHERE character_id=?1 AND status<4 AND sender_id NOT IN (0,?1)) < ?3
            AND (SELECT COUNT(*) FROM character_parcels p JOIN characters c ON c.id=p.sender_id
                 WHERE p.character_id=?1 AND p.status<4
                   AND c.account_name=(SELECT account_name FROM sender)
                   AND c.account_name<>(SELECT account_name FROM characters WHERE id=?1)) < ?4";

const FORGET: [&str; 3] = [
    "UPDATE character_parcels SET status=4 WHERE character_id=?1",
    "UPDATE character_parcels SET sender_lists=0 WHERE sender_id=?1",
    "DELETE FROM character_parcels WHERE status=4 AND sender_lists=0
     AND (character_id=?1 OR sender_id=?1)",
];

/// Whether the mailbox of `target` takes a mail from `sender`. Besides its size,
/// the block list and the limit per account are rules of this server.
fn accepts_mail(
    tx: &Transaction<'_>,
    target: i32,
    sender: i32,
    limits: MailLimits,
) -> Result<bool> {
    tx.query_row(
        ACCEPTS,
        params![target, sender, limits.mailbox, limits.account],
        |row| row.get(0),
    )
}

/// Takes a deleted character out of all mail. What it had not taken is lost with its items; who
/// sent it still sees it among the sent mails, as deleted.
pub(crate) fn forget_character(tx: &Transaction<'_>, character: i32) -> Result<()> {
    for sql in FORGET {
        tx.execute(sql, [character])?;
    }
    Ok(())
}

/// Moves all contents of a mail into the bag and the purse. Unless the answer is
/// [`TakeParcel::Taken`], the caller rolls back.
fn empty_parcel(tx: &impl WriteScope, owner: i32, id: u32) -> Result<TakeParcel> {
    let parcel = tx
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM character_parcels WHERE id=?2 AND {}",
            Mailbox::Received.filter()
        ))?
        .query_row(params![owner, id], read_parcel)
        .optional()?;
    let Some(parcel) = parcel else {
        return Ok(TakeParcel::Refused);
    };
    if parcel.kind == ParcelKind::Letter {
        return Ok(TakeParcel::Empty);
    }
    // Whoever finishes the mail takes its contents, and that happens once.
    if tx.execute(
        "UPDATE character_parcels SET status=2,was_read=1 WHERE id=?1 AND status<2",
        [id],
    )? != 1
    {
        return Ok(TakeParcel::AlreadyTaken);
    }
    if parcel.money > 0 && change_balance(tx, owner, parcel.money)?.is_none() {
        return Ok(TakeParcel::Refused);
    }
    let sender: i32 = tx.query_row(
        "SELECT sender_id FROM character_parcels WHERE id=?1",
        [id],
        |row| row.get(0),
    )?;
    let arrival = match sender {
        0 => Arrival::New,
        own if own == owner => Arrival::Back,
        _ => Arrival::Passed,
    };
    let items = items_of(tx, id)?;
    for item in &items {
        let mailbox = (owner, Container::Mail);
        match put_in_bag(tx, owner, item.instance, mailbox, arrival)? {
            Some(true) => {}
            Some(false) => return Ok(TakeParcel::BagFull),
            None => return Ok(TakeParcel::Refused),
        }
    }
    Ok(TakeParcel::Taken {
        money: parcel.money,
        items,
    })
}

/// The parcel inserted last, while items go into its slots.
struct Filling<'a> {
    tx: &'a Transaction<'a>,
    parcel: i64,
    recipient: i32,
    slot: usize,
}

impl<'a> Filling<'a> {
    fn new(tx: &'a Transaction<'a>, recipient: i32) -> Result<Self> {
        Ok(Self {
            tx,
            parcel: tx.last_insert_rowid(),
            recipient,
            slot: 0,
        })
    }

    fn record(&mut self, instance: i64) -> Result<()> {
        self.tx.execute(
            "INSERT INTO parcel_items (parcel,slot,instance,item_id,amount,enchant)
             SELECT ?1,?2,db_id,item_id,amount,enchant FROM inventory_items WHERE db_id=?3",
            params![self.parcel, self.slot as i64, instance],
        )?;
        self.slot += 1;
        Ok(())
    }

    /// Copies that belong to nobody yet, one slot per stack.
    fn add_copies(&mut self, item: u32, amount: u32) -> Result<bool> {
        let most = max_stack(self.tx, item)?;
        if item == 0 || amount == 0 || amount.div_ceil(most) as usize > PARCEL_SLOTS - self.slot {
            return Ok(false);
        }
        let mut left = amount;
        while left > 0 {
            let stack = left.min(most);
            self.tx.execute(
                "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                 VALUES (?1,?2,?3,?4,?5)",
                params![
                    self.recipient,
                    item,
                    Container::Mail as u32,
                    self.slot as i64,
                    stack
                ],
            )?;
            let instance = self.tx.last_insert_rowid();
            if stack == 1 {
                roll(self.tx, instance, item, false)?;
            }
            self.record(instance)?;
            left -= stack;
        }
        Ok(true)
    }

    /// An item out of the sender's bag, with everything that is tied to its row.
    fn add_instance(&mut self, sender: i32, attachment: &Attachment) -> Result<bool> {
        if self.slot >= PARCEL_SLOTS {
            return Ok(false);
        }
        let moved = self.tx.execute(
            &format!(
                "UPDATE inventory_items SET character_id=?1,container=?2,slot=?3
                 WHERE db_id=?4 AND character_id=?5 AND item_id=?6 AND {IN_BAG}
                   AND amount=1 AND soulbound=0"
            ),
            params![
                self.recipient,
                Container::Mail as u32,
                self.slot as i64,
                attachment.instance,
                sender,
                attachment.item
            ],
        )?;
        if moved != 1 {
            return Ok(false);
        }
        self.record(attachment.instance)?;
        Ok(true)
    }
}

/// The only way a system parcel comes to be. A claim takes the whole content or nothing, and a
/// mail with contents cannot be deleted, so what no parcel holds is refused here.
pub(crate) fn insert_parcel(
    tx: &Transaction<'_>,
    owner: i32,
    parcel: &NewParcel<'_>,
) -> Result<Option<u32>> {
    let NewParcel {
        sender,
        title,
        body,
        money,
        item_id,
        item_amount,
    } = *parcel;
    if item_id != 0 && !(1..=parcel_holds(tx, item_id)?).contains(&item_amount) {
        return Ok(None);
    }
    tx.execute(
        "INSERT INTO character_parcels (character_id,recipient,sender,title,body,money,sent_at)
         VALUES (?1,COALESCE((SELECT name FROM characters WHERE id=?1),''),?2,?3,?4,?5,server_time())",
        params![owner, sender, title, body, money.max(0)],
    )?;
    let id = tx.last_insert_rowid();
    if item_id != 0 && !Filling::new(tx, owner)?.add_copies(item_id, item_amount)? {
        return Ok(None);
    }
    Ok(Some(id as u32))
}

/// Mails from the system to `owner` with something still inside. They never expire.
pub(crate) fn waiting_parcels(connection: &Connection, owner: i32) -> Result<u32> {
    connection
        .prepare_cached(
            "SELECT COUNT(*) FROM character_parcels
             WHERE character_id=?1 AND sender_id=0 AND status<2
               AND (money>0 OR EXISTS (SELECT 1 FROM parcel_items WHERE parcel=id))",
        )?
        .query_row([owner], |row| row.get(0))
}

/// Mails new copies of `items`, as `(item, amount)`, in as many parcels like `letter` as they
/// need. `false` when one of them is no item.
pub(crate) fn mail_copies(
    tx: &Transaction<'_>,
    owner: i32,
    letter: &NewParcel<'_>,
    items: &[(u32, u32)],
) -> Result<bool> {
    let mut stacks = Vec::new();
    for &(item, amount) in items {
        if item == 0 || amount == 0 {
            return Ok(false);
        }
        let most = max_stack(tx, item)?;
        let mut left = amount;
        while left > 0 {
            let stack = left.min(most);
            stacks.push((item, stack));
            left -= stack;
        }
    }
    for stacks in stacks.chunks(PARCEL_SLOTS) {
        insert_parcel(tx, owner, letter)?;
        let mut parcel = Filling::new(tx, owner)?;
        for &(item, amount) in stacks {
            if !parcel.add_copies(item, amount)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Mails ended items to `owner`.
pub(crate) fn return_items(tx: &Transaction<'_>, owner: i32, items: &[i64]) -> Result<()> {
    let letter = NewParcel {
        sender: "TERA System",
        title: "Returned items",
        body: "These items of yours had expired. You can use them for some more time.",
        money: 0,
        item_id: 0,
        item_amount: 0,
    };
    mail_items(tx, owner, items, &letter, 0)
}

/// Mails items that nobody owns to `owner`, with all that is on them. What was bound stays bound.
/// `sender` is 0 for the system; with the recipient itself the items also stay as they are when
/// they are taken: they neither bind, nor does their time start.
pub(crate) fn mail_items(
    tx: &Transaction<'_>,
    owner: i32,
    items: &[i64],
    letter: &NewParcel<'_>,
    sender: i32,
) -> Result<()> {
    for items in items.chunks(PARCEL_SLOTS) {
        let id = insert_parcel(tx, owner, letter)?;
        tx.execute(
            "UPDATE character_parcels SET sender_id=?2 WHERE id=?1",
            params![id, sender],
        )?;
        let mut parcel = Filling::new(tx, owner)?;
        for &item in items {
            tx.execute(
                "UPDATE inventory_items SET character_id=?2,container=?3,slot=?4 WHERE db_id=?1",
                params![item, owner, Container::Mail as u32, parcel.slot as i64],
            )?;
            parcel.record(item)?;
        }
    }
    Ok(())
}

/// Mails the `crystals` of a piece of `gear` that ended to its owner, one slot each. A bound one
/// stays bound, and one of a kind that `binds` to its gear stays bound to that too.
pub(crate) fn return_crystals(
    tx: &Transaction<'_>,
    owner: i32,
    gear: u32,
    crystals: &[Crystal],
    binds: impl Fn(u32) -> bool,
) -> Result<()> {
    let letter = NewParcel {
        sender: "TERA System",
        title: "Returned crystals",
        body: "An item of yours has expired. These are the crystals it held.",
        money: 0,
        item_id: 0,
        item_amount: 0,
    };
    insert_parcel(tx, owner, &letter)?;
    let mut parcel = Filling::new(tx, owner)?;
    for crystal in crystals {
        tx.execute(
            "INSERT INTO inventory_items (character_id,item_id,container,slot,amount,soulbound)
             VALUES (?1,?2,?3,?4,1,?5)",
            params![
                owner,
                crystal.item,
                Container::Mail as u32,
                parcel.slot as i64,
                crystal.bound
            ],
        )?;
        let instance = tx.last_insert_rowid();
        if crystal.bound && binds(crystal.item) {
            tx.execute(
                "INSERT INTO item_traits(instance,bound_to) VALUES (?1,?2)",
                params![instance, gear],
            )?;
        }
        parcel.record(instance)?;
    }
    Ok(())
}
