// SPDX-License-Identifier: AGPL-3.0-only
//! Combining items: the materials go and the result comes, in one transaction.
use super::{
    boxes::{Goods, put},
    changes::{consume_inventory_item, remove_items},
    state::NO_CRYSTALS,
};
use crate::Store;
use rusqlite::{Result, TransactionBehavior, params};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combined {
    /// The bag lacks a material or the item that starts it.
    Missing,
    /// Something that may come out finds no room.
    Full,
    Done,
}

impl Store {
    /// Takes one of `tool`, as item and instance, if there is one, and the `materials` out of the
    /// bag and puts `goods` into it. Enchanted gear and gear with crystals is no material. Each of `outcomes` has to fit: a refusal must not tell what
    /// was drawn, or players would try until they like it. Anything but [`Combined::Done`]
    /// changes nothing.
    pub fn combine(
        &mut self,
        owner: i32,
        tool: Option<(u32, i64)>,
        materials: &[(u32, u32)],
        goods: &[(u32, u32)],
        outcomes: &[Goods],
    ) -> Result<Combined> {
        let mut tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some((item, instance)) = tool
            && !consume_inventory_item(&tx, owner, item, Some(instance))?
        {
            return Ok(Combined::Missing);
        }
        for &(item, amount) in materials {
            let plain: u32 = tx.query_row(
                &format!(
                    "SELECT COALESCE(SUM(amount),0) FROM inventory_items
                     WHERE character_id=?1 AND item_id=?2 AND container=0 AND enchant=0
                       AND {NO_CRYSTALS}"
                ),
                params![owner, item],
                |row| row.get(0),
            )?;
            // Enchanted copies would go last, so with enough others none does.
            if plain < amount || !remove_items(&tx, owner, item, amount)? {
                return Ok(Combined::Missing);
            }
        }
        for outcome in outcomes {
            // It rolls back when it is dropped.
            let trial = tx.savepoint()?;
            if !put(&trial, owner, outcome)?.0.is_empty() {
                return Ok(Combined::Full);
            }
        }
        if !put(&tx, owner, goods)?.0.is_empty() {
            return Ok(Combined::Full);
        }
        tx.commit()?;
        Ok(Combined::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Container;
    use tera_protocol::packets::C_CREATE_USER;

    const TOOL: u32 = 500;
    const SHARD: u32 = 501;
    const RESULT: u32 = 600;
    const SCRAP: u32 = 601;

    #[test]
    fn everything_changes_together_or_not_at_all() {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.limit_stacks(|item| if item == RESULT { 1 } else { 10 })
            .unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("alice", &user).unwrap());
        for (item, amount) in [(TOOL, 2), (SHARD, 10), (SHARD, 10), (SHARD, 5)] {
            db.grant_loot(1, item, amount, 0).unwrap().unwrap();
        }
        let bag = |db: &Store| -> Vec<(u32, u32)> {
            let items = db.items(1, Container::Inventory).unwrap();
            items
                .iter()
                .map(|item| (item.template, item.amount))
                .collect()
        };
        let tool = db.items(1, Container::Inventory).unwrap()[0].db_id;
        let before = bag(&db);
        let mut combine = |tool, shards, goods: &[(u32, u32)], outcomes: &[Goods]| {
            let done = db.combine(1, tool, &[(SHARD, shards)], goods, outcomes);
            (done.unwrap(), bag(&db))
        };
        let good = [(RESULT, 1)];
        let tool = Some((TOOL, tool));
        assert_eq!(
            combine(tool, 26, &good, &[]),
            (Combined::Missing, before.clone())
        );
        let other = Some((TOOL, 9_999));
        assert_eq!(
            combine(other, 1, &good, &[]),
            (Combined::Missing, before.clone())
        );
        // The other outcome would not fit, whatever was drawn.
        let outcomes = [good.to_vec(), vec![(RESULT, 500)]];
        assert_eq!(
            combine(tool, 20, &good, &outcomes),
            (Combined::Full, before)
        );
        let outcomes = [good.to_vec(), vec![(SCRAP, 2)]];
        let (done, after) = combine(tool, 20, &good, &outcomes);
        let sum = |item| {
            after
                .iter()
                .filter(|held| held.0 == item)
                .map(|held| held.1)
                .sum::<u32>()
        };
        assert_eq!(done, Combined::Done);
        assert_eq!(
            [sum(TOOL), sum(SHARD), sum(RESULT), sum(SCRAP)],
            [1, 5, 1, 0]
        );
        // Fragments of one kind have no tool.
        assert_eq!(combine(None, 5, &[(SCRAP, 1)], &[]).0, Combined::Done);
        assert_eq!(combine(None, 5, &[(SCRAP, 1)], &[]).0, Combined::Missing);
        // Enchanted gear is never taken.
        db.grant_loot(1, RESULT, 1, 0).unwrap().unwrap();
        db.connection
            .execute(
                "UPDATE inventory_items SET enchant=1
                 WHERE db_id=(SELECT MAX(db_id) FROM inventory_items)",
                [],
            )
            .unwrap();
        let two = db.combine(1, None, &[(RESULT, 2)], &[(SCRAP, 1)], &[]);
        assert_eq!(two.unwrap(), Combined::Missing);
        let one = db.combine(1, None, &[(RESULT, 1)], &[(SCRAP, 1)], &[]);
        assert_eq!(one.unwrap(), Combined::Done);
        let left = db.items(1, Container::Inventory).unwrap();
        let left: Vec<_> = left.iter().filter(|item| item.template == RESULT).collect();
        assert_eq!((left.len(), left[0].enchant), (1, 1));
    }
}
