// SPDX-License-Identifier: AGPL-3.0-only
//! Inventory and wallet mutations inside a caller-owned transaction.
//! A rejected batch must roll back its scope, including any earlier stack changes.

use super::{
    Container,
    expansion::slots,
    lifetimes::{ENDS_AT, end_of, new_end, set_end},
    state::{NO_CRYSTALS, STATEFUL, UNTOUCHED, plain, roll},
};
use crate::{Store, services::SaleStack};
use rusqlite::{
    Connection, OptionalExtension, Result, Savepoint, Transaction, TransactionBehavior, params,
};
use std::{collections::HashSet, ops::Deref};

/// Limit writes to an explicit transaction or a savepoint in one.
pub(crate) trait WriteScope: Deref<Target = Connection> {}
impl WriteScope for Transaction<'_> {}
impl WriteScope for Savepoint<'_> {}

pub(crate) fn change_balance(tx: &impl WriteScope, owner: i32, delta: i64) -> Result<Option<i64>> {
    let Some(minimum) = delta.min(0).checked_neg() else {
        return Ok(None);
    };
    tx.query_row(
        "UPDATE characters SET money=money+?2
         WHERE id=?1 AND money>=?3 AND money<=?4 RETURNING money",
        params![owner, delta, minimum, i64::MAX - delta.max(0)],
        |row| row.get(0),
    )
    .optional()
}

/// Adds `amount` of `item` to the bag: first to its plain stacks, up to what a stack may hold
/// ([`crate::Store::limit_stacks`]), then as new stacks in free slots. `false`, with nothing
/// written, when the bag has too few free slots.
pub(crate) fn add_item(tx: &impl WriteScope, owner: i32, item: u32, amount: u32) -> Result<bool> {
    add_copies(tx, owner, item, amount, false)
}

/// The most copies of `item` one stack holds.
pub(crate) fn max_stack(connection: &Connection, item: u32) -> Result<u32> {
    connection
        .prepare_cached("SELECT max_stack(?1)")?
        .query_row([item], |row| row.get(0))
}

/// [`add_item`] for copies that are all `bound` to the character or all free, except that those
/// of a kind that binds on pickup ([`crate::Store::bind_on_pickup`]) are always bound. The two
/// never share a stack.
///
/// The time of a kind with a lifetime ([`crate::Store::limit_lifetimes`]) starts here. The new
/// copies and the stacks of the kind that run already then all last until the latest of their
/// ends. Stacks that last for good stay apart.
pub(crate) fn add_copies(
    tx: &impl WriteScope,
    owner: i32,
    item: u32,
    amount: u32,
    bound: bool,
) -> Result<bool> {
    let ends_at = new_end(tx, item)?;
    place_copies(tx, owner, (item, amount), bound, ends_at, Arrival::New)
}

/// [`add_item`] for what a monster dropped, which may be identified where the same item from
/// elsewhere is not.
pub(crate) fn add_drop(tx: &impl WriteScope, owner: i32, item: u32, amount: u32) -> Result<bool> {
    let ends_at = new_end(tx, item)?;
    place_copies(tx, owner, (item, amount), false, ends_at, Arrival::Drop)
}

/// How an item comes into a bag.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arrival {
    /// Nobody had it before: its time starts now, and it may bind.
    New,
    /// New, from a monster.
    Drop,
    /// From another owner: it may bind.
    Passed,
    /// Back to who had it: it stays as it is.
    Back,
}

/// Puts copies that had another owner before, and no end, into the bag. Their time does not start
/// now.
pub(crate) fn move_copies(
    tx: &impl WriteScope,
    owner: i32,
    item: u32,
    amount: u32,
    bound: bool,
) -> Result<bool> {
    place_copies(tx, owner, (item, amount), bound, None, Arrival::Passed)
}

/// The stacks in the bag that new copies of `item` may join, as instance, amount and end. Single
/// items never share a stack, nor an end.
fn open_stacks(
    tx: &impl WriteScope,
    owner: i32,
    item: u32,
    bound: bool,
    lasting: bool,
) -> Result<Vec<(i64, u32, Option<i64>)>> {
    tx.prepare_cached(&format!(
        "SELECT db_id,amount,{ENDS_AT} FROM inventory_items
         WHERE character_id=?1 AND container=0 AND item_id=?2 AND max_stack(?2)>1
           AND enchant=0 AND soulbound=?3 AND NOT {STATEFUL}
           AND ({ENDS_AT} IS NULL)=?4 AND COALESCE({ENDS_AT}>server_time(),1)
         ORDER BY slot, db_id"
    ))?
    .query_map(params![owner, item, bound, lasting], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })?
    .collect()
}

fn binds_on_pickup(connection: &Connection, item: u32) -> Result<bool> {
    connection
        .prepare_cached("SELECT binds_on_pickup(?1)")?
        .query_row([item], |row| row.get(0))
}

/// How many new copies of `item` the stacks in the bag still take, and how many a stack holds.
pub(super) fn room_in_stacks(tx: &impl WriteScope, owner: i32, item: u32) -> Result<(u64, u32)> {
    let most = max_stack(tx, item)?.max(1);
    let lasting = new_end(tx, item)?.is_none();
    let stacks = open_stacks(tx, owner, item, binds_on_pickup(tx, item)?, lasting)?;
    let room = stacks.iter().map(|stack| most.saturating_sub(stack.1));
    Ok((room.map(u64::from).sum(), most))
}

fn place_copies(
    tx: &impl WriteScope,
    owner: i32,
    (item, amount): (u32, u32),
    bound: bool,
    ends_at: Option<i64>,
    arrival: Arrival,
) -> Result<bool> {
    if item == 0 || amount == 0 || amount > i32::MAX as u32 {
        return Ok(false);
    }
    let max_stack = max_stack(tx, item)?;
    let bound = bound || arrival != Arrival::Back && binds_on_pickup(tx, item)?;
    let stacks = open_stacks(tx, owner, item, bound, ends_at.is_none())?;
    let ends_at = stacks
        .iter()
        .filter_map(|stack| stack.2)
        .chain(ends_at)
        .max();
    let mut left = amount;
    let mut filled = Vec::new();
    for &(id, held, _) in stacks.iter().filter(|stack| stack.1 < max_stack) {
        let added = left.min(max_stack - held);
        if added > 0 {
            filled.push((id, added));
            left -= added;
        }
    }
    let needed = left.div_ceil(max_stack) as usize;
    let free = free_slots(tx, owner, needed)?;
    if free.len() < needed {
        return Ok(false);
    }
    for (id, added) in filled {
        tx.execute(
            "UPDATE inventory_items SET amount=amount+?2 WHERE db_id=?1",
            params![id, added],
        )?;
    }
    for (id, _, end) in stacks {
        if end != ends_at {
            set_end(tx, id, ends_at)?;
        }
    }
    for slot in free {
        let added = left.min(max_stack);
        tx.execute(
            "INSERT INTO inventory_items (character_id,item_id,container,slot,amount,soulbound)
             VALUES (?1,?2,0,?3,?4,?5)",
            params![owner, item, slot, added, bound],
        )?;
        let instance = tx.last_insert_rowid();
        set_end(tx, instance, ends_at)?;
        if added == 1 {
            roll(tx, instance, item, arrival == Arrival::Drop)?;
        }
        left -= added;
    }
    Ok(true)
}

/// Takes an instance from wherever it lies and puts it, without an owner, into `container`.
pub(crate) fn take_out(tx: &impl WriteScope, instance: i64, container: Container) -> Result<()> {
    tx.execute(
        "UPDATE inventory_items SET character_id=0,container=?2,slot=0 WHERE db_id=?1",
        params![instance, container as u32],
    )?;
    forget_in_gear_sets(tx, instance)
}

/// A gear set that names an item which is gone could not be put on any more.
fn forget_in_gear_sets(tx: &impl WriteScope, instance: i64) -> Result<()> {
    tx.execute(
        "DELETE FROM equipment_presets WHERE instance=?1",
        [instance],
    )?;
    Ok(())
}

/// Puts an instance that waits in `container` for `holder` (0 for nobody) into the bag of
/// `owner`. Copies of a stackable item join its stacks; anything else keeps its row. `false`
/// without room, `None` without the item.
///
/// The time of a new item starts now, unless it runs already. One that had an owner before keeps
/// its end, or has none.
pub(crate) fn put_in_bag(
    tx: &impl WriteScope,
    owner: i32,
    instance: i64,
    (holder, container): (i32, Container),
    arrival: Arrival,
) -> Result<Option<bool>> {
    let found: Option<(u32, u32, bool, bool)> = tx
        .query_row(
            &format!(
                "SELECT item_id,amount,soulbound,enchant=0 AND NOT {STATEFUL} FROM inventory_items
                 WHERE db_id=?1 AND character_id=?2 AND container=?3"
            ),
            params![instance, holder, container as u32],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((item, amount, bound, plain)) = found else {
        return Ok(None);
    };
    let fresh = matches!(arrival, Arrival::New | Arrival::Drop);
    let ends_at = end_of(tx, instance)?;
    if plain && ends_at.is_none() && max_stack(tx, item)? > 1 {
        tx.execute("DELETE FROM inventory_items WHERE db_id=?1", [instance])?;
        let ends_at = if fresh { new_end(tx, item)? } else { None };
        return place_copies(tx, owner, (item, amount), bound, ends_at, arrival).map(Some);
    }
    let Some(slot) = free_slot(tx, owner)? else {
        return Ok(Some(false));
    };
    tx.execute(
        "UPDATE inventory_items SET character_id=?3,container=0,slot=?2,
                soulbound=soulbound OR (?4 AND binds_on_pickup(item_id)) WHERE db_id=?1",
        params![instance, slot, owner, arrival != Arrival::Back],
    )?;
    if fresh && ends_at.is_none() {
        set_end(tx, instance, new_end(tx, item)?)?;
    }
    Ok(Some(true))
}

/// The first empty slot of the bag.
pub(super) fn free_slot(tx: &impl WriteScope, owner: i32) -> Result<Option<u32>> {
    Ok(free_slots(tx, owner, 1)?.first().copied())
}

/// The first empty slots of the bag, at most `count`.
pub(crate) fn free_slots(tx: &impl WriteScope, owner: i32, count: usize) -> Result<Vec<u32>> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let occupied = tx
        .prepare_cached("SELECT slot FROM inventory_items WHERE character_id=?1 AND container=0")?
        .query_map([owner], |row| row.get(0))?
        .collect::<Result<HashSet<u32>>>()?;
    let capacity = slots(tx, owner, Container::Inventory)?;
    Ok((0..capacity)
        .filter(|slot| !occupied.contains(slot))
        .take(count)
        .collect())
}

/// The stack must still belong to this character and have the observed quantity.
pub(super) fn remove_stack(
    tx: &impl WriteScope,
    owner: i32,
    id: i64,
    current: u32,
    amount: u32,
) -> Result<bool> {
    remove_from_container(tx, owner, Container::Inventory, id, current, amount)
}

pub(crate) fn remove_from_container(
    tx: &impl WriteScope,
    owner: i32,
    container: Container,
    id: i64,
    current: u32,
    amount: u32,
) -> Result<bool> {
    if amount == 0 || amount > current {
        return Ok(false);
    }
    let affected = if amount == current {
        let gone = tx.execute("DELETE FROM inventory_items WHERE character_id=?1 AND container=?4 AND db_id=?2 AND amount=?3",
            params![owner, id, current, container as u32])?;
        if gone == 1 {
            forget_in_gear_sets(tx, id)?;
        }
        gone
    } else {
        tx.execute(
            "UPDATE inventory_items SET amount=amount-?4
                    WHERE character_id=?1 AND container=?5 AND db_id=?2 AND amount=?3",
            params![owner, id, current, amount, container as u32],
        )?
    };
    Ok(affected == 1)
}

impl Store {
    /// Takes one of the stack `id` of `item` out of the bag or the pocket of `owner`; `false`
    /// when it is not there.
    pub fn use_up_item(&mut self, owner: i32, id: i64, item: u32) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut used = false;
        for bag in [Container::Inventory, Container::Pocket] {
            let held: Option<u32> = tx
                .query_row(
                    "SELECT amount FROM inventory_items
                     WHERE db_id=?1 AND character_id=?2 AND item_id=?3 AND container=?4",
                    params![id, owner, item, bag as u32],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(held) = held {
                used = remove_from_container(&tx, owner, bag, id, held, 1)?;
            }
        }
        tx.commit()?;
        Ok(used)
    }
}

/// Takes what a merchant buys out of its stack. There is no buying back: enchantment, options and
/// binding go with the item. Crystals are items of their own and must be taken out first.
pub(crate) fn remove_sale(tx: &Transaction<'_>, owner: i32, sale: &SaleStack) -> Result<bool> {
    let current: Option<u32> = tx
        .query_row(
            &format!(
                "SELECT amount FROM inventory_items WHERE character_id=?1 AND db_id=?2
                 AND item_id=?3 AND container=?4 AND slot=?5 AND {NO_CRYSTALS}"
            ),
            params![
                owner,
                sale.db_id,
                sale.item,
                sale.container as u32,
                sale.slot
            ],
            |row| row.get(0),
        )
        .optional()?;
    let sold = |current| {
        remove_from_container(tx, owner, sale.container, sale.db_id, current, sale.amount)
    };
    current.map_or(Ok(false), sold)
}

pub(crate) fn consume_inventory_item(
    tx: &Transaction<'_>,
    owner: i32,
    item: u32,
    db_id: Option<i64>,
) -> Result<bool> {
    let stack: Option<(i64, u32)> = tx
        .query_row(
            &format!(
                "SELECT db_id,amount FROM inventory_items
                 WHERE character_id=?1 AND item_id=?2 AND container=0 AND amount>0
                 AND (?3 IS NULL OR db_id=?3)
                 ORDER BY {ENDS_AT} IS NULL,{ENDS_AT},slot,db_id LIMIT 1"
            ),
            params![owner, item, db_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((id, amount)) = stack else {
        return Ok(false);
    };
    remove_stack(tx, owner, id, amount, 1)
}

/// Takes `amount` copies from the bag: enchanted ones last, before them those with an etching or
/// options, then any others with a state of their own. Of the rest those that end first go first. Items that hold crystals are never taken.
pub(crate) fn remove_items(
    tx: &impl WriteScope,
    owner: i32,
    item: u32,
    amount: u32,
) -> Result<bool> {
    remove_from(tx, owner, Container::Inventory, item, amount).map(|left| left == 0)
}

/// Removes up to `amount` copies from one container and returns how many are still to remove.
pub(crate) fn remove_from(
    tx: &impl WriteScope,
    owner: i32,
    container: Container,
    item: u32,
    mut amount: u32,
) -> Result<u32> {
    let stacks = {
        let mut query = tx.prepare_cached(&format!(
            "SELECT db_id,amount FROM inventory_items
             WHERE character_id=?1 AND container=?3 AND item_id=?2 AND {NO_CRYSTALS}
             ORDER BY enchant>0,NOT {UNTOUCHED},{STATEFUL},{ENDS_AT} IS NULL,{ENDS_AT},slot,db_id"
        ))?;
        query
            .query_map(params![owner, item, container as u32], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, u32>(1)?))
            })?
            .collect::<Result<Vec<_>>>()?
    };
    for (id, current) in stacks {
        let taken = amount.min(current);
        if taken == 0 {
            break;
        }
        if remove_from_container(tx, owner, container, id, current, taken)? {
            amount -= taken;
        }
    }
    Ok(amount)
}

/// Copies of `item` in the bag that are neither bound nor carry a state of their own.
pub(crate) fn plain_copies(connection: &Connection, owner: i32, item: u32) -> Result<u64> {
    let held: i64 = connection.query_row(
        &format!(
            "SELECT COALESCE(SUM(amount),0) FROM inventory_items
             WHERE character_id=?1 AND container=0 AND item_id=?2 AND {}",
            plain()
        ),
        params![owner, item],
        |row| row.get(0),
    )?;
    Ok(held.max(0) as u64)
}

/// Takes `amount` plain copies of `item` out of the bag's stacks: none that is bound or carries a
/// state of its own. `false` when the bag has fewer; the caller rolls back.
pub(crate) fn take_plain(tx: &impl WriteScope, owner: i32, item: u32, amount: u32) -> Result<bool> {
    let stacks: Vec<(i64, u32)> = tx
        .prepare_cached(&format!(
            "SELECT db_id,amount FROM inventory_items
             WHERE character_id=?1 AND container=0 AND item_id=?2 AND {}
             ORDER BY slot, db_id",
            plain()
        ))?
        .query_map(params![owner, item], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_>>()?;
    let mut left = amount;
    for (id, held) in stacks {
        let taken = left.min(held);
        if taken > 0 && !remove_stack(tx, owner, id, held, taken)? {
            return Ok(false);
        }
        left -= taken;
    }
    Ok(left == 0)
}

/// Apply in caller order so consumption can free a slot for a subsequent grant.
pub(crate) fn apply_delta(
    tx: &impl WriteScope,
    owner: i32,
    item: u32,
    amount: i32,
) -> Result<bool> {
    match amount {
        1.. => add_item(tx, owner, item, amount as u32),
        ..=-1 => remove_items(tx, owner, item, amount.unsigned_abs()),
        0 => Ok(true),
    }
}

/// Removes up to `amount` copies from the bag and succeeds whatever the bag holds.
pub(crate) fn discard_owned(
    tx: &impl WriteScope,
    owner: i32,
    item: u32,
    amount: u32,
) -> Result<bool> {
    let held: i64 = tx.query_row(
        &format!(
            "SELECT COALESCE(SUM(amount),0) FROM inventory_items
             WHERE character_id=?1 AND container=0 AND item_id=?2 AND {NO_CRYSTALS}"
        ),
        params![owner, item],
        |row| row.get(0),
    )?;
    let taken = u32::try_from(held.clamp(0, i64::from(amount))).unwrap_or(0);
    remove_items(tx, owner, item, taken)
}

/// Ownership includes storage and equipment. Recovery can fill a deficit but
/// never moves the player's existing stacks back to the bag. The new copies are `bound` or free.
pub(crate) fn restore_missing(
    tx: &impl WriteScope,
    owner: i32,
    item: u32,
    required: i32,
    bound: bool,
) -> Result<bool> {
    if required < 0 {
        return Ok(false);
    }
    let existing: i64 = tx.query_row(
        "SELECT COALESCE(SUM(amount),0) FROM inventory_items WHERE character_id=?1 AND item_id=?2",
        params![owner, item],
        |row| row.get(0),
    )?;
    let missing = i64::from(required) - existing;
    if missing <= 0 {
        return Ok(true);
    }
    add_copies(tx, owner, item, missing as u32, bound)
}
