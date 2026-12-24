// SPDX-License-Identifier: AGPL-3.0-only
//! Combining items: the materials go and the result comes, in one transaction.
use super::{
    IN_BAG,
    boxes::put,
    changes::{WriteScope, consume_inventory_item, free_slots, remove_items, room_in_stacks},
    state::UNTOUCHED,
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

/// What comes out of combining several times at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Yield {
    pub times: u32,
    /// How often it worked.
    pub worked: u32,
    /// Whether it could have failed at all.
    pub may_fail: bool,
    /// Item and amount for each time it works, and for each time it does not.
    pub result: (u32, u32),
    pub failure: Option<(u32, u32)>,
}

impl Yield {
    /// Items and amounts; `None` beyond what can be counted.
    pub fn goods(&self) -> Option<Vec<(u32, u32)>> {
        let failed = self.times.checked_sub(self.worked)?;
        [(Some(self.result), self.worked), (self.failure, failed)]
            .into_iter()
            .filter_map(|(good, times)| good.filter(|_| times > 0).map(|good| (good, times)))
            .map(|((item, amount), times)| Some((item, amount.checked_mul(times)?)))
            .collect()
    }

    /// Whether the bag has room however often it works, from never to always.
    fn fits(&self, tx: &impl WriteScope, owner: i32) -> Result<bool> {
        let free = free_slots(tx, owner, usize::MAX)?.len() as u64;
        let (result, failure) = (self.result, self.failure.unwrap_or_default());
        let rooms = [
            room_in_stacks(tx, owner, result.0)?,
            room_in_stacks(tx, owner, failure.0)?,
        ];
        let slots = |(room, most): (u64, u32), copies: u64| {
            copies.saturating_sub(room).div_ceil(u64::from(most))
        };
        let least = if self.may_fail { 0 } else { self.times };
        Ok((least..=self.times).all(|worked| {
            let results = u64::from(worked) * u64::from(result.1);
            let left = u64::from(self.times - worked) * u64::from(failure.1);
            let needed = if result.0 == failure.0 {
                slots(rooms[0], results + left)
            } else {
                slots(rooms[0], results) + slots(rooms[1], left)
            };
            needed <= free
        }))
    }
}

impl Store {
    /// Takes one of `tool`, as item and instance, if there is one, and the `materials` out of the
    /// bag and puts the goods of `made` into it. Gear that is enchanted or etched or has crystals
    /// or options is no material. There has to be room however the draws went: a refusal must not
    /// tell what was drawn, or players would try until they like it. Anything but
    /// [`Combined::Done`] changes nothing.
    pub fn combine(
        &mut self,
        owner: i32,
        tool: Option<(u32, i64)>,
        materials: &[(u32, u32)],
        made: &Yield,
    ) -> Result<Combined> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some((item, instance)) = tool
            && !consume_inventory_item(&tx, owner, item, Some(instance))?
        {
            return Ok(Combined::Missing);
        }
        for &(item, amount) in materials {
            let untouched: u32 = tx.query_row(
                &format!(
                    "SELECT COALESCE(SUM(amount),0) FROM inventory_items
                     WHERE character_id=?1 AND item_id=?2 AND {IN_BAG} AND {UNTOUCHED}"
                ),
                params![owner, item],
                |row| row.get(0),
            )?;
            // The others would go last, so with enough of these none does.
            if untouched < amount || !remove_items(&tx, owner, item, amount)? {
                return Ok(Combined::Missing);
            }
        }
        let goods = if made.fits(&tx, owner)? {
            made.goods()
        } else {
            None
        };
        let Some(goods) = goods else {
            return Ok(Combined::Full);
        };
        if !put(&tx, owner, &goods)?.0.is_empty() {
            return Ok(Combined::Full);
        }
        tx.commit()?;
        Ok(Combined::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Container, Item};
    use tera_protocol::packets::C_CREATE_USER;

    const TOOL: u32 = 500;
    const SHARD: u32 = 501;
    const RESULT: u32 = 600;
    const SCRAP: u32 = 601;
    const GEAR: u32 = 602;

    /// Alice with an empty bag. Results and gear do not stack.
    fn alice() -> Store {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.limit_stacks(|item| if matches!(item, RESULT | GEAR) { 1 } else { 10 })
            .unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("alice", &user).unwrap());
        db
    }

    #[test]
    fn everything_changes_together_or_not_at_all() {
        let mut db = alice();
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
        let once = Yield {
            times: 1,
            worked: 1,
            may_fail: true,
            result: (RESULT, 1),
            failure: Some((SCRAP, 2)),
        };
        let mut combine = |tool, shards, made: &Yield| {
            let done = db.combine(1, tool, &[(SHARD, shards)], made);
            (done.unwrap(), bag(&db))
        };
        let tool = Some((TOOL, tool));
        let other = Some((TOOL, 9_999));
        for (tool, shards) in [(tool, 26), (other, 1)] {
            let missing = (Combined::Missing, before.clone());
            assert_eq!(combine(tool, shards, &once), missing);
        }
        // What a failure leaves would not fit, whatever was drawn; nor does what nobody can count.
        let (scrap, many) = (Some((SCRAP, 5_000)), Some((SCRAP, u32::MAX)));
        for (times, worked, failure) in [(1, 1, scrap), (3, 0, many), (u32::MAX, u32::MAX, scrap)] {
            let made = Yield {
                times,
                worked,
                failure,
                ..once
            };
            assert_eq!(combine(tool, 20, &made), (Combined::Full, before.clone()));
        }
        let (done, after) = combine(tool, 20, &once);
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
        let scrap = Yield {
            may_fail: false,
            result: (SCRAP, 1),
            failure: None,
            ..once
        };
        assert_eq!(combine(None, 5, &scrap).0, Combined::Done);
        assert_eq!(combine(None, 5, &scrap).0, Combined::Missing);
    }

    #[test]
    fn gear_that_was_worked_on_is_no_material() {
        let scrap = Yield {
            times: 1,
            worked: 1,
            may_fail: false,
            result: (SCRAP, 1),
            failure: None,
        };
        for work in [
            "UPDATE inventory_items SET enchant=1 WHERE db_id=?1",
            "INSERT INTO item_crystals(instance,socket,item_id,bound) VALUES (?1,0,9,0)",
            "INSERT INTO item_options(instance,set_index,line,passivity) VALUES (?1,0,0,5)",
            "INSERT INTO item_etchings(instance,item_id,ends_at) VALUES (?1,9,NULL)",
        ] {
            let mut db = alice();
            for _ in 0..3 {
                db.grant_loot(1, RESULT, 1, 0).unwrap().unwrap();
            }
            let bag = db.items(1, Container::Inventory).unwrap();
            // The first is worked on, the second has only not been identified.
            db.connection.execute(work, [bag[0].db_id]).unwrap();
            let unknown = "INSERT INTO item_traits(instance,unidentified) VALUES (?1,2)";
            db.connection.execute(unknown, [bag[1].db_id]).unwrap();
            let bag = db.items(1, Container::Inventory).unwrap();
            let untouched = bag.iter().map(Item::is_untouched);
            assert_eq!(Vec::from_iter(untouched), [false, true, true], "{work}");
            let three = db.combine(1, None, &[(RESULT, 3)], &scrap).unwrap();
            assert_eq!(three, Combined::Missing, "{work}");
            let two = db.combine(1, None, &[(RESULT, 2)], &scrap).unwrap();
            assert_eq!(two, Combined::Done, "{work}");
            assert!(db.item(1, bag[0].db_id).unwrap().is_some(), "{work}");
        }
    }

    /// Ten times, with a slot for each: that is enough, as each time leaves one thing or the other.
    #[test]
    fn there_has_to_be_room_for_every_split_and_no_more() {
        let mut db = alice();
        db.grant_loot(1, SHARD, 10, 0).unwrap().unwrap();
        let slots = db.container_slots(1, Container::Inventory).unwrap();
        let fill = |db: &Store, free: u32| {
            db.connection
                .execute("DELETE FROM inventory_items WHERE item_id=900", [])
                .unwrap();
            for slot in 1 + free..slots {
                let row = params![slot];
                let sql = "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                           VALUES (1,900,0,?1,1)";
                db.connection.execute(sql, row).unwrap();
            }
        };
        let ten = |worked, failure| Yield {
            times: 10,
            worked,
            may_fail: true,
            result: (RESULT, 1),
            failure: Some(failure),
        };
        // Neither stacks; the shards leave their slot. How many worked must not matter.
        for worked in [0, 4, 10] {
            fill(&db, 8);
            let made = ten(worked, (GEAR, 1));
            let full = db.combine(1, None, &[(SHARD, 10)], &made).unwrap();
            assert_eq!(full, Combined::Full, "{worked}");
        }
        // Scrap stacks to ten. One failure and nine results need ten slots, two each time still
        // no more.
        for (free, outcome) in [(8, Combined::Full), (9, Combined::Done)] {
            fill(&db, free);
            let done = db.combine(1, None, &[(SHARD, 10)], &ten(7, (SCRAP, 2)));
            assert_eq!(done.unwrap(), outcome, "{free}");
        }
        let held = |item| db.amount_in_bag(1, item).unwrap();
        assert_eq!([held(RESULT), held(SCRAP), held(SHARD)], [7, 6, 0]);
    }
}
