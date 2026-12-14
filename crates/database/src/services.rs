// SPDX-License-Identifier: AGPL-3.0-only
//! Transactional SQLite persistence for gameplay services: merchant settlements, enchanting,
//! gathering, companions, crests, parcels, and item recovery.

use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

use crate::{
    Store,
    inventory::changes::{
        add_item, apply_delta, change_balance, consume_inventory_item, remove_items, remove_sale,
    },
    quest_progress::CharacterProgression,
};

pub struct SaleStack {
    pub db_id: i64,
    pub slot: u32,
    pub item: u32,
    pub amount: u32,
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
            if !apply_delta(&tx, owner, item, amount)? {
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
    use crate::Container;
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
    fn rejected_reward_rolls_back_only_its_own_stack_changes() {
        use crate::{QuestEffects, QuestItemChange, QuestStart, QuestTransition};
        let mut db = store();
        for id in 1..=3 {
            db.accept_quest(
                1,
                QuestStart {
                    id,
                    step: 1,
                    target_count: 1,
                },
            )
            .unwrap();
        }
        let change = |item, amount| QuestItemChange {
            item,
            amount,
            mode: crate::QuestItemMode::Exact,
        };
        let next = |items| QuestTransition {
            next_step: 2,
            next_target_count: 1,
            effects: QuestEffects {
                items,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut event = db.quest_event();
        event
            .advance_quest(1, 1, 1, &next(vec![change(10, 2)]))
            .unwrap()
            .unwrap();
        // The second quest grants something before finding it lacks an ingredient.
        let rejected = next(vec![change(11, 1), change(10, -3)]);
        assert!(event.advance_quest(1, 2, 1, &rejected).unwrap().is_none());
        event
            .advance_quest(1, 3, 1, &next(vec![change(10, -1)]))
            .unwrap()
            .unwrap();
        event.commit().unwrap();
        let items = db.items(1, Container::Inventory).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].template, items[0].amount), (10, 1));
        let journal = db.quest_journal(1).unwrap();
        assert_eq!(journal.len(), 3);
        for row in journal {
            assert_eq!(row.step, if row.id == 2 { 1 } else { 2 });
        }
    }

    #[test]
    fn discard_rejects_stale_quantities_without_losing_the_stack() {
        let mut db = store();
        db.exchange(1, &[(10, 4)], 0).unwrap().unwrap();
        for amount in [0, 5, u32::MAX] {
            assert!(!db.remove_inventory_amount(1, 0, amount).unwrap());
        }
        assert!(!db.remove_inventory_amount(2, 0, 1).unwrap());
        assert!(db.remove_inventory_amount(1, 0, 3).unwrap());
        assert!(!db.remove_inventory_amount(1, 0, 3).unwrap());
        assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
        assert!(db.remove_inventory_amount(1, 0, 1).unwrap());
        assert!(db.items(1, Container::Inventory).unwrap().is_empty());
    }

    #[test]
    fn recovery_counts_stored_items_but_consumption_only_uses_the_bag() {
        use crate::{MoveItem, QuestRecovery, QuestStart};
        let mut db = store();
        db.accept_quest(
            1,
            QuestStart {
                id: 7,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
        db.exchange(1, &[(42, 2)], 0).unwrap().unwrap();
        db.exchange(2, &[(42, 8)], 0).unwrap().unwrap();
        let item = db.items(1, Container::Inventory).unwrap().pop().unwrap();
        db.move_item(
            1,
            MoveItem {
                from: item.position,
                to: Container::Vault,
                destination: Some(0),
                swap: false,
                expected_id: Some(item.db_id),
            },
        )
        .unwrap()
        .unwrap();
        let recovery = [QuestRecovery {
            quest: 7,
            step: 1,
            item: 42,
            amount: 3,
        }];
        assert!(db.restore_quest_items(1, &recovery).unwrap());
        assert!(!db.restore_quest_items(1, &recovery).unwrap());
        assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
        assert!(db.exchange(1, &[(42, -2)], 100).unwrap().is_none());
        assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 1);
        assert_eq!(db.items(1, Container::Vault).unwrap()[0].amount, 2);
        assert_eq!(db.money(1).unwrap(), 100000);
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
