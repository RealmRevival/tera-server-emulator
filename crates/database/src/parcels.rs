// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    Store,
    inventory::changes::{add_item, change_balance},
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

impl Store {
    pub fn create_parcel(&self, owner: i32, parcel: &NewParcel<'_>) -> Result<u32> {
        let NewParcel {
            sender,
            title,
            body,
            money,
            item_id,
            item_amount,
        } = *parcel;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        self.connection.execute(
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
        Ok(self.connection.last_insert_rowid() as u32)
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
