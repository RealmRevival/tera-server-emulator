// SPDX-License-Identifier: AGPL-3.0-only
//! Work on one piece of gear (enchanting, repair): its price, its materials and what becomes of
//! the item change together or not at all.
use super::{Item, changes, state::NO_CRYSTALS};
use crate::Store;
use rusqlite::{Result, TransactionBehavior, params};

/// What work on an item can change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemCondition {
    pub enchant: u32,
    /// What failed attempts add to the next one, in 1/10,000.
    pub failure_bonus: u32,
    /// A failed attempt damaged the item. It keeps its values but must be repaired before it
    /// can be enchanted again.
    pub damaged: bool,
}

impl Item {
    pub fn condition(&self) -> ItemCondition {
        ItemCondition {
            enchant: self.enchant,
            failure_bonus: self.failure_bonus,
            damaged: self.damaged,
        }
    }
}

impl Store {
    /// Items of `template` in the bag, where [`Store::work_on_item`] takes its materials.
    pub fn amount_in_bag(&self, owner: i32, template: u32) -> Result<u64> {
        let held: i64 = self.connection.query_row(
            &format!(
                "SELECT COALESCE(SUM(amount),0) FROM inventory_items
                 WHERE character_id=?1 AND container=0 AND item_id=?2 AND {NO_CRYSTALS}"
            ),
            params![owner, template],
            |row| row.get(0),
        )?;
        Ok(held.max(0) as u64)
    }

    /// Takes `price` and `materials` and leaves `item` in the condition `after`. `false`, with
    /// nothing changed, when the item is worn, stored or no longer as it was read, or when the
    /// money or a material is missing.
    pub fn work_on_item(
        &mut self,
        owner: i32,
        item: &Item,
        after: ItemCondition,
        price: i64,
        materials: &[(u32, u32)],
    ) -> Result<bool> {
        let before = item.condition();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // The item changes first, so a material of the same kind never consumes it.
        let changed = tx.execute(
            "UPDATE inventory_items SET enchant=?5
             WHERE character_id=?1 AND db_id=?2 AND item_id=?3 AND enchant=?4 AND amount=1
               AND container IN (0,101)
               AND COALESCE((SELECT failure_bonus FROM item_upgrades WHERE instance=db_id),0)=?6
               AND COALESCE((SELECT damaged FROM item_upgrades WHERE instance=db_id),0)=?7",
            params![
                owner,
                item.db_id,
                item.template,
                before.enchant,
                after.enchant,
                before.failure_bonus,
                before.damaged
            ],
        )?;
        if changed == 0 || price < 0 || changes::change_balance(&tx, owner, -price)?.is_none() {
            return Ok(false);
        }
        for &(material, amount) in materials {
            if amount == 0 || !changes::remove_items(&tx, owner, material, amount)? {
                return Ok(false);
            }
        }
        if after.failure_bonus == 0 && !after.damaged {
            tx.execute("DELETE FROM item_upgrades WHERE instance=?1", [item.db_id])?;
        } else {
            tx.execute(
                "INSERT INTO item_upgrades(instance,failure_bonus,damaged) VALUES (?1,?2,?3)
                 ON CONFLICT(instance) DO UPDATE SET failure_bonus=?2,damaged=?3",
                params![item.db_id, after.failure_bonus, after.damaged],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }
}
