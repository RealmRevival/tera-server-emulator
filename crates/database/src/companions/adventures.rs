// SPDX-License-Identifier: AGPL-3.0-only
//! Partners that are away on an adventure. Whoever is away does nothing else until it is back:
//! its reward was fetched, or the adventure was called off.

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use super::{Companion, owned};
use crate::{
    Store,
    inventory::changes::{add_item, remove_items},
};

/// Where a partner is and how long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Adventure {
    pub companion: i64,
    pub area: i32,
    /// Unix time.
    pub ends_at: i64,
    /// What decides the reward. It is drawn when the partner leaves, so asking twice for a
    /// reward gives the same one.
    pub seed: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendOff<R> {
    Gone,
    /// The rules say no.
    Refused(R),
    /// The owner has no such companion, or it is away already.
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Homecoming {
    /// The items it brought.
    Back(Vec<(u32, u32)>),
    /// It is still on its way.
    Away,
    BagFull,
    /// The owner has nobody there.
    Nothing,
}

fn find(connection: &Connection, owner: i32, companion: i64) -> Result<Option<Adventure>> {
    connection
        .prepare_cached(
            "SELECT companion_id,area,ends_at,seed FROM companion_adventures
             JOIN owned_companions ON id=companion_id
             WHERE companion_id=?1 AND character_id=?2",
        )?
        .query_row(params![companion, owner], |row| {
            Ok(Adventure {
                companion: row.get(0)?,
                area: row.get(1)?,
                ends_at: row.get(2)?,
                seed: row.get(3)?,
            })
        })
        .optional()
}

fn count(connection: &Connection, owner: i32) -> Result<u32> {
    connection
        .prepare_cached(
            "SELECT COUNT(*) FROM companion_adventures
             JOIN owned_companions c ON c.id=companion_id
             JOIN characters o ON o.id=c.character_id
             WHERE o.account_name=(SELECT account_name FROM characters WHERE id=?1)",
        )?
        .query_row([owner], |row| row.get(0))
}

impl Store {
    /// Who of `owner`'s companions is away, the first to come back first.
    pub fn adventures(&self, owner: i32) -> Result<Vec<Adventure>> {
        self.connection
            .prepare_cached(
                "SELECT companion_id,area,ends_at,seed FROM companion_adventures
                 JOIN owned_companions ON id=companion_id
                 WHERE character_id=?1 ORDER BY ends_at,companion_id",
            )?
            .query_map([owner], |row| {
                Ok(Adventure {
                    companion: row.get(0)?,
                    area: row.get(1)?,
                    ends_at: row.get(2)?,
                    seed: row.get(3)?,
                })
            })?
            .collect()
    }

    /// How many companions of all characters on the account of `owner` are away.
    pub fn account_adventures(&self, owner: i32) -> Result<u32> {
        count(&self.connection, owner)
    }

    /// Sends `companion` away as `decide` says, which gets it and the number of those that are
    /// away already on the account. It returns the companion as it leaves.
    pub fn send_companion<R>(
        &mut self,
        owner: i32,
        companion: i64,
        now: i64,
        decide: impl FnOnce(&Companion, u32) -> std::result::Result<(Adventure, i32), R>,
    ) -> Result<SendOff<R>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let leaves = owned(&tx, owner, companion, now)?.filter(|one| !one.away);
        let Some(leaves) = leaves else {
            return Ok(SendOff::Nothing);
        };
        let (adventure, energy) = match decide(&leaves, count(&tx, owner)?) {
            Ok(decided) => decided,
            Err(refusal) => return Ok(SendOff::Refused(refusal)),
        };
        tx.execute(
            "UPDATE owned_companions SET energy=?2,active=0 WHERE id=?1",
            params![companion, energy],
        )?;
        tx.execute(
            "INSERT INTO companion_adventures (companion_id,area,ends_at,seed)
             VALUES (?1,?2,?3,?4)",
            params![companion, adventure.area, adventure.ends_at, adventure.seed],
        )?;
        tx.commit()?;
        Ok(SendOff::Gone)
    }

    /// Uses as many of `most` copies of `item` as the adventure of `companion` still needs, each
    /// for `seconds`. Returns their number and the new end; `None` without them, or when nobody
    /// is away any more.
    pub fn shorten_adventure(
        &mut self,
        owner: i32,
        companion: i64,
        (item, most, seconds): (u32, u32, i64),
        now: i64,
    ) -> Result<Option<(u32, i64)>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let adventure = find(&tx, owner, companion)?.filter(|one| one.ends_at > now);
        let Some(adventure) = adventure.filter(|_| seconds > 0 && most > 0) else {
            return Ok(None);
        };
        let needed = (adventure.ends_at - now + seconds - 1) / seconds;
        let used = u32::try_from(needed).unwrap_or(u32::MAX).min(most);
        if !remove_items(&tx, owner, item, used)? {
            return Ok(None);
        }
        let ends_at = (adventure.ends_at - i64::from(used) * seconds).max(now);
        tx.execute(
            "UPDATE companion_adventures SET ends_at=?2 WHERE companion_id=?1",
            params![companion, ends_at],
        )?;
        tx.commit()?;
        Ok(Some((used, ends_at)))
    }

    /// Calls `companion` back without a reward; `false` when it is not away.
    pub fn cancel_adventure(&self, owner: i32, companion: i64) -> Result<bool> {
        let back = self.connection.execute(
            "DELETE FROM companion_adventures WHERE companion_id=?1 AND companion_id IN
             (SELECT id FROM owned_companions WHERE character_id=?2)",
            params![companion, owner],
        )?;
        Ok(back == 1)
    }

    /// Takes `companion` back, with the items that `reward` says.
    pub fn end_adventure(
        &mut self,
        owner: i32,
        companion: i64,
        now: i64,
        reward: impl FnOnce(&Companion, Adventure) -> Vec<(u32, u32)>,
    ) -> Result<Homecoming> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let adventure = find(&tx, owner, companion)?;
        let (Some(adventure), Some(one)) = (adventure, owned(&tx, owner, companion, now)?) else {
            return Ok(Homecoming::Nothing);
        };
        if adventure.ends_at > now {
            return Ok(Homecoming::Away);
        }
        let items = reward(&one, adventure);
        for &(item, amount) in &items {
            if !add_item(&tx, owner, item, amount)? {
                return Ok(Homecoming::BagFull);
            }
        }
        tx.execute(
            "DELETE FROM companion_adventures WHERE companion_id=?1",
            [companion],
        )?;
        tx.commit()?;
        Ok(Homecoming::Back(items))
    }
}
