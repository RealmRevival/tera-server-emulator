// SPDX-License-Identifier: AGPL-3.0-only
//! Turning items into the items they are made of, in one transaction.
use super::{Container, changes, state::NO_CRYSTALS};
use crate::Store;
use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

/// A stack, or a part of it, to dismantle. The item must still be as it was listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DismantleInput {
    pub db_id: i64,
    pub item: u32,
    pub enchant: u32,
    pub amount: u32,
}

/// An item the dismantling gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DismantleOutput {
    pub item: u32,
    pub amount: u32,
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
                    // Crystals would be lost with the item.
                    &format!(
                        "SELECT container,amount FROM inventory_items
                         WHERE character_id=?1 AND db_id=?2 AND item_id=?3 AND enchant=?4
                           AND container IN (0,101) AND {NO_CRYSTALS}"
                    ),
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
            if !changes::add_item(&tx, owner, output.item, output.amount)? {
                return Ok(DismantleOutcome::Full);
            }
        }
        tx.commit()?;
        Ok(DismantleOutcome::Dismantled)
    }
}
