// SPDX-License-Identifier: AGPL-3.0-only
//! Growth of companions. Whatever it is, promoting, evolving, combining or teaching, one
//! transaction reads the companions, lets the rules decide by what they are now, and then pays,
//! uses up and changes everything, or nothing.

use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};

use super::{COLUMNS, Companion, read};
use crate::{
    Container, Store,
    inventory::changes::{add_item, change_balance, consume_inventory_item, remove_from_container},
};

/// What becomes of the companions that a change is about.
#[derive(Clone, Debug, Default)]
pub struct Change {
    pub price: i64,
    /// Kinds of items that are used up, one of each.
    pub materials: Vec<u32>,
    /// Items of the bag or its extra pocket that are used up.
    pub spent: Vec<Spent>,
    /// Companions that are gone after it.
    pub gone: Vec<i64>,
    /// Companions as they are after it. Level, experience, energy, fellowship, abilities and
    /// gifts are kept.
    pub changed: Vec<Companion>,
    /// A companion that comes of it.
    pub born: Option<Newborn>,
    /// Items that come of it.
    pub given: Vec<(u32, u32)>,
}

/// So many copies of one instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spent {
    pub db_id: i64,
    pub item: u32,
    pub amount: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newborn {
    pub template: i32,
    pub energy: i32,
    pub gifts: Vec<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeOutcome<R> {
    /// The ID of the companion that came of it, if one did.
    Done(Option<i64>),
    /// The owner has not all of the companions.
    Nothing,
    /// The rules say no.
    Refused(R),
    LowMoney,
    /// An item is not there any more.
    NoItem,
    /// The bag has no room for what comes of it.
    BagFull,
    /// One that would be gone wears something.
    Dressed,
    /// One of them is on an adventure.
    Away,
}

/// A list of numbers in one column.
pub(super) fn joined(list: &[i32]) -> String {
    let list: Vec<_> = list.iter().map(i32::to_string).collect();
    list.join(",")
}

fn keep_list(tx: &Transaction<'_>, table: &str, id: i64, list: Option<&[i32]>) -> Result<()> {
    if let Some(list) = list {
        tx.execute(
            &format!("INSERT OR REPLACE INTO {table} (companion_id,list) VALUES (?1,?2)"),
            params![id, joined(list)],
        )?;
    }
    Ok(())
}

fn keep(tx: &Transaction<'_>, one: &Companion) -> Result<()> {
    tx.execute(
        "UPDATE owned_companions SET level=?2,exp=?3,energy=?4,fellowship=?5 WHERE id=?1",
        params![one.id, one.level, one.exp, one.energy, one.fellowship],
    )?;
    keep_list(tx, "companion_abilities", one.id, one.abilities.as_deref())?;
    keep_list(tx, "companion_gifts", one.id, one.gifts.as_deref())?;
    // What it cannot do any more is not turned on either.
    if let Some(abilities) = &one.abilities {
        let on: Vec<i32> = tx
            .prepare_cached("SELECT ability FROM companion_switches WHERE companion_id=?1")?
            .query_map([one.id], |row| row.get(0))?
            .collect::<Result<_>>()?;
        for ability in on.iter().filter(|ability| !abilities.contains(ability)) {
            tx.execute(
                "DELETE FROM companion_switches WHERE companion_id=?1 AND ability=?2",
                params![one.id, ability],
            )?;
        }
    }
    Ok(())
}

/// Takes copies of an instance that lies in the bag or in its extra pocket. Gear with crystals
/// stays.
fn spend(tx: &Transaction<'_>, owner: i32, spent: Spent) -> Result<bool> {
    let held: Option<(u32, u32)> = tx
        .query_row(
            "SELECT container,amount FROM inventory_items
             WHERE db_id=?1 AND character_id=?2 AND item_id=?3 AND container IN (0,101)
               AND NOT EXISTS (SELECT 1 FROM item_crystals WHERE instance=db_id)",
            params![spent.db_id, owner, spent.item],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((container, held)) = held else {
        return Ok(false);
    };
    let container = if container == 0 {
        Container::Inventory
    } else {
        Container::Pocket
    };
    remove_from_container(tx, owner, container, spent.db_id, held, spent.amount)
}

impl Store {
    /// Changes the companions `ids` of `owner` as `decide` says, which gets them in this order.
    /// `ids` are different ones.
    pub fn change_companions<R>(
        &mut self,
        owner: i32,
        ids: &[i64],
        now: i64,
        decide: impl FnOnce(&[Companion]) -> std::result::Result<Change, R>,
    ) -> Result<ChangeOutcome<R>> {
        let twice = ids
            .iter()
            .enumerate()
            .any(|(at, id)| ids[..at].contains(id));
        if twice {
            return Ok(ChangeOutcome::Nothing);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut companions = Vec::new();
        for id in ids {
            match super::owned(&tx, owner, *id, now)? {
                Some(companion) => companions.push(companion),
                None => return Ok(ChangeOutcome::Nothing),
            }
        }
        if companions.iter().any(|one| one.away) {
            return Ok(ChangeOutcome::Away);
        }
        let change = match decide(&companions) {
            Ok(change) => change,
            Err(refusal) => return Ok(ChangeOutcome::Refused(refusal)),
        };
        let dressed = |id: &i64| {
            let mut all = companions.iter();
            all.any(|one| one.id == *id && one.clothes.is_some())
        };
        if change.gone.iter().any(dressed) {
            return Ok(ChangeOutcome::Dressed);
        }
        if change.price != 0 && change_balance(&tx, owner, -change.price)?.is_none() {
            return Ok(ChangeOutcome::LowMoney);
        }
        for &item in &change.materials {
            if !consume_inventory_item(&tx, owner, item, None)? {
                return Ok(ChangeOutcome::NoItem);
            }
        }
        for &spent in &change.spent {
            if !spend(&tx, owner, spent)? {
                return Ok(ChangeOutcome::NoItem);
            }
        }
        for id in &change.gone {
            tx.execute(
                "DELETE FROM owned_companions WHERE id=?1 AND character_id=?2",
                params![id, owner],
            )?;
        }
        for companion in &change.changed {
            keep(&tx, companion)?;
        }
        let mut born = None;
        if let Some(new) = &change.born {
            tx.execute(
                "INSERT INTO owned_companions (character_id,template,energy,expires_at)
                 VALUES (?1,?2,?3,0)",
                params![owner, new.template, new.energy],
            )?;
            let id = tx.last_insert_rowid();
            keep_list(&tx, "companion_gifts", id, Some(&new.gifts))?;
            born = Some(id);
        }
        for &(item, amount) in &change.given {
            if !add_item(&tx, owner, item, amount)? {
                return Ok(ChangeOutcome::BagFull);
            }
        }
        tx.commit()?;
        Ok(ChangeOutcome::Done(born))
    }

    /// The companions of `owner`. Those without gifts that `draw` has some for get them now.
    pub fn companions_with_gifts(
        &mut self,
        owner: i32,
        now: i64,
        mut draw: impl FnMut(&Companion) -> Option<Vec<i32>>,
    ) -> Result<Vec<Companion>> {
        let mut all = self.companions(owner, now)?;
        for companion in all.iter_mut().filter(|one| one.gifts.is_none()) {
            let Some(gifts) = draw(companion) else {
                continue;
            };
            self.connection.execute(
                "INSERT OR IGNORE INTO companion_gifts (companion_id,list) VALUES (?1,?2)",
                params![companion.id, joined(&gifts)],
            )?;
            companion.gifts = Some(gifts);
        }
        Ok(all)
    }

    /// How many more companions `owner` can keep than at first.
    pub fn companion_places(&self, owner: i32) -> Result<u32> {
        self.connection
            .prepare_cached("SELECT more FROM companion_places WHERE character_id=?1")?
            .query_row([owner], |row| row.get(0))
            .optional()
            .map(Option::unwrap_or_default)
    }

    /// Uses up the `item` (the stack `db_id` when given) for `more` places, `most` in all beside
    /// those from the start. Returns the new number; `None` without room for one more or without
    /// the item.
    pub fn add_companion_places(
        &mut self,
        owner: i32,
        (item, db_id): (u32, Option<i64>),
        more: u32,
        most: u32,
    ) -> Result<Option<u32>> {
        let before = self.companion_places(owner)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if before >= most || !consume_inventory_item(&tx, owner, item, db_id)? {
            return Ok(None);
        }
        let after = (before + more).min(most);
        tx.execute(
            "INSERT OR REPLACE INTO companion_places (character_id,more) VALUES (?1,?2)",
            params![owner, after],
        )?;
        tx.commit()?;
        Ok(Some(after))
    }

    /// One companion of `owner`.
    pub fn companion(&self, owner: i32, id: i64, now: i64) -> Result<Option<Companion>> {
        self.connection
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM owned_companions
                 WHERE id=?1 AND character_id=?2 AND (expires_at=0 OR expires_at>?3)"
            ))?
            .query_row(params![id, owner, now], read)
            .optional()
    }
}
