// SPDX-License-Identifier: AGPL-3.0-only

//! Fusing items into another one: the cube or refiner and the materials go, and the result comes,
//! in one transaction.
use rusqlite::{Result, TransactionBehavior};

use super::{
    Combined, Container, Item,
    boxes::{Goods, fits_each, put},
    changes, read_item,
};
use crate::Store;

/// What goes for `good`, an item and its amount.
pub struct Fusing<'a> {
    /// The cube or refiner, as item and instance. One of it goes.
    pub tool: (u32, i64),
    /// Stacks as they were read, and how much of each goes.
    pub stacks: &'a [(Item, u32)],
    /// Items that go from any stack, with their amounts.
    pub kinds: &'a [(u32, u32)],
    pub good: (u32, u32),
    /// All that may come, each at its most.
    pub outcomes: &'a [Goods],
}

impl Store {
    /// Nothing changes unless it is [`Combined::Done`]. There has to be room for each of the
    /// outcomes: a refusal must not tell what was drawn.
    pub fn fuse(&mut self, owner: i32, work: &Fusing<'_>) -> Result<Combined> {
        let mut tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (stack, amount) in work.stacks {
            let fits = stack.position.container == Container::Inventory
                && stack.state.crystals.is_empty()
                && (1..=stack.amount).contains(amount)
                && read_item(&tx, owner, stack.db_id)?.as_ref() == Some(stack);
            if !fits || !changes::remove_stack(&tx, owner, stack.db_id, stack.amount, *amount)? {
                return Ok(Combined::Missing);
            }
        }
        let (tool, instance) = work.tool;
        if !changes::consume_inventory_item(&tx, owner, tool, Some(instance))? {
            return Ok(Combined::Missing);
        }
        for &(kind, amount) in work.kinds {
            if amount == 0 || !changes::remove_items(&tx, owner, kind, amount)? {
                return Ok(Combined::Missing);
            }
        }
        if !fits_each(&mut tx, owner, work.outcomes)?
            || !put(&tx, owner, &[work.good])?.0.is_empty()
        {
            return Ok(Combined::Full);
        }
        tx.commit()?;
        Ok(Combined::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE: u32 = 500;
    const RING: u32 = 501;
    const DUST: u32 = 502;
    const SCROLL: u32 = 600;

    /// Alice with two cubes, three rings that do not stack, and dust.
    fn alice() -> Store {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.limit_stacks(|item| if item == RING { 1 } else { 10 })
            .unwrap();
        let user = tera_protocol::packets::C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("alice", &user).unwrap());
        for (item, amount) in [(CUBE, 2), (RING, 1), (RING, 1), (RING, 1), (DUST, 7)] {
            db.grant_loot(1, item, amount, 0).unwrap().unwrap();
        }
        db
    }

    fn bag(db: &Store) -> Vec<Item> {
        db.items(1, Container::Inventory).unwrap()
    }

    fn of(db: &Store, kind: u32) -> Vec<(Item, u32)> {
        let held = bag(db).into_iter().filter(|held| held.template == kind);
        held.map(|held| (held, 1)).collect()
    }

    fn work<'a>(db: &Store, stacks: &'a [(Item, u32)], outcomes: &'a [Goods]) -> Fusing<'a> {
        Fusing {
            tool: (CUBE, of(db, CUBE)[0].0.db_id),
            stacks,
            kinds: &[(DUST, 5)],
            good: (SCROLL, 1),
            outcomes,
        }
    }

    #[test]
    fn a_fusion_happens_as_a_whole_or_not_at_all() {
        let mut db = alice();
        let rings = of(&db, RING);
        let done = work(&db, &rings, &[]);
        assert_eq!(db.fuse(1, &done).unwrap(), Combined::Done);
        let held = |db: &Store| -> Vec<_> {
            let bag = bag(db).into_iter();
            bag.map(|held| (held.template, held.amount)).collect()
        };
        assert_eq!(held(&db).len(), 3);
        assert!(
            [(CUBE, 1), (DUST, 2), (SCROLL, 1)]
                .iter()
                .all(|one| held(&db).contains(one))
        );
        // The rings are gone, so neither a repeated packet nor a second session gets a scroll.
        let before = bag(&db);
        assert_eq!(db.fuse(1, &done).unwrap(), Combined::Missing);
        // Too little dust: the ring that was taken first is back as well.
        db.grant_loot(1, RING, 1, 0).unwrap().unwrap();
        let ring = of(&db, RING);
        let short = work(&db, &ring, &[]);
        assert_eq!(db.fuse(1, &short).unwrap(), Combined::Missing);
        assert_eq!(bag(&db).len(), before.len() + 1);
    }

    #[test]
    fn a_stack_goes_only_as_it_was_read() {
        let mut db = alice();
        let mut rings = of(&db, RING);
        rings[1].0.enchant = 3;
        let changed = work(&db, &rings, &[]);
        assert_eq!(db.fuse(1, &changed).unwrap(), Combined::Missing);
        // The same ring twice.
        let mut rings = of(&db, RING);
        rings[1] = rings[0].clone();
        let twice = work(&db, &rings, &[]);
        assert_eq!(db.fuse(1, &twice).unwrap(), Combined::Missing);
        assert_eq!(of(&db, RING).len(), 3);
    }

    #[test]
    fn it_needs_room_for_all_that_may_come() {
        let mut db = alice();
        while db.grant_loot(1, RING, 1, 0).unwrap().is_some() {}
        let dust = of(&db, DUST);
        // One stack is used up and leaves one slot; ten rings need more.
        let outcomes = [vec![(SCROLL, 1)], vec![(RING, 10)]];
        let mut full = work(&db, &dust, &outcomes);
        full.kinds = &[(DUST, 6)];
        assert_eq!(db.fuse(1, &full).unwrap(), Combined::Full);
        assert_eq!(of(&db, DUST)[0].0.amount, 7);
        full.outcomes = &outcomes[..1];
        assert_eq!(db.fuse(1, &full).unwrap(), Combined::Done);
    }
}
