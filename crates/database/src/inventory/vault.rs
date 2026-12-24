// SPDX-License-Identifier: AGPL-3.0-only
//! Personal storage uses the same character ownership as inventory stacks.

use super::{Container, Store, changes};
use rusqlite::{Result, TransactionBehavior, params};

impl Store {
    /// Deletes every bank item and the bank's money (`clearware`); returns the items removed.
    pub fn clear_vault(&mut self, owner: i32) -> Result<usize> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = tx.execute(
            "DELETE FROM inventory_items WHERE character_id=?1 AND container=100",
            [owner],
        )?;
        tx.execute(
            "UPDATE character_vaults SET money=0 WHERE character_id=?1",
            [owner],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    pub fn vault_money(&self, owner: i32) -> Result<i64> {
        self.connection.query_row(
            "SELECT COALESCE((SELECT money FROM character_vaults WHERE character_id=?1),0)",
            [owner],
            |row| row.get(0),
        )
    }

    /// Positive deltas deposit into the vault, negative deltas withdraw from it.
    pub fn transfer_vault_money(&mut self, owner: i32, delta: i64) -> Result<bool> {
        let Some(wallet_delta) = delta.checked_neg().filter(|&value| value != 0) else {
            return Ok(false);
        };
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if changes::change_balance(&tx, owner, wallet_delta)?.is_none() {
            return Ok(false);
        }
        tx.execute(
            "INSERT OR IGNORE INTO character_vaults (character_id) VALUES (?1)",
            [owner],
        )?;
        if tx.execute(
            "UPDATE character_vaults SET money=money+?2 WHERE character_id=?1 AND money BETWEEN ?3 AND ?4",
            params![owner, delta, wallet_delta.max(0), i64::MAX - delta.max(0)],
        )? != 1 {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// Compact the visible page without merging stacks or changing instance IDs.
    pub fn sort_vault(&mut self, owner: i32) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids = {
            let mut query = tx.prepare_cached(
                "SELECT db_id FROM inventory_items WHERE character_id=?1 AND container=?2
                 AND slot>=0 AND slot<?3 ORDER BY item_id, enchant DESC, soulbound, db_id",
            )?;
            query
                .query_map(
                    params![
                        owner,
                        Container::Vault as u32,
                        Container::Vault.destination_capacity()
                    ],
                    |row| row.get::<_, i64>(0),
                )?
                .collect::<Result<Vec<_>>>()?
        };
        for (slot, id) in ids.into_iter().enumerate() {
            tx.execute("UPDATE inventory_items SET slot=?1 WHERE db_id=?2 AND character_id=?3 AND container=?4 AND slot<>?1",
                params![slot, id, owner, Container::Vault as u32])?;
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ItemSlot, MoveItem};
    use std::path::Path;
    use tera_protocol::packets::C_CREATE_USER;

    fn store() -> Store {
        let db = Store::open(Path::new(":memory:")).unwrap();
        db.create(
            "one",
            &C_CREATE_USER {
                Name: "Alice".into(),
                ..Default::default()
            },
        )
        .unwrap();
        db
    }

    #[test]
    fn vault_rejects_overflow_and_rolls_back_both_balances() {
        let mut db = store();
        for delta in [i64::MIN, 0, -1, 100001] {
            assert!(!db.transfer_vault_money(1, delta).unwrap());
        }
        assert_eq!(db.money(1).unwrap(), 100000);
        assert!(db.transfer_vault_money(1, 100000).unwrap());
        db.connection
            .execute("UPDATE characters SET money=?1", [i64::MAX])
            .unwrap();
        assert!(!db.transfer_vault_money(1, -1).unwrap());
        assert_eq!(db.vault_money(1).unwrap(), 100000);
        db.connection
            .execute("UPDATE character_vaults SET money=?1", [i64::MAX])
            .unwrap();
        assert!(!db.transfer_vault_money(1, 1).unwrap());
        assert_eq!(db.money(1).unwrap(), i64::MAX);
        assert_eq!(db.vault_money(1).unwrap(), i64::MAX);
    }

    #[test]
    fn vault_rejects_incompatible_or_overflowing_partial_merges() {
        let mut db = store();
        db.exchange(1, &[(800, 8)], 0).unwrap().unwrap();
        db.connection
            .execute(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
            VALUES (1,800,100,5,?1),(1,500,100,1,1),(1,800,100,2,1)",
                [i32::MAX],
            )
            .unwrap();
        for slot in [5, 1] {
            let movement = MoveItem {
                from: ItemSlot {
                    container: Container::Inventory,
                    slot: 0,
                },
                to: Container::Vault,
                destination: Some(slot),
                swap: true,
                expected_id: None,
            };
            assert_eq!(
                db.move_quantity(1, movement, 3, 800).unwrap(),
                crate::MoveOutcome::Rejected
            );
        }
        assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 8);
        let before = db.items(1, Container::Vault).unwrap();
        db.sort_vault(1).unwrap();
        db.sort_vault(1).unwrap();
        let sorted = db.items(1, Container::Vault).unwrap();
        assert_eq!(
            sorted
                .iter()
                .map(|item| (item.db_id, item.amount, item.position.slot))
                .collect::<Vec<_>>(),
            vec![
                (before[0].db_id, 1, 0),
                (before[2].db_id, i32::MAX as u32, 1),
                (before[1].db_id, 1, 2)
            ]
        );
    }

    #[test]
    fn deposits_and_withdrawals_join_the_stacks_that_lie_there() {
        let mut db = store();
        let sql = |db: &Store, rows: &str| {
            let sql =
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount,soulbound)";
            db.connection
                .execute(&format!("{sql} VALUES {rows}"), [])
                .unwrap();
        };
        // In the bank: something else in the first slot, and the same free and bound.
        sql(&db, "(1,500,100,0,1,0),(1,800,100,3,5,0),(1,800,100,4,7,1)");
        sql(&db, "(1,800,0,0,8,0),(1,800,0,1,6,1)");
        let go = |db: &mut Store, from, slot, to, destination, amount| {
            let movement = MoveItem {
                from: ItemSlot {
                    container: from,
                    slot,
                },
                to,
                destination,
                swap: true,
                expected_id: None,
            };
            db.move_quantity(1, movement, amount, 800).unwrap()
        };
        let held = |db: &Store, container| {
            let items = db.items(1, container).unwrap().into_iter();
            let items = items.filter(|item| item.template == 800);
            items
                .map(|item| (item.position.slot, item.amount, item.soulbound))
                .collect::<Vec<_>>()
        };
        let (bag, bank) = (Container::Inventory, Container::Vault);
        // The client names the first slot for a click.
        for (slot, amount) in [(0, 3), (0, 5), (1, 6)] {
            let moved = go(&mut db, bag, slot, bank, Some(0), amount);
            assert!(matches!(moved, crate::MoveOutcome::Moved(_)));
        }
        assert_eq!(held(&db, bank), [(3, 13, false), (4, 13, true)]);
        assert!(held(&db, bag).is_empty());
        // Back again in two parts: one stack of each kind.
        for (slot, amount) in [(3, 4), (4, 1), (3, 5), (4, 2)] {
            let moved = go(&mut db, bank, slot, bag, None, amount);
            assert!(matches!(moved, crate::MoveOutcome::Moved(_)));
        }
        assert_eq!(held(&db, bag), [(0, 9, false), (1, 3, true)]);
        assert_eq!(held(&db, bank), [(3, 4, false), (4, 10, true)]);
        // A slot that is named gets the goods.
        go(&mut db, bag, 0, bank, Some(9), 2);
        assert_eq!(held(&db, bank)[2], (9, 2, false));
    }

    #[test]
    fn goods_with_an_end_never_borrow_the_time_of_others() {
        let mut db = store();
        let sql = "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (70,1,800,100,0,5),(71,1,800,0,0,5)";
        db.connection.execute(sql, []).unwrap();
        let end = db.clock().now() + 1_000;
        crate::inventory::lifetimes::set_end(&db.connection, 70, Some(end)).unwrap();
        crate::inventory::lifetimes::set_end(&db.connection, 71, Some(end + 5_000)).unwrap();
        let movement = MoveItem {
            from: ItemSlot {
                container: Container::Vault,
                slot: 0,
            },
            to: Container::Inventory,
            destination: None,
            swap: true,
            expected_id: None,
        };
        db.move_quantity(1, movement, 5, 800).unwrap();
        let bag = db.items(1, Container::Inventory).unwrap();
        let ends: Vec<_> = bag.iter().map(|item| (item.amount, item.ends_at)).collect();
        assert_eq!(ends, [(5, Some(end + 5_000)), (5, Some(end))]);
    }
}
