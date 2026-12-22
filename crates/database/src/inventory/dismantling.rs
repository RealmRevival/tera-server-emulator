// SPDX-License-Identifier: AGPL-3.0-only
//! Turning items into the items they are made of, in one transaction.
use super::{Container, changes, expansion::slots};
use crate::Store;
use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use std::collections::HashSet;

/// A stack, or a part of it, to dismantle. The item must still be as it was listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DismantleInput {
    pub db_id: i64,
    pub item: u32,
    pub enchant: u32,
    pub amount: u32,
}

/// An item the dismantling gives. No stack grows beyond `max_stack`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DismantleOutput {
    pub item: u32,
    pub amount: u32,
    pub max_stack: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DismantleOutcome {
    Dismantled,
    /// An input left the bags, changed, or holds less than its amount.
    Changed,
    /// The outputs do not fit the bag, even without the inputs.
    Full,
}

impl Store {
    /// Removes `inputs` from the bag and its pocket, then adds `outputs` to the bag.
    /// Anything but [`DismantleOutcome::Dismantled`] leaves every item untouched.
    pub fn dismantle(
        &mut self,
        owner: i32,
        inputs: &[DismantleInput],
        outputs: &[DismantleOutput],
    ) -> Result<DismantleOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for input in inputs {
            let held: Option<(u32, u32)> = tx
                .query_row(
                    "SELECT container,amount FROM inventory_items
                     WHERE character_id=?1 AND db_id=?2 AND item_id=?3 AND enchant=?4
                       AND container IN (0,101)",
                    params![owner, input.db_id, input.item, input.enchant],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((container, held)) = held else {
                return Ok(DismantleOutcome::Changed);
            };
            let container = if container == Container::Pocket as u32 {
                Container::Pocket
            } else {
                Container::Inventory
            };
            if !changes::remove_from_container(
                &tx,
                owner,
                container,
                input.db_id,
                held,
                input.amount,
            )? {
                return Ok(DismantleOutcome::Changed);
            }
        }
        for output in outputs {
            if !grant(&tx, owner, output)? {
                return Ok(DismantleOutcome::Full);
            }
        }
        tx.commit()?;
        Ok(DismantleOutcome::Dismantled)
    }
}

/// Fills the bag's plain stacks of the item, then free slots with new ones. `false` when the
/// bag has too few slots; the caller rolls back.
fn grant(tx: &Transaction<'_>, owner: i32, output: &DismantleOutput) -> Result<bool> {
    let DismantleOutput {
        item,
        amount: mut left,
        max_stack,
    } = *output;
    if item == 0 || left == 0 || max_stack == 0 {
        return Ok(false);
    }
    let open: Vec<(i64, u32)> = tx
        .prepare_cached(
            "SELECT db_id,amount FROM inventory_items
             WHERE character_id=?1 AND container=0 AND item_id=?2
               AND enchant=0 AND soulbound=0 AND amount<?3
               AND NOT EXISTS (SELECT 1 FROM equipment_wear WHERE instance=db_id)
               AND NOT EXISTS (SELECT 1 FROM item_upgrades WHERE instance=db_id)
             ORDER BY slot, db_id",
        )?
        .query_map(params![owner, item, max_stack], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<_>>()?;
    for (id, held) in open {
        let added = left.min(max_stack - held);
        if added > 0 {
            tx.execute(
                "UPDATE inventory_items SET amount=amount+?2 WHERE db_id=?1",
                params![id, added],
            )?;
            left -= added;
        }
    }
    let occupied: HashSet<u32> = tx
        .prepare_cached("SELECT slot FROM inventory_items WHERE character_id=?1 AND container=0")?
        .query_map([owner], |row| row.get(0))?
        .collect::<Result<_>>()?;
    let mut free =
        (0..slots(tx, owner, Container::Inventory)?).filter(|slot| !occupied.contains(slot));
    while left > 0 {
        let Some(slot) = free.next() else {
            return Ok(false);
        };
        let added = left.min(max_stack);
        tx.execute(
            "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
             VALUES (?1,?2,0,?3,?4)",
            params![owner, item, slot, added],
        )?;
        left -= added;
    }
    Ok(true)
}
