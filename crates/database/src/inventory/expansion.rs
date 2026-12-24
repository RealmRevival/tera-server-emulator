// SPDX-License-Identifier: AGPL-3.0-only
//! How many slots a character's bag and extra pockets have, and buying more of them.

use super::{Container, IN_BAG, Store, changes};
use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

/// Slots each expansion adds.
const STEP: u32 = 8;
/// Class index of the Reaper, who starts at a higher level with a larger bag.
const REAPER: i32 = 8;

/// What one expansion takes from the character.
#[derive(Clone, Copy, Debug)]
pub enum ExpansionCost<'a> {
    /// Rewards and GM grants.
    Free,
    /// Prices by how many expansions were bought with money before.
    Gold(&'a [i64]),
    /// Any one of these ticket items, `amounts` by expansion step of the container.
    Tickets {
        items: &'a [u32],
        amounts: &'a [u32],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpandOutcome {
    /// The new number of slots.
    Expanded(u32),
    /// The container is at its largest, or every money expansion was bought.
    Limit,
    CannotPay,
}

fn starting_slots(container: Container, class: Option<i32>) -> u32 {
    match container {
        Container::Inventory if class == Some(REAPER) => 48,
        Container::Inventory => 40,
        _ if container.is_pocket() => 16,
        _ => container.capacity(),
    }
}

/// The slots `container` has for this character.
pub(super) fn slots(connection: &Connection, owner: i32, container: Container) -> Result<u32> {
    let stored = connection
        .query_row(
            "SELECT slots FROM inventory_sizes WHERE owner=?1 AND container=?2",
            params![owner, container as u32],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(slots) = stored {
        return Ok(slots);
    }
    let class = connection
        .query_row("SELECT class FROM characters WHERE id=?1", [owner], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(starting_slots(container, class))
}

fn gold_expansions(connection: &Connection, owner: i32, container: Container) -> Result<u32> {
    Ok(connection
        .query_row(
            "SELECT gold_expansions FROM inventory_sizes WHERE owner=?1 AND container=?2",
            params![owner, container as u32],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// Adds one step of slots inside the caller's transaction; `None` at the limit.
pub(crate) fn grow(
    connection: &Connection,
    owner: i32,
    container: Container,
    paid_with_gold: bool,
) -> Result<Option<u32>> {
    let grown = (slots(connection, owner, container)? + STEP) / STEP * STEP;
    if grown > container.capacity() {
        return Ok(None);
    }
    connection.execute(
        "INSERT INTO inventory_sizes(owner,container,slots,gold_expansions) VALUES (?1,?2,?3,?4)
         ON CONFLICT(owner,container) DO UPDATE SET slots=excluded.slots,
             gold_expansions=gold_expansions+excluded.gold_expansions",
        params![owner, container as u32, grown, u32::from(paid_with_gold)],
    )?;
    Ok(Some(grown))
}

impl Store {
    pub fn container_slots(&self, owner: i32, container: Container) -> Result<u32> {
        slots(&self.connection, owner, container)
    }

    /// Bag expansions this character bought with money.
    pub fn gold_expansions(&self, owner: i32) -> Result<u32> {
        gold_expansions(&self.connection, owner, Container::Inventory)
    }

    /// Adds slots to the bag or an extra pocket and takes the payment, both or neither.
    pub fn expand_container(
        &mut self,
        owner: i32,
        container: Container,
        cost: ExpansionCost<'_>,
    ) -> Result<ExpandOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = slots(&tx, owner, container)?;
        let gold = matches!(cost, ExpansionCost::Gold(_));
        let Some(grown) = grow(&tx, owner, container, gold)? else {
            return Ok(ExpandOutcome::Limit);
        };
        match cost {
            ExpansionCost::Free => {}
            ExpansionCost::Gold(prices) => {
                // `grow` has already counted this expansion.
                let bought = gold_expansions(&tx, owner, container)? as usize;
                let Some(price) = bought.checked_sub(1).and_then(|step| prices.get(step)) else {
                    return Ok(ExpandOutcome::Limit);
                };
                if changes::change_balance(&tx, owner, -price)?.is_none() {
                    return Ok(ExpandOutcome::CannotPay);
                }
            }
            ExpansionCost::Tickets { items, amounts } => {
                let step = (before / STEP).saturating_sub(starting_slots(container, None) / STEP);
                let Some(&amount) = amounts.get(step as usize) else {
                    return Ok(ExpandOutcome::Limit);
                };
                let mut paid = false;
                for &item in items {
                    let owned: i64 = tx.query_row(
                        &format!(
                            "SELECT COALESCE(SUM(amount),0) FROM inventory_items
                             WHERE character_id=?1 AND {IN_BAG} AND item_id=?2"
                        ),
                        params![owner, item],
                        |row| row.get(0),
                    )?;
                    if amount > 0 && owned >= i64::from(amount) {
                        paid = changes::remove_items(&tx, owner, item, amount)?;
                        break;
                    }
                }
                if !paid {
                    return Ok(ExpandOutcome::CannotPay);
                }
            }
        }
        tx.commit()?;
        Ok(ExpandOutcome::Expanded(grown))
    }
}
