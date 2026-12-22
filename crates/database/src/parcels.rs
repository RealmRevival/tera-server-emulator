// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    Store,
    inventory::{
        changes::{add_item, bag_holds, change_balance},
        state::plain,
    },
};
use rusqlite::{OptionalExtension, Result, Row, TransactionBehavior, params};
#[derive(Clone)]
pub struct Parcel {
    pub id: u32,
    pub sender: String,
    pub title: String,
    pub body: String,
    pub money: i64,
    pub item_id: u32,
    pub item_amount: u32,
    pub status: i32,
    pub claimed: bool,
}

fn read_parcel(row: &Row<'_>) -> Result<Parcel> {
    Ok(Parcel {
        id: row.get::<_, i64>(0)? as u32,
        sender: row.get(1)?,
        title: row.get(2)?,
        body: row.get(3)?,
        money: row.get(4)?,
        item_id: row.get::<_, i64>(5)? as u32,
        item_amount: row.get::<_, i64>(6)? as u32,
        status: row.get(7)?,
        claimed: row.get::<_, i64>(8)? != 0,
    })
}
/// A parcel to mail: who sends it, its text, money and one attached item stack.
#[derive(Clone, Copy)]
pub struct NewParcel<'a> {
    pub sender: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub money: i64,
    pub item_id: u32,
    pub item_amount: u32,
}

/// What became of a parcel a character sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendParcel {
    /// Delivered to this character.
    Sent(i32),
    NoRecipient,
    Myself,
    /// The recipient's mailbox holds no more.
    Full,
    /// The attached stack is gone, too small, bound, enchanted, carries a state of its own, or is
    /// more than the recipient's bag holds.
    BadItem,
}

impl Store {
    /// Puts `parcel` into the mailbox of `owner`. `None` when nobody could ever take its item
    /// out: none of it, or more than fits an empty bag.
    pub fn create_parcel(&self, owner: i32, parcel: &NewParcel<'_>) -> Result<Option<u32>> {
        insert_parcel(&self.connection, owner, parcel)
    }

    /// Mails `parcel` from `sender` to the character named `recipient`, taking the attached
    /// amount out of the sender's stack `stack` (its instance). Nothing changes on a refusal.
    pub fn send_parcel(
        &mut self,
        sender: i32,
        recipient: &str,
        parcel: &NewParcel<'_>,
        stack: Option<i64>,
        most: u32,
    ) -> Result<SendParcel> {
        let target: Option<i32> = self
            .connection
            .query_row(
                "SELECT id FROM characters WHERE name = ?1 COLLATE NOCASE",
                [recipient],
                |row| row.get(0),
            )
            .optional()?;
        let Some(target) = target else {
            return Ok(SendParcel::NoRecipient);
        };
        if target == sender {
            return Ok(SendParcel::Myself);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let waiting: u32 = tx.query_row(
            "SELECT COUNT(*) FROM character_parcels WHERE character_id = ?1",
            [target],
            |row| row.get(0),
        )?;
        if waiting >= most {
            return Ok(SendParcel::Full);
        }
        if let Some(stack) = stack {
            // A parcel keeps an item's kind and amount, so only plain items travel.
            let taken = tx.execute(
                &format!(
                    "UPDATE inventory_items SET amount = amount - ?4
                     WHERE db_id = ?1 AND character_id = ?2 AND item_id = ?3 AND container = 0
                       AND amount >= ?4 AND ?4 > 0 AND {}",
                    plain()
                ),
                params![stack, sender, parcel.item_id, parcel.item_amount],
            )?;
            if taken == 0 {
                return Ok(SendParcel::BadItem);
            }
            tx.execute(
                "DELETE FROM inventory_items WHERE db_id = ?1 AND amount = 0",
                [stack],
            )?;
        }
        if insert_parcel(&tx, target, parcel)?.is_none() {
            return Ok(SendParcel::BadItem);
        }
        tx.commit()?;
        Ok(SendParcel::Sent(target))
    }

    /// Parcels `owner` has not opened, and opened ones whose contents are still inside.
    pub fn waiting_parcels(&self, owner: i32) -> Result<(u32, u32)> {
        self.connection.query_row(
            "SELECT COALESCE(SUM(status = 0), 0),
                    COALESCE(SUM(status <> 0 AND claimed = 0 AND (money > 0 OR item_id > 0)), 0)
             FROM character_parcels WHERE character_id = ?1",
            [owner],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    pub fn list_parcels(&self, owner: i32) -> Result<Vec<Parcel>> {
        let mut query = self.connection.prepare_cached(
            "SELECT id,sender,title,body,money,item_id,item_amount,status,claimed FROM character_parcels WHERE character_id=?1 ORDER BY id DESC",
        )?;
        query.query_map([owner], read_parcel)?.collect()
    }

    pub fn get_parcel(&self, owner: i32, id: u32) -> Result<Option<Parcel>> {
        self.connection
            .query_row(
                "SELECT id,sender,title,body,money,item_id,item_amount,status,claimed FROM character_parcels WHERE character_id=?1 AND id=?2",
                params![owner, i64::from(id)],
                read_parcel,
            )
            .optional()
    }

    pub fn mark_parcel_read(&self, owner: i32, id: u32) -> Result<()> {
        self.connection.execute(
            "UPDATE character_parcels SET status=CASE WHEN status=0 THEN 1 ELSE status END WHERE character_id=?1 AND id=?2",
            params![owner, i64::from(id)],
        )?;
        Ok(())
    }

    pub fn claim_parcel(&mut self, owner: i32, id: u32) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some((money, item_id, item_amount, claimed)) = tx
            .query_row(
                "SELECT money,item_id,item_amount,claimed FROM character_parcels WHERE character_id=?1 AND id=?2",
                params![owner, i64::from(id)],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)? as u32,
                        row.get::<_, i64>(2)? as u32,
                        row.get::<_, i64>(3)? != 0,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(false);
        };
        if claimed || (money <= 0 && (item_id == 0 || item_amount == 0)) {
            return Ok(false);
        }
        if money > 0 && change_balance(&tx, owner, money)?.is_none() {
            return Ok(false);
        }
        if item_id > 0 && item_amount > 0 && !add_item(&tx, owner, item_id, item_amount)? {
            return Ok(false);
        }
        tx.execute(
            "UPDATE character_parcels SET money=0,item_id=0,item_amount=0,status=2,claimed=1 WHERE character_id=?1 AND id=?2",
            params![owner, i64::from(id)],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn delete_parcels(&mut self, owner: i32, ids: &[u32]) -> Result<Vec<u32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut deleted = Vec::new();
        for &id in ids {
            let removed = tx.execute(
                "DELETE FROM character_parcels WHERE character_id=?1 AND id=?2 AND (claimed=1 OR (money=0 AND item_id=0))",
                params![owner, i64::from(id)],
            )?;
            if removed > 0 {
                deleted.push(id);
            }
        }
        tx.commit()?;
        Ok(deleted)
    }
}

/// The only way a parcel comes to be. A claim takes the whole content or nothing, and a parcel
/// with content cannot be deleted, so an item that can never fit the bag is refused here.
pub(crate) fn insert_parcel(
    connection: &rusqlite::Connection,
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
    if item_id != 0 && !(1..=bag_holds(connection, owner, item_id)?).contains(&item_amount) {
        return Ok(None);
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    connection.execute(
        "INSERT INTO character_parcels (character_id,sender,title,body,money,item_id,item_amount,status,claimed,created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,0,0,?8)",
        params![
            owner,
            sender,
            title,
            body,
            money.max(0),
            i64::from(item_id),
            i64::from(item_amount),
            now
        ],
    )?;
    Ok(Some(connection.last_insert_rowid() as u32))
}
