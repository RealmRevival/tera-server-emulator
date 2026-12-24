// SPDX-License-Identifier: AGPL-3.0-only

pub(crate) mod boxes;
pub(crate) mod changes;
mod combining;
mod crystals;
mod dismantling;
mod dyes;
mod etching;
pub(crate) mod expansion;
mod fishing;
mod fusing;
mod guild_bank;
pub(crate) mod lifetimes;
mod options;
#[cfg(test)]
mod pocket_tests;
mod rework;
pub(crate) mod state;
pub(crate) mod trade;
mod upgrading;
mod vault;
pub(crate) mod workshop;

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Result, Row, TransactionBehavior, params};

use crate::Store;
pub use boxes::OpenedBox;
pub use combining::{Combined, Yield};
pub use crystals::Detached;
pub use dismantling::{DismantleInput, DismantleOutcome, DismantleOutput};
pub use dyes::DyeOutcome;
pub use etching::EtchOutcome;
pub use expansion::{ExpandOutcome, ExpansionCost};
pub use fishing::{Landed, Tackle};
pub use fusing::Fusing;
pub use guild_bank::{BANK_TAB, BankAction, BankAnswer, BankEntry, BankMove, BankRefusal};
pub use lifetimes::{EndedItems, KeptItem, TimedItem};
pub use options::{Drawn, OptionChange, OptionOutcome};
pub use rework::{ItemRework, ReworkOutcome};
pub use state::{Crystal, Dye, Etching, Fitting, ItemState, ItemTraits, NewOptions, SOCKETS};
pub use trade::{PastItem, PastTrade, TradeItem, TradeOffer, TradeOutcome};
pub use upgrading::ItemCondition;
pub use workshop::PocketOutcome;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Container {
    Inventory = 0,
    Vault = 100,
    Pocket = 101,
    /// Attachments of mails this character has received and not taken yet.
    Mail = 102,
    /// Items that have ended. They have no owner, so nothing a player does finds them.
    Ended = 103,
    /// Items in offers of the trade broker. They have no owner either.
    Broker = 104,
    /// What companions wear (`companion_clothes`). It belongs to the owner of the companion.
    Companion = 105,
    /// Items in the bank of a guild, whose negative number is their owner.
    GuildBank = 106,
    /// The other extra pockets; [`Container::Pocket`] is the first.
    SecondPocket = 107,
    ThirdPocket = 108,
    Equipment = 14,
}

/// Everything a character has at hand: its bag and the extra pockets. SQL for
/// [`Container::is_bag`].
pub(crate) const IN_BAG: &str = "container IN (0,101,107,108)";

impl Container {
    /// The bag and its extra pockets, by the number the client gives them.
    pub const BAGS: [Self; 4] = [
        Self::Inventory,
        Self::Pocket,
        Self::SecondPocket,
        Self::ThirdPocket,
    ];

    /// The bag (0) or one of its extra pockets.
    pub fn bag(number: i32) -> Option<Self> {
        Self::BAGS.get(usize::try_from(number).ok()?).copied()
    }

    /// The number of the bag or pocket; `None` for any other container.
    pub fn bag_number(self) -> Option<i32> {
        let place = Self::BAGS.iter().position(|bag| *bag == self)?;
        i32::try_from(place).ok()
    }

    /// Whether this is the bag or one of its extra pockets.
    pub fn is_bag(self) -> bool {
        Self::BAGS.contains(&self)
    }

    /// Whether this is an extra pocket.
    pub fn is_pocket(self) -> bool {
        self.is_bag() && self != Self::Inventory
    }

    pub fn from_wire(id: u32) -> Option<Self> {
        match id {
            0 => Some(Self::Inventory),
            100 => Some(Self::Vault),
            14 => Some(Self::Equipment),
            _ => None,
        }
    }

    /// Whether the character has what lies here with it, worn or in a bag.
    pub fn is_carried(self) -> bool {
        self.is_bag() || self == Self::Equipment
    }

    /// The most slots this container can ever have; [`Store::container_slots`] gives what a
    /// character has now.
    pub fn capacity(self) -> u32 {
        match self {
            Self::Inventory => 120,
            Self::Pocket | Self::SecondPocket | Self::ThirdPocket => 80,
            Self::Equipment => 24,
            Self::Vault => 100,
            Self::Mail | Self::Ended | Self::Broker | Self::Companion | Self::GuildBank => 0,
        }
    }

    pub fn destination_capacity(self) -> u32 {
        if self == Self::Vault {
            72
        } else {
            self.capacity()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemSlot {
    pub container: Container,
    pub slot: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MoveOutcome {
    Moved(i64),
    Full,
    Rejected,
}

pub struct MoveItem {
    pub from: ItemSlot,
    pub to: Container,
    pub destination: Option<u32>,
    pub swap: bool,
    pub expected_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub db_id: i64,
    pub template: u32,
    pub position: ItemSlot,
    pub amount: u32,
    pub enchant: u32,
    pub soulbound: bool,
    pub wear: u32,
    /// What failed enchant attempts add to the next one, in 1/10,000.
    pub failure_bonus: u32,
    /// A failed enchant attempt damaged the item.
    pub damaged: bool,
    /// When the item ends, in Unix seconds. `None` for good.
    pub ends_at: Option<i64>,
    /// Crystals, options and flags of this instance.
    pub state: ItemState,
    /// Anything of the above is stored for this instance.
    stateful: bool,
}

/// The columns [`row_item`] reads.
fn columns() -> String {
    format!(
        "db_id, item_id, container, slot, amount, enchant, soulbound,
         COALESCE((SELECT wear FROM equipment_wear WHERE instance=db_id),0),
         COALESCE((SELECT failure_bonus FROM item_upgrades WHERE instance=db_id),0),
         COALESCE((SELECT damaged FROM item_upgrades WHERE instance=db_id),0),
         {},{}",
        state::STATEFUL,
        lifetimes::ENDS_AT
    )
}

fn row_item(row: &Row<'_>) -> Result<Item> {
    let container = match row.get(2)? {
        101 => Container::Pocket,
        102 => Container::Mail,
        103 => Container::Ended,
        104 => Container::Broker,
        105 => Container::Companion,
        106 => Container::GuildBank,
        107 => Container::SecondPocket,
        108 => Container::ThirdPocket,
        id => Container::from_wire(id).ok_or(rusqlite::Error::InvalidQuery)?,
    };
    Ok(Item {
        db_id: row.get(0)?,
        template: row.get(1)?,
        position: ItemSlot {
            container,
            slot: row.get(3)?,
        },
        amount: row.get(4)?,
        enchant: row.get(5)?,
        soulbound: row.get(6)?,
        wear: row.get(7)?,
        failure_bonus: row.get(8)?,
        damaged: row.get(9)?,
        state: ItemState::default(),
        stateful: row.get(10)?,
        ends_at: row.get(11)?,
    })
}

fn read_item(connection: &Connection, owner: i32, id: i64) -> Result<Option<Item>> {
    connection
        .query_row(
            &format!(
                "SELECT {} FROM inventory_items WHERE character_id = ?1 AND db_id = ?2",
                columns()
            ),
            params![owner, id],
            row_item,
        )
        .optional()?
        .map(|item| with_state(connection, item))
        .transpose()
}

/// Adds the state that has its own tables.
fn with_state(connection: &Connection, mut item: Item) -> Result<Item> {
    if item.stateful {
        item.state = state::read(connection, item.db_id)?;
    }
    Ok(item)
}

impl Store {
    pub fn items(&self, owner: i32, container: Container) -> Result<Vec<Item>> {
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT {} FROM inventory_items
             WHERE character_id = ?1 AND container = ?2 ORDER BY slot, db_id",
            columns()
        ))?;
        query
            .query_map(params![owner, container as u32], row_item)?
            .map(|item| with_state(&self.connection, item?))
            .collect()
    }

    /// What lies in the bag and then in its extra pockets.
    pub fn bag_items(&self, owner: i32) -> Result<Vec<Item>> {
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT {} FROM inventory_items
             WHERE character_id = ?1 AND {IN_BAG} ORDER BY container, slot, db_id",
            columns()
        ))?;
        query
            .query_map([owner], row_item)?
            .map(|item| with_state(&self.connection, item?))
            .collect()
    }

    pub fn item(&self, owner: i32, id: i64) -> Result<Option<Item>> {
        read_item(&self.connection, owner, id)
    }

    pub fn money(&self, owner: i32) -> Result<i64> {
        self.connection.query_row(
            "SELECT money FROM characters WHERE id = ?1",
            [owner],
            |row| row.get(0),
        )
    }

    /// Takes `price` from the character. `false`, with nothing taken, when it has less.
    pub fn take_money(&mut self, owner: i32, price: i64) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let paid = price >= 0 && changes::change_balance(&tx, owner, -price)?.is_some();
        tx.commit()?;
        Ok(paid)
    }

    pub fn move_item(&mut self, owner: i32, movement: MoveItem) -> Result<Option<i64>> {
        Ok(match self.move_quantity(owner, movement, 0, 0)? {
            MoveOutcome::Moved(id) => Some(id),
            MoveOutcome::Full | MoveOutcome::Rejected => None,
        })
    }

    /// Puts an item on, in exchange for what is in its slot, and with `bind` binds it to the
    /// character: both or neither.
    pub fn wear_item(&mut self, owner: i32, movement: MoveItem, bind: bool) -> Result<bool> {
        let outcome = self.relocate(owner, movement, 0, 0, bind)?;
        Ok(matches!(outcome, MoveOutcome::Moved(_)))
    }

    /// A zero quantity requests the whole stack. An explicit partial transfer
    /// either creates a new stack or tops up an identical stack in the chosen slot.
    pub fn move_quantity(
        &mut self,
        owner: i32,
        movement: MoveItem,
        amount: u32,
        template: u32,
    ) -> Result<MoveOutcome> {
        self.relocate(owner, movement, amount, template, false)
    }

    fn relocate(
        &mut self,
        owner: i32,
        movement: MoveItem,
        amount: u32,
        template: u32,
        bind: bool,
    ) -> Result<MoveOutcome> {
        let MoveItem {
            from,
            to,
            destination,
            swap,
            expected_id,
        } = movement;
        for place in [from.container, to] {
            if place.is_pocket() && !self.has_pocket(owner, place)? {
                return Ok(MoveOutcome::Rejected);
            }
        }
        let capacity = if to.is_bag() {
            self.container_slots(owner, to)?
        } else {
            to.destination_capacity()
        };
        if from.slot >= from.container.capacity()
            || destination.is_some_and(|slot| slot >= capacity)
        {
            return Ok(MoveOutcome::Rejected);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let read_slot = |position: ItemSlot| {
            tx.query_row(
                &format!("SELECT {} FROM inventory_items WHERE character_id=?1 AND container=?2 AND slot=?3 ORDER BY db_id LIMIT 1", columns()),
                params![owner, position.container as u32, position.slot],
                row_item,
            ).optional()
        };
        let Some(stack) = read_slot(from)? else {
            return Ok(MoveOutcome::Rejected);
        };
        let source = stack.db_id;
        if expected_id.is_some_and(|expected| expected != source)
            || amount > i32::MAX as u32
            || amount > stack.amount
            || (template != 0 && template != stack.template)
        {
            return Ok(MoveOutcome::Rejected);
        }
        if (amount != 0 || template != 0)
            && !(from.container.is_bag() && to == Container::Vault
                || from.container == Container::Vault && to.is_bag())
        {
            return Ok(MoveOutcome::Rejected);
        }
        let mut target = match destination {
            Some(slot) => read_slot(ItemSlot {
                container: to,
                slot,
            })?,
            None => None,
        };
        if target.as_ref().is_some_and(|item| item.db_id == source) {
            return Ok(MoveOutcome::Moved(source));
        }
        // What is taken out without naming a slot joins the stacks in the bag as goods do. Goods
        // with an end keep a slot of their own, since stacks share the latest of their ends.
        if from.container == Container::Vault
            && to == Container::Inventory
            && destination.is_none()
            && amount > 0
            && stack.is_common()
            && stack.ends_at.is_none()
            && changes::max_stack(&tx, stack.template)? > 1
        {
            let goods = (stack.template, amount);
            if !changes::remove_from_container(
                &tx,
                owner,
                from.container,
                source,
                stack.amount,
                amount,
            )? {
                return Ok(MoveOutcome::Rejected);
            }
            if !changes::give_back(&tx, owner, goods, stack.soulbound)? {
                return Ok(MoveOutcome::Full);
            }
            tx.commit()?;
            return Ok(MoveOutcome::Moved(source));
        }
        // GF right-click deposits request slot zero even when occupied. They join a stack of the
        // same kind, wherever it lies.
        let fits =
            |item: &Item| item.stacks_with(&stack) && item.amount <= i32::MAX as u32 - amount;
        if from.container == Container::Inventory
            && to == Container::Vault
            && amount > 0
            && destination.is_none_or(|slot| slot == 0)
            && !target.as_ref().is_some_and(fits)
        {
            let mut query = tx.prepare_cached(&format!(
                "SELECT {} FROM inventory_items WHERE character_id=?1 AND container=?2
                 AND item_id=?3 ORDER BY amount DESC, slot",
                columns()
            ))?;
            let same = query.query_map(params![owner, to as u32, stack.template], row_item)?;
            let same = same.collect::<Result<Vec<_>>>()?;
            if let Some(joined) = same.into_iter().find(|item| fits(item)) {
                target = Some(joined);
            }
        }
        let partial = amount > 0 && amount < stack.amount;
        let merge = amount > 0
            && target.as_ref().is_some_and(|item| {
                item.stacks_with(&stack) && (item.amount > 1 || stack.amount > 1)
            });
        // Keep compatible merges, but never withdraw an unrelated item implicitly.
        let auto_deposit = from.container.is_bag()
            && to == Container::Vault
            && destination == Some(0)
            && target.is_some()
            && !merge;
        if auto_deposit {
            target = None;
        }
        let (to, slot) = if let Some(slot) = destination.filter(|_| !auto_deposit) {
            (to, slot)
        } else if to == Container::Inventory {
            // Without a place of its own it goes where any new item would.
            match changes::free_place(&tx, owner, stack.template)? {
                Some(place) => (place.container, place.slot),
                None => return Ok(MoveOutcome::Full),
            }
        } else {
            let mut query = tx.prepare_cached(
                "SELECT slot FROM inventory_items WHERE character_id=?1 AND container=?2",
            )?;
            let occupied = query
                .query_map(params![owner, to as u32], |row| row.get(0))?
                .collect::<Result<HashSet<u32>>>()?;
            let Some(slot) = (0..capacity).find(|slot| !occupied.contains(slot)) else {
                return Ok(MoveOutcome::Full);
            };
            (to, slot)
        };
        // A part of a stack is a new instance, which state cannot follow.
        if (target.is_some() && !merge && (partial || !swap)) || (partial && stack.stateful) {
            return Ok(MoveOutcome::Rejected);
        }
        if partial || merge {
            if !changes::remove_from_container(
                &tx,
                owner,
                from.container,
                source,
                stack.amount,
                amount,
            )? {
                return Ok(MoveOutcome::Rejected);
            }
            let id = if let Some(item) = target {
                if item.amount > i32::MAX as u32 - amount {
                    return Ok(MoveOutcome::Rejected);
                }
                tx.execute(
                    "UPDATE inventory_items SET amount=amount+?1 WHERE db_id=?2 AND character_id=?3",
                    params![amount, item.db_id, owner],
                )?;
                item.db_id
            } else {
                tx.execute(
                    "INSERT INTO inventory_items (character_id,item_id,container,slot,amount,enchant,soulbound)
                     VALUES (?1,?2,?3,?4,?5,?6,?7)",
                    params![owner, stack.template, to as u32, slot, amount, stack.enchant, stack.soulbound])?;
                let id = tx.last_insert_rowid();
                lifetimes::set_end(&tx, id, stack.ends_at)?;
                id
            };
            tx.commit()?;
            return Ok(MoveOutcome::Moved(id));
        }
        let update = |id, container: Container, slot| {
            tx.execute(
            "UPDATE inventory_items SET container=?2, slot=?3 WHERE db_id=?1 AND character_id=?4",
            params![id, container as u32, slot, owner],
        )
        };
        update(source, to, slot)?;
        if bind {
            tx.execute(
                "UPDATE inventory_items SET soulbound=1 WHERE db_id=?1",
                [source],
            )?;
        }
        if let Some(target) = target {
            update(target.db_id, from.container, from.slot)?;
        }
        tx.commit()?;
        Ok(MoveOutcome::Moved(source))
    }

    /// Puts what lies in `bag`, the bag or an extra pocket, into other slots of it.
    pub fn sort_bag(
        &mut self,
        owner: i32,
        bag: Container,
        requested: &[(i64, u32)],
    ) -> Result<bool> {
        let capacity = self.container_slots(owner, bag)?;
        let targets: HashMap<_, _> = requested.iter().copied().collect();
        let slots: HashSet<_> = targets.values().copied().collect();
        if !bag.is_bag()
            || requested.is_empty()
            || requested.len() != targets.len()
            || slots.len() != targets.len()
            || slots.iter().any(|&slot| slot >= capacity)
        {
            return Ok(false);
        }

        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: HashMap<i64, u32> = {
            let mut query = tx.prepare_cached(
                "SELECT db_id, slot FROM inventory_items WHERE character_id=?1 AND container=?2",
            )?;
            query
                .query_map([owner, bag as i32], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<_>>()?
        };
        if targets.keys().any(|id| !existing.contains_key(id))
            || existing
                .iter()
                .any(|(id, slot)| !targets.contains_key(id) && slots.contains(slot))
        {
            return Ok(false);
        }
        for (id, slot) in targets {
            tx.execute(
                "UPDATE inventory_items SET slot=?2 WHERE db_id=?1 AND character_id=?3 AND container=?4",
                params![id, slot, owner, bag as u32],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// The free slot of the bag or a pocket that a new `item` gets, if there is one.
    pub fn free_bag_slot(&self, owner: i32, item: u32) -> Result<Option<ItemSlot>> {
        changes::free_place(&self.connection, owner, item)
    }

    /// Destroys copies of the stack at a place in the bag or an extra pocket.
    pub fn remove_bag_amount(&mut self, owner: i32, at: ItemSlot, amount: u32) -> Result<bool> {
        if !at.container.is_bag() || at.slot >= at.container.capacity() || amount == 0 {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<(i64, u32)> = tx
            .query_row(
                "SELECT db_id, amount FROM inventory_items
             WHERE character_id=?1 AND container=?3 AND slot=?2 ORDER BY db_id LIMIT 1",
                params![owner, at.slot, at.container as u32],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((id, current)) = existing else {
            return Ok(false);
        };
        if !changes::remove_stack(&tx, owner, id, current, amount)? {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// Fills a new character's bag (`progression/starting_kit.tsv`). Everything is bound:
    /// characters are free, so what they begin with must not be worth anything to others.
    pub fn ensure_starter_items(&mut self, owner: i32, class: i32) -> Result<()> {
        let kit = tera_assets::starting_kit(class).iter();
        let items = kit.filter(|own| own.worn_slot == 0);
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let seeded: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM inventory_seeded WHERE character_id = ?1)
                 OR EXISTS (SELECT 1 FROM inventory_items WHERE character_id = ?1 AND container = 0)",
            [owner],
            |row| row.get(0),
        )?;
        if !seeded {
            for (slot, own) in items.enumerate() {
                tx.execute(
                    "INSERT INTO inventory_items
                     (character_id, item_id, container, slot, amount, soulbound)
                     VALUES (?1, ?2, 0, ?3, ?4, 1)",
                    params![owner, own.item, slot as i32, own.amount],
                )?;
            }
        }
        tx.execute(
            "INSERT OR IGNORE INTO inventory_seeded (character_id) VALUES (?1)",
            [owner],
        )?;
        tx.commit()
    }

    pub fn ensure_starter_equipment(&mut self, owner: i32, class: i32) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let seeded: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM equipment_seeded WHERE character_id = ?1)
                 OR EXISTS (SELECT 1 FROM inventory_items WHERE character_id = ?1 AND container = 14)",
            [owner],
            |row| row.get(0),
        )?;
        let kit = tera_assets::starting_kit(class).iter();
        for own in kit.filter(|own| own.worn_slot > 0 && !seeded) {
            tx.execute(
                "INSERT INTO inventory_items
                 (character_id, item_id, container, slot, amount, soulbound)
                 VALUES (?1, ?2, 14, ?3, ?4, 1)",
                params![owner, own.item, own.worn_slot, own.amount],
            )?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO equipment_seeded (character_id) VALUES (?1)",
            [owner],
        )?;
        tx.commit()
    }
}
