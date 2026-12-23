// SPDX-License-Identifier: AGPL-3.0-only

mod boxes;
pub(crate) mod changes;
mod crystals;
mod dismantling;
pub(crate) mod expansion;
mod fishing;
pub(crate) mod lifetimes;
mod options;
pub(crate) mod state;
mod trade;
mod upgrading;
mod vault;
mod workshop;

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Result, Row, TransactionBehavior, params};

use crate::Store;
pub use boxes::OpenedBox;
pub use crystals::Detached;
pub use dismantling::{DismantleInput, DismantleOutcome, DismantleOutput};
pub use expansion::{ExpandOutcome, ExpansionCost};
pub use fishing::{Landed, Tackle};
pub use lifetimes::{EndedItems, KeptItem, TimedItem};
pub use options::{OptionChange, OptionOutcome};
pub use state::{Crystal, ItemState, ItemTraits, NewOptions, SOCKETS};
pub use trade::{TradeItem, TradeOffer, TradeOutcome};
pub use upgrading::ItemCondition;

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
    Equipment = 14,
}

impl Container {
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
        matches!(self, Self::Inventory | Self::Pocket | Self::Equipment)
    }

    /// The most slots this container can ever have; [`Store::container_slots`] gives what a
    /// character has now.
    pub fn capacity(self) -> u32 {
        match self {
            Self::Inventory => 120,
            Self::Pocket => 80,
            Self::Equipment => 24,
            Self::Vault => 100,
            Self::Mail | Self::Ended | Self::Broker => 0,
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
        if (from.container == Container::Pocket || to == Container::Pocket)
            && self.pocket_filter(owner)?.is_none()
        {
            return Ok(MoveOutcome::Rejected);
        }
        let capacity = match to {
            Container::Inventory | Container::Pocket => self.container_slots(owner, to)?,
            _ => to.destination_capacity(),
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
            && !matches!(
                (from.container, to),
                (Container::Inventory, Container::Vault) | (Container::Vault, Container::Inventory)
            )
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
        let partial = amount > 0 && amount < stack.amount;
        let merge = amount > 0
            && target.as_ref().is_some_and(|item| {
                item.stacks_with(&stack) && (item.amount > 1 || stack.amount > 1)
            });
        // GF right-click deposits request slot zero even when occupied.
        // Keep compatible merges, but never withdraw an unrelated item implicitly.
        let auto_deposit = from.container == Container::Inventory
            && to == Container::Vault
            && destination == Some(0)
            && target.is_some()
            && !merge;
        if auto_deposit {
            target = None;
        }
        let slot = if let Some(slot) = destination.filter(|_| !auto_deposit) {
            slot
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
            slot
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

    pub fn sort_inventory(&mut self, owner: i32, requested: &[(i64, u32)]) -> Result<bool> {
        let capacity = self.container_slots(owner, Container::Inventory)?;
        let targets: HashMap<_, _> = requested.iter().copied().collect();
        let slots: HashSet<_> = targets.values().copied().collect();
        if requested.is_empty()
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
                "SELECT db_id, slot FROM inventory_items WHERE character_id=?1 AND container=0",
            )?;
            query
                .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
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
                "UPDATE inventory_items SET slot=?2 WHERE db_id=?1 AND character_id=?3 AND container=0",
                params![id, slot, owner],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn remove_inventory_amount(&mut self, owner: i32, slot: u32, amount: u32) -> Result<bool> {
        if slot >= Container::Inventory.capacity() || amount == 0 {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<(i64, u32)> = tx
            .query_row(
                "SELECT db_id, amount FROM inventory_items
             WHERE character_id=?1 AND container=0 AND slot=?2 ORDER BY db_id LIMIT 1",
                params![owner, slot],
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

    /// Seeds a new character's bag with the starting creation items: 20 minor HP and 20
    /// minor MP potions; Reapers start with their own potions and three extra items.
    pub fn ensure_starter_items(&mut self, owner: i32, class: i32) -> Result<()> {
        const DEFAULT: &[(u32, u32)] = &[(6550, 20), (6560, 20)];
        const REAPER: &[(u32, u32)] = &[(6551, 20), (6561, 20), (362, 10), (391, 3), (200999, 5)];
        let items = if class == 8 { REAPER } else { DEFAULT };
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
            for (slot, (item, amount)) in items.iter().enumerate() {
                tx.execute(
                    "INSERT INTO inventory_items (character_id, item_id, container, slot, amount)
                     VALUES (?1, ?2, 0, ?3, ?4)",
                    params![owner, item, slot as i32, amount],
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
        let (weapon, body, gloves, boots) = match class {
            0 => (10001u32, 15004u32, 15005u32, 15006u32), // Warrior
            1 => (10002, 15001, 15002, 15003),             // Lancer
            2 => (10003, 15004, 15005, 15006),             // Slayer
            3 => (10004, 15001, 15002, 15003),             // Berserker
            4 => (10005, 15007, 15008, 15009),             // Sorcerer
            5 => (10006, 15004, 15005, 15006),             // Archer
            6 => (10007, 15007, 15008, 15009),             // Priest
            7 => (10008, 15007, 15008, 15009),             // Mystic
            8 => (80396, 80397, 80398, 80399),             // Reaper
            9 => (55005, 15001, 15002, 15003),             // Gunner
            10 => (82005, 15001, 15002, 15003),            // Brawler
            11 => (58171, 15007, 15008, 15009),            // Ninja
            12 => (59053, 15004, 15005, 15006),            // Valkyrie (Glaiver)
            _ => (10001, 15004, 15005, 15006),
        };
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "WITH gear(item_id, slot) AS (VALUES (?2, 1), (?3, 3), (?4, 4), (?5, 5))
             INSERT INTO inventory_items (character_id, item_id, container, slot, amount, soulbound)
             SELECT ?1, item_id, 14, slot, 1, 1 FROM gear
             WHERE NOT EXISTS (SELECT 1 FROM equipment_seeded WHERE character_id = ?1)
               AND NOT EXISTS (SELECT 1 FROM inventory_items WHERE character_id = ?1 AND container = 14)",
            params![owner, weapon, body, gloves, boots],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO equipment_seeded (character_id) VALUES (?1)",
            [owner],
        )?;
        tx.commit()
    }
}
