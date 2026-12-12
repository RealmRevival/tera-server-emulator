// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};

use crate::{
    Container, Store,
    quest_progress::{CharacterProgression, QuestItemChange},
};

pub struct SaleStack {
    pub db_id: i64,
    pub slot: u32,
    pub item: u32,
    pub amount: u32,
}

pub(super) fn change_balance(tx: &Transaction<'_>, owner: i32, delta: i64) -> Result<Option<i64>> {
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

pub(super) fn add_item(
    tx: &rusqlite::Connection,
    owner: i32,
    item: u32,
    amount: u32,
) -> Result<bool> {
    if item == 0 || amount == 0 || amount > i32::MAX as u32 {
        return Ok(false);
    }
    let existing: Option<i64> = tx
        .query_row(
            "SELECT db_id FROM inventory_items
             WHERE character_id=?1 AND container=0 AND item_id=?2
               AND enchant=0 AND soulbound=0 AND amount<=?3
             ORDER BY slot, db_id LIMIT 1",
            params![owner, item, i32::MAX as u32 - amount],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        tx.execute(
            "UPDATE inventory_items SET amount=amount+?2 WHERE db_id=?1",
            params![id, amount],
        )?;
        return Ok(true);
    }
    let occupied = {
        let mut query = tx.prepare_cached(
            "SELECT slot FROM inventory_items WHERE character_id=?1 AND container=0",
        )?;
        query
            .query_map([owner], |row| row.get(0))?
            .collect::<Result<HashSet<u32>>>()?
    };
    let Some(slot) = (0..Container::Inventory.capacity()).find(|slot| !occupied.contains(slot))
    else {
        return Ok(false);
    };
    tx.execute(
        "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
         VALUES (?1,?2,0,?3,?4)",
        params![owner, item, slot, amount],
    )?;
    Ok(true)
}

fn remove_stack(tx: &rusqlite::Connection, id: i64, current: u32, amount: u32) -> Result<()> {
    if current == amount {
        tx.execute("DELETE FROM inventory_items WHERE db_id=?1", [id])?;
    } else {
        tx.execute(
            "UPDATE inventory_items SET amount=amount-?2 WHERE db_id=?1",
            params![id, amount],
        )?;
    }
    Ok(())
}

fn remove_sale(
    tx: &Transaction<'_>,
    owner: i32,
    db_id: i64,
    item: u32,
    amount: u32,
    expected_slot: Option<u32>,
) -> Result<bool> {
    let current: Option<u32> = tx
        .query_row(
            "SELECT amount FROM inventory_items WHERE character_id=?1 AND db_id=?2
         AND item_id=?3 AND container=0 AND soulbound=0 AND enchant=0
         AND (?4 IS NULL OR slot=?4)",
            params![owner, db_id, item, expected_slot],
            |row| row.get(0),
        )
        .optional()?;
    let Some(current) = current.filter(|&current| amount > 0 && current >= amount) else {
        return Ok(false);
    };
    remove_stack(tx, db_id, current, amount)?;
    Ok(true)
}

fn consume_inventory_item(
    tx: &Transaction<'_>,
    owner: i32,
    item: u32,
    db_id: Option<i64>,
) -> Result<bool> {
    let stack: Option<(i64, u32)> = tx
        .query_row(
            "SELECT db_id,amount FROM inventory_items
         WHERE character_id=?1 AND item_id=?2 AND container=0 AND amount>0
         AND (?3 IS NULL OR db_id=?3)
         ORDER BY slot,db_id LIMIT 1",
            params![owner, item, db_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((id, amount)) = stack else {
        return Ok(false);
    };
    remove_stack(tx, id, amount, 1)?;
    Ok(true)
}

fn remove_items(tx: &rusqlite::Connection, owner: i32, item: u32, mut amount: u32) -> Result<bool> {
    let stacks = {
        let mut query = tx.prepare_cached(
            "SELECT db_id,amount FROM inventory_items
             WHERE character_id=?1 AND container=0 AND item_id=?2
             ORDER BY slot,db_id",
        )?;
        query
            .query_map(params![owner, item], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, u32>(1)?))
            })?
            .collect::<Result<Vec<_>>>()?
    };
    for (id, current) in stacks {
        let taken = amount.min(current);
        if taken > 0 {
            remove_stack(tx, id, current, taken)?;
        }
        amount -= taken;
        if amount == 0 {
            return Ok(true);
        }
    }
    Ok(amount == 0)
}

pub(crate) fn apply_quest_items(
    tx: &rusqlite::Connection,
    owner: i32,
    changes: &[QuestItemChange],
) -> Result<bool> {
    for change in changes {
        if change.restore_missing {
            if change.amount < 0 {
                return Ok(false);
            }
            let existing: i64 = tx.query_row(
                "SELECT COALESCE(SUM(amount),0) FROM inventory_items
                 WHERE character_id=?1 AND container=0 AND item_id=?2",
                params![owner, change.item],
                |row| row.get(0),
            )?;
            let missing = i64::from(change.amount) - existing;
            if missing > 0 && !add_item(tx, owner, change.item, missing as u32)? {
                return Ok(false);
            }
        } else {
            let success = match change.amount {
                1.. => add_item(tx, owner, change.item, change.amount as u32)?,
                ..=-1 => remove_items(tx, owner, change.item, change.amount.unsigned_abs())?,
                0 => true,
            };
            if !success {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

impl Store {
    pub fn progression(&self, owner: i32) -> Result<Option<CharacterProgression>> {
        self.connection
            .query_row(
                "SELECT level,exp,hp,mp,money FROM characters WHERE id=?1",
                [owner],
                |row| {
                    Ok(CharacterProgression {
                        level: row.get(0)?,
                        exp: row.get(1)?,
                        hp: row.get(2)?,
                        mp: row.get(3)?,
                        money: row.get(4)?,
                    })
                },
            )
            .optional()
    }

    pub fn save_progression(
        &mut self,
        owner: i32,
        progression: CharacterProgression,
    ) -> Result<bool> {
        let updated = self.connection.execute(
            "UPDATE characters SET level=?1,exp=?2,hp=?3,mp=?4,money=?5 WHERE id=?6",
            params![
                progression.level,
                progression.exp,
                progression.hp,
                progression.mp,
                progression.money,
                owner
            ],
        )?;
        Ok(updated > 0)
    }

    pub fn save_vitals(&self, owner: i32, hp: i64, mp: i32) -> Result<()> {
        self.connection.execute(
            "UPDATE characters SET hp=?1,mp=?2 WHERE id=?3",
            params![hp, mp, owner],
        )?;
        Ok(())
    }

    pub fn grant_loot(
        &mut self,
        owner: i32,
        item_id: u32,
        amount: u32,
        gold_item_id: u32,
    ) -> Result<Option<i64>> {
        if amount == 0 {
            return Ok(None);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let balance = if item_id == gold_item_id {
            let Some(balance) = change_balance(&tx, owner, i64::from(amount))? else {
                return Ok(None);
            };
            balance
        } else {
            if !add_item(&tx, owner, item_id, amount)? {
                return Ok(None);
            }
            tx.query_row("SELECT money FROM characters WHERE id=?1", [owner], |row| {
                row.get(0)
            })?
        };
        tx.commit()?;
        Ok(Some(balance))
    }

    pub fn active_crests(&self, owner: i32) -> Result<Vec<i32>> {
        let mut query = self.connection.prepare_cached(
            "SELECT crest_id FROM character_active_crests WHERE character_id=?1 ORDER BY crest_id",
        )?;
        query.query_map([owner], |row| row.get(0))?.collect()
    }

    pub fn set_crest(&self, owner: i32, crest_id: i32, enable: bool) -> Result<()> {
        if enable {
            self.connection.execute(
                "INSERT OR IGNORE INTO character_active_crests (character_id, crest_id) VALUES (?1, ?2)",
                params![owner, crest_id],
            )?;
        } else {
            self.connection.execute(
                "DELETE FROM character_active_crests WHERE character_id=?1 AND crest_id=?2",
                params![owner, crest_id],
            )?;
        }
        Ok(())
    }

    pub fn replace_crests(&mut self, owner: i32, crests: &[i32]) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM character_active_crests WHERE character_id=?1",
            [owner],
        )?;
        for &crest_id in crests {
            if crest_id > 0 {
                tx.execute(
                    "INSERT OR IGNORE INTO character_active_crests (character_id, crest_id) VALUES (?1, ?2)",
                    params![owner, crest_id],
                )?;
            }
        }
        tx.commit()
    }

    pub fn commit_storefront(
        &mut self,
        owner: i32,
        purchases: &[(u32, u32)],
        sales: &[SaleStack],
        money_delta: i64,
    ) -> Result<bool> {
        if purchases.is_empty() && sales.is_empty() {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if change_balance(&tx, owner, money_delta)?.is_none() {
            return Ok(false);
        }
        for sale in sales {
            if !remove_sale(
                &tx,
                owner,
                sale.db_id,
                sale.item,
                sale.amount,
                Some(sale.slot),
            )? {
                return Ok(false);
            }
        }
        for &(item, amount) in purchases {
            if !add_item(&tx, owner, item, amount)? {
                return Ok(false);
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// Apply inventory deltas and currency together, or roll back the entire exchange.
    pub fn exchange(
        &mut self,
        owner: i32,
        changes: &[(u32, i32)],
        money_delta: i64,
    ) -> Result<Option<i64>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(balance) = change_balance(&tx, owner, money_delta)? else {
            return Ok(None);
        };
        for &(item, amount) in changes {
            let success = match amount {
                1.. => add_item(&tx, owner, item, amount as u32)?,
                ..=-1 => remove_items(&tx, owner, item, amount.unsigned_abs())?,
                0 => true,
            };
            if !success {
                return Ok(None);
            }
        }
        tx.commit()?;
        Ok(Some(balance))
    }

    /// Sell an exact, unbound, unenchanted inventory stack.
    pub fn sell_inventory(
        &mut self,
        owner: i32,
        db_id: i64,
        item: u32,
        amount: u32,
        proceeds: i64,
    ) -> Result<Option<i64>> {
        if amount == 0 || proceeds <= 0 {
            return Ok(None);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !remove_sale(&tx, owner, db_id, item, amount, None)? {
            return Ok(None);
        }
        let Some(balance) = change_balance(&tx, owner, proceeds)? else {
            return Ok(None);
        };
        tx.commit()?;
        Ok(Some(balance))
    }

    /// Enchant an exact owned item, consuming configured material and currency atomically.
    pub fn upgrade_inventory(
        &mut self,
        owner: i32,
        db_id: i64,
        expected_enchant: u32,
        maximum_level: u32,
        material: Option<(u32, u32)>,
        cost: i64,
    ) -> Result<Option<i64>> {
        if cost < 0 || expected_enchant >= maximum_level.min(15) {
            return Ok(None);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item: Option<u32> = tx
            .query_row(
                "SELECT item_id FROM inventory_items
                 WHERE character_id=?1 AND db_id=?2 AND container IN (0,14)
                   AND enchant=?3 AND amount=1",
                params![owner, db_id, expected_enchant],
                |row| row.get(0),
            )
            .optional()?;
        let Some(item) = item else {
            return Ok(None);
        };
        let Some(balance) = change_balance(&tx, owner, -cost)? else {
            return Ok(None);
        };
        if let Some((template, amount)) = material
            && (template == 0
                || template == item
                || amount == 0
                || !remove_items(&tx, owner, template, amount)?)
        {
            return Ok(None);
        }
        tx.execute(
            "UPDATE inventory_items SET enchant=enchant+1 WHERE db_id=?1",
            [db_id],
        )?;
        tx.commit()?;
        Ok(Some(balance))
    }

    /// Consume an exact potion stack and persist both pools atomically.
    pub fn consume_healing_item(
        &mut self,
        owner: i32,
        item: u32,
        db_id: Option<i64>,
        hp: i64,
        mp: i32,
    ) -> Result<bool> {
        if hp <= 0 || mp < 0 {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !consume_inventory_item(&tx, owner, item, db_id)?
            || tx.execute(
                "UPDATE characters SET hp=?2,mp=?3 WHERE id=?1",
                params![owner, hp, mp],
            )? != 1
        {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn companions(&self, owner: i32) -> Result<Vec<u32>> {
        let mut query = self.connection.prepare_cached(
            "SELECT item_id FROM character_companions WHERE character_id=?1 ORDER BY item_id",
        )?;
        query.query_map([owner], |row| row.get(0))?.collect()
    }

    /// Learn a companion only if the corresponding inventory item can be consumed.
    pub fn register_companion(
        &mut self,
        owner: i32,
        item: u32,
        db_id: Option<i64>,
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "INSERT OR IGNORE INTO character_companions (character_id,item_id) VALUES (?1,?2)",
            params![owner, item],
        )? != 1
            || !consume_inventory_item(&tx, owner, item, db_id)?
        {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn gathering_cooldowns(&self, owner: i32) -> Result<Vec<(i32, i64)>> {
        let mut query = self.connection.prepare_cached(
            "SELECT node_id,ready_at FROM character_gathering WHERE character_id=?1 ORDER BY node_id",
        )?;
        query
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Claim a gathering node and grant its reward in the same transaction.
    /// The caller supplies authoritative server time and a catalog-defined delay.
    pub fn harvest(
        &mut self,
        owner: i32,
        node: i32,
        item: u32,
        quantity: u32,
        now_ms: i64,
        respawn_ms: i64,
    ) -> Result<bool> {
        let Some(ready) = now_ms.checked_add(respawn_ms).filter(|_| respawn_ms > 0) else {
            return Ok(false);
        };
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "INSERT INTO character_gathering (character_id,node_id,ready_at) VALUES (?1,?2,?3)
             ON CONFLICT(character_id,node_id) DO UPDATE SET ready_at=?3 WHERE ready_at<=?4",
            params![owner, node, ready, now_ms],
        )? != 1
            || !add_item(&tx, owner, item, quantity)?
        {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tera_protocol::packets::C_CREATE_USER;

    fn store() -> Store {
        let db = Store::open(Path::new(":memory:")).unwrap();
        for (account, name) in [("one", "Alice"), ("two", "Boris")] {
            assert!(
                db.create(
                    account,
                    &C_CREATE_USER {
                        Name: name.into(),
                        ..Default::default()
                    },
                )
                .unwrap()
            );
        }
        db
    }

    #[test]
    fn achievement_rewards_are_stored_with_completion_and_mailed_when_the_bag_is_full() {
        let mut db = store();
        let stock: Vec<_> = (0..Container::Inventory.capacity())
            .map(|slot| (100 + slot, 1))
            .collect();
        db.exchange(1, &stock, 0).unwrap().unwrap();
        let money = db.money(1).unwrap();
        // The money fits the purse; both items go to parcels instead of being lost.
        assert_eq!(
            db.accomplish_achievement_with_rewards(1, 19, 100, &[(99, 2), (98, 1)], 40)
                .unwrap(),
            Some(true)
        );
        assert_eq!(db.money(1).unwrap(), money + 40);
        let mut parcels: Vec<_> = db
            .list_parcels(1)
            .unwrap()
            .into_iter()
            .map(|parcel| (parcel.item_id, parcel.item_amount, parcel.money))
            .collect();
        parcels.sort_unstable();
        assert_eq!(parcels, [(98, 1, 0), (99, 2, 0)]);
        // A second evaluation neither completes it again nor pays twice.
        assert_eq!(
            db.accomplish_achievement_with_rewards(1, 19, 200, &[(99, 2)], 40)
                .unwrap(),
            None
        );
        assert_eq!(db.money(1).unwrap(), money + 40);
        assert_eq!(db.list_parcels(1).unwrap().len(), 2);
        assert_eq!(db.accomplished_achievements(1).unwrap(), [(19, 100)]);
    }

    #[test]
    fn parcel_claim_rolls_back_until_space_is_available_and_pays_once() {
        let mut db = store();
        let stock: Vec<_> = (0..Container::Inventory.capacity())
            .map(|slot| (100 + slot, 1))
            .collect();
        db.exchange(1, &stock, 0).unwrap().unwrap();
        let id = db
            .create_parcel(1, "GM", "Gift", "Attached", 25, 99, 2)
            .unwrap();
        let balance = db.money(1).unwrap();
        assert!(!db.claim_parcel(2, id).unwrap());
        assert!(!db.claim_parcel(1, id).unwrap());
        let parcel = db.get_parcel(1, id).unwrap().unwrap();
        assert_eq!(
            (
                parcel.money,
                parcel.item_id,
                parcel.item_amount,
                parcel.claimed
            ),
            (25, 99, 2, false)
        );
        assert_eq!(db.money(1).unwrap(), balance);
        db.exchange(1, &[(100, -1)], 0).unwrap().unwrap();
        assert!(db.claim_parcel(1, id).unwrap());
        assert!(!db.claim_parcel(1, id).unwrap());
        assert_eq!(db.money(1).unwrap(), balance + 25);
        assert!(db.list_parcels(1).unwrap()[0].claimed);
        assert_eq!(
            db.items(1, Container::Inventory)
                .unwrap()
                .iter()
                .find(|i| i.template == 99)
                .unwrap()
                .amount,
            2
        );
    }

    #[test]
    fn exchange_and_sale_rollback_and_isolate_owners() {
        let mut db = store();
        assert_eq!(db.exchange(1, &[(10, 3)], -100).unwrap(), Some(99900));
        assert_eq!(db.exchange(1, &[(10, -4)], 100).unwrap(), None);
        assert_eq!(db.money(1).unwrap(), 99900);
        assert_eq!(db.exchange(1, &[(20, 1)], -100000).unwrap(), None);
        let items = db.items(1, Container::Inventory).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].amount, 3);
        let id = items[0].db_id;
        assert_eq!(db.sell_inventory(2, id, 10, 1, 50).unwrap(), None);
        assert_eq!(db.sell_inventory(1, id, 20, 1, 50).unwrap(), None);
        assert_eq!(db.sell_inventory(1, id, 10, 1, 50).unwrap(), Some(99950));
        assert_eq!(db.item(1, id).unwrap().unwrap().amount, 2);
    }

    #[test]
    fn storefront_rolls_back_if_purchases_cannot_fit_after_sales() {
        let mut db = store();
        let stock: Vec<_> = (0..Container::Inventory.capacity())
            .map(|slot| (100 + slot, 2))
            .collect();
        db.exchange(1, &stock, 0).unwrap().unwrap();
        let item = db.items(1, Container::Inventory).unwrap().pop().unwrap();
        let mut sale = SaleStack {
            db_id: item.db_id,
            slot: item.position.slot,
            item: item.template,
            amount: 1,
        };
        assert!(
            !db.commit_storefront(1, &[(900, 1)], std::slice::from_ref(&sale), -100)
                .unwrap()
        );
        assert_eq!(db.money(1).unwrap(), 100_000);
        assert_eq!(db.item(1, item.db_id).unwrap().unwrap().amount, 2);

        sale.amount = 2;
        assert!(db.commit_storefront(1, &[(900, 1)], &[sale], -50).unwrap());
        let inventory = db.items(1, Container::Inventory).unwrap();
        assert_eq!(inventory.len() as u32, Container::Inventory.capacity());
        let purchase = inventory.last().unwrap();
        assert_eq!(
            (purchase.position.slot, purchase.template),
            (item.position.slot, 900)
        );
        assert_eq!(db.money(1).unwrap(), 99_950);
    }

    #[test]
    fn enchantment_rejects_stale_items_and_rolls_back_materials_and_gold() {
        let mut db = store();
        assert!(db.exchange(1, &[(10, 1), (20, 2)], 0).unwrap().is_some());
        let id = db.items(1, Container::Inventory).unwrap()[0].db_id;
        assert_eq!(
            db.upgrade_inventory(2, id, 0, 3, Some((20, 1)), 100)
                .unwrap(),
            None
        );
        assert_eq!(
            db.upgrade_inventory(1, id, 0, 3, Some((20, 3)), 100)
                .unwrap(),
            None
        );
        assert_eq!(db.money(1).unwrap(), 100000);
        assert_eq!(db.items(1, Container::Inventory).unwrap()[1].amount, 2);
        assert_eq!(
            db.upgrade_inventory(1, id, 0, 3, Some((20, 1)), 100)
                .unwrap(),
            Some(99900)
        );
        assert_eq!(db.item(1, id).unwrap().unwrap().enchant, 1);
        assert_eq!(db.upgrade_inventory(1, id, 0, 3, None, 100).unwrap(), None);
        assert_eq!(db.upgrade_inventory(1, id, 1, 1, None, 100).unwrap(), None);
        assert_eq!(db.money(1).unwrap(), 99900);
    }

    #[test]
    fn companion_registration_and_gathering_are_atomic() {
        let mut db = store();
        assert!(!db.register_companion(1, 100, None).unwrap());
        assert!(db.companions(1).unwrap().is_empty());
        assert!(db.exchange(1, &[(100, 2)], 0).unwrap().is_some());
        assert!(db.register_companion(1, 100, None).unwrap());
        assert!(!db.register_companion(1, 100, None).unwrap());
        assert_eq!(db.companions(1).unwrap(), [100]);
        assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
        assert!(!db.harvest(1, 5, 200, 0, 1000, 100).unwrap());
        assert!(db.gathering_cooldowns(1).unwrap().is_empty());
        assert!(db.harvest(1, 5, 200, 2, 1000, 100).unwrap());
        assert!(!db.harvest(1, 5, 200, 2, 1099, 100).unwrap());
        assert!(db.harvest(2, 5, 200, 2, 1099, 100).unwrap());
        assert!(db.harvest(1, 5, 200, 2, 1100, 100).unwrap());
        assert_eq!(db.gathering_cooldowns(1).unwrap(), [(5, 1200)]);
        assert_eq!(db.gathering_cooldowns(2).unwrap(), [(5, 1199)]);
    }
}
