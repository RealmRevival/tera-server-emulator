// SPDX-License-Identifier: AGPL-3.0-only
//! Items that last for some time. The time starts when an item first reaches a bag and runs on
//! whether its owner plays or not. An item without a row in `item_ends` lasts for good, also one
//! of a kind that has a lifetime.
//!
//! What has ended is not deleted at once: it waits in [`Container::Ended`] with all that is on
//! it, in case the clock was wrong, and goes after the server has run for another 30 days.

use super::Container;
use crate::{
    Store,
    parcels::{return_crystals, return_items},
};
use rusqlite::{
    Connection, OptionalExtension, Result, Transaction, TransactionBehavior,
    functions::FunctionFlags, params,
};

/// SQL value of a row of `inventory_items`: when it ends, or NULL.
pub(crate) const ENDS_AT: &str = "(SELECT ends_at FROM item_ends WHERE instance=db_id)";

/// The containers from which an item is taken when it ends. One in the mail stays until it is
/// taken out.
const ENDING: &str = "container IN (0,14,100,101)";

/// An item with an end that a character has in a bag, in the bank or on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimedItem {
    pub db_id: i64,
    pub template: u32,
    /// The slot it is worn in.
    pub worn: Option<u32>,
    /// Unix seconds.
    pub ends_at: i64,
}

/// How long the server runs before what has ended is deleted.
pub const KEPT_S: i64 = 30 * 86_400;
/// The time that an item or a skill gets when it is given back after its end.
pub(crate) const GRACE_S: i64 = 7 * 86_400;

/// An item that has ended and is still kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeptItem {
    pub db_id: i64,
    pub template: u32,
    pub amount: u32,
    /// Unix seconds.
    pub ended_at: i64,
}

/// What [`Store::end_items`] took away.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndedItems {
    pub items: Vec<TimedItem>,
    /// Crystals were in some of them and went back by mail.
    pub mailed: bool,
}

impl Store {
    /// Sets how many seconds a new item lasts. Everything that adds items to a bag keeps to it;
    /// in a new store all last for good. An SQL function like [`Self::limit_stacks`].
    pub fn limit_lifetimes(
        &self,
        seconds: impl Fn(u32) -> Option<i64> + Send + 'static,
    ) -> Result<()> {
        self.connection.create_scalar_function(
            "item_lifetime",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
            move |context| Ok(seconds(context.get(0)?)),
        )
    }

    /// The items of `owner` with an end, the next to end first. Those in the mail are left out.
    pub fn timed_items(&self, owner: i32) -> Result<Vec<TimedItem>> {
        timed_items(&self.connection, owner, i64::MAX)
    }

    /// Takes the items of `owner` that have ended. The crystals in them go back by mail; those
    /// of a kind that `binds` stay bound to the gear they were in.
    pub fn end_items(&mut self, owner: i32, binds: impl Fn(u32) -> bool) -> Result<EndedItems> {
        let now = self.clock.now();
        // Nearly always there is nothing to do, and nothing to lock.
        if timed_items(&self.connection, owner, now)?.is_empty() {
            return Ok(EndedItems::default());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut ended = EndedItems {
            items: timed_items(&tx, owner, now)?,
            mailed: false,
        };
        for item in &ended.items {
            ended.mailed |= take_crystals(&tx, owner, item.db_id, item.template, &binds)?;
            tx.execute(
                "INSERT INTO ended_items(instance,owner,ran_at) VALUES (?1,?2,server_ran())",
                params![item.db_id, owner],
            )?;
            tx.execute(
                "UPDATE inventory_items SET character_id=0,container=?2,slot=0 WHERE db_id=?1",
                params![item.db_id, Container::Ended as u32],
            )?;
            // A gear set that names an item which is gone could not be put on any more.
            tx.execute(
                "DELETE FROM equipment_presets WHERE instance=?1",
                [item.db_id],
            )?;
        }
        tx.commit()?;
        Ok(ended)
    }

    /// The items of `owner` that have ended and are still kept, the last one first.
    pub fn ended_items(&self, owner: i32) -> Result<Vec<KeptItem>> {
        self.connection
            .prepare_cached(
                "SELECT i.db_id,i.item_id,i.amount,e.ends_at FROM ended_items k
                 JOIN inventory_items i ON i.db_id=k.instance
                 JOIN item_ends e ON e.instance=k.instance
                 WHERE k.owner=?1 ORDER BY e.ends_at DESC,i.db_id",
            )?
            .query_map([owner], |row| {
                Ok(KeptItem {
                    db_id: row.get(0)?,
                    template: row.get(1)?,
                    amount: row.get(2)?,
                    ended_at: row.get(3)?,
                })
            })?
            .collect()
    }

    /// Mails ended items back to `owner`: the instance `only`, or all of them. One whose end lies
    /// ahead again, because the clock was put right, keeps it; the others get a week. Returns how
    /// many went.
    pub fn return_ended_items(&mut self, owner: i32, only: Option<i64>) -> Result<usize> {
        let mut kept = self.ended_items(owner)?;
        kept.retain(|item| only.is_none_or(|id| id == item.db_id));
        let ids: Vec<i64> = kept.iter().map(|item| item.db_id).collect();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for id in &ids {
            tx.execute(
                "UPDATE item_ends SET ends_at=server_time()+?2
                 WHERE instance=?1 AND ends_at<=server_time()",
                params![id, GRACE_S],
            )?;
            tx.execute("DELETE FROM ended_items WHERE instance=?1", [id])?;
        }
        return_items(&tx, owner, &ids)?;
        tx.commit()?;
        Ok(ids.len())
    }

    /// Deletes what ended so long ago, by the time the server has run, that nobody will ask for
    /// it. At most `most` items at once.
    pub fn delete_ended(&mut self, most: u32) -> Result<()> {
        let tx = self.connection.transaction()?;
        // All that is tied to the items goes with them.
        tx.prepare_cached(
            "DELETE FROM inventory_items WHERE db_id IN (
                 SELECT instance FROM ended_items WHERE ran_at<=server_ran()-?1 LIMIT ?2)",
        )?
        .execute(params![KEPT_S, most])?;
        tx.prepare_cached("DELETE FROM ended_skills WHERE ran_at<=server_ran()-?1")?
            .execute([KEPT_S])?;
        tx.commit()
    }

    /// Uses up the item `spent` and adds the time it had left to `kept`; returns the new end, and
    /// whether crystals were in `spent` and went back by mail (`binds` as in
    /// [`Self::end_items`]). Both must be in a bag, not be stacks, and have time left.
    pub fn extend_item(
        &mut self,
        owner: i32,
        spent: i64,
        kept: i64,
        binds: impl Fn(u32) -> bool,
    ) -> Result<Option<(i64, bool)>> {
        if spent == kept {
            return Ok(None);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now: i64 = tx.query_row("SELECT server_time()", [], |row| row.get(0))?;
        let end = |id: i64| -> Result<Option<(i64, u32)>> {
            tx.query_row(
                "SELECT ends_at,item_id FROM inventory_items JOIN item_ends ON instance=db_id
                 WHERE db_id=?2 AND character_id=?1 AND container IN (0,101) AND amount=1
                   AND ends_at>?3",
                params![owner, id, now],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
        };
        let (Some((from, template)), Some((to, _))) = (end(spent)?, end(kept)?) else {
            return Ok(None);
        };
        let ends_at = to.saturating_add(from - now);
        let mailed = take_crystals(&tx, owner, spent, template, &binds)?;
        tx.execute("DELETE FROM inventory_items WHERE db_id=?1", [spent])?;
        set_end(&tx, kept, Some(ends_at))?;
        tx.commit()?;
        Ok(Some((ends_at, mailed)))
    }
}

/// Mails the crystals in `item`, which is of kind `template`, to `owner`. Returns whether there
/// were any.
fn take_crystals(
    tx: &Transaction<'_>,
    owner: i32,
    item: i64,
    template: u32,
    binds: &impl Fn(u32) -> bool,
) -> Result<bool> {
    let crystals = super::state::read(tx, item)?.crystals;
    if crystals.is_empty() {
        return Ok(false);
    }
    return_crystals(tx, owner, template, &crystals, binds)?;
    tx.execute("DELETE FROM item_crystals WHERE instance=?1", [item])?;
    Ok(true)
}

fn timed_items(connection: &Connection, owner: i32, until: i64) -> Result<Vec<TimedItem>> {
    connection
        .prepare_cached(&format!(
            "SELECT db_id,item_id,container,slot,ends_at
             FROM inventory_items JOIN item_ends ON instance=db_id
             WHERE character_id=?1 AND {ENDING} AND ends_at<=?2 ORDER BY ends_at,db_id"
        ))?
        .query_map(params![owner, until], |row| {
            let worn = row.get::<_, u32>(2)? == Container::Equipment as u32;
            let slot = row.get(3)?;
            Ok(TimedItem {
                db_id: row.get(0)?,
                template: row.get(1)?,
                worn: worn.then_some(slot),
                ends_at: row.get(4)?,
            })
        })?
        .collect()
}

/// When an item of kind `item` ends that is made now. `None` for good.
pub(crate) fn new_end(connection: &Connection, item: u32) -> Result<Option<i64>> {
    connection
        .prepare_cached("SELECT server_time()+item_lifetime(?1)")?
        .query_row([item], |row| row.get(0))
}

/// When the instance ends. `None` for good.
pub(crate) fn end_of(connection: &Connection, id: i64) -> Result<Option<i64>> {
    connection
        .prepare_cached("SELECT ends_at FROM item_ends WHERE instance=?1")?
        .query_row([id], |row| row.get(0))
        .optional()
}

/// Gives an instance its end, if it has one.
pub(crate) fn set_end(connection: &Connection, id: i64, ends_at: Option<i64>) -> Result<()> {
    if let Some(ends_at) = ends_at {
        connection
            .prepare_cached(
                "INSERT INTO item_ends(instance,ends_at) VALUES (?1,?2)
                 ON CONFLICT(instance) DO UPDATE SET ends_at=excluded.ends_at",
            )?
            .execute(params![id, ends_at])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Attachment, Crystal, Item, ItemSlot, ItemState, Letter, MailLimits, MoveItem, MoveOutcome,
        NewParcel, SendParcel, TakeParcel, TradeItem, TradeOffer, TradeOutcome,
    };
    use tera_protocol::packets::C_CREATE_USER;

    /// A costume that lasts 100 seconds and does not stack.
    const DRESS: u32 = 10;
    /// A potion that lasts 50 seconds.
    const POTION: u32 = 20;
    const RUNE: u32 = 30;
    const NIVEOT: u32 = 31;

    struct World {
        db: Store,
    }

    impl World {
        fn new() -> Self {
            let db = Store::open(std::path::Path::new(":memory:")).unwrap();
            for name in ["Alice", "Boris"] {
                let user = C_CREATE_USER {
                    Name: name.into(),
                    ..Default::default()
                };
                assert!(db.create(name, &user).unwrap());
            }
            db.clock().stop(1_000);
            db.limit_stacks(|item| if item == POTION { 10 } else { 1 })
                .unwrap();
            let world = Self { db };
            world.start_lifetimes();
            world
        }

        fn start_lifetimes(&self) {
            self.db
                .limit_lifetimes(|item| match item {
                    DRESS => Some(100),
                    POTION => Some(50),
                    _ => None,
                })
                .unwrap();
        }

        fn at(&self, time: i64) {
            self.db.clock().stop(time);
        }

        fn give(&mut self, owner: i32, item: u32, amount: u32) {
            self.db.grant_loot(owner, item, amount, 0).unwrap().unwrap();
        }

        fn items(&self, owner: i32, container: Container) -> Vec<Item> {
            self.db.items(owner, container).unwrap()
        }

        fn bag(&self, owner: i32) -> Vec<(u32, u32, Option<i64>)> {
            let items = self.items(owner, Container::Inventory);
            let row = |item: &Item| (item.template, item.amount, item.ends_at);
            items.iter().map(row).collect()
        }

        fn end(&mut self, owner: i32) -> Vec<u32> {
            let ended = self.db.end_items(owner, |item| item == NIVEOT).unwrap();
            ended.items.iter().map(|item| item.template).collect()
        }

        fn extend(&mut self, spent: i64, kept: i64) -> Option<(i64, bool)> {
            let binds = |item| item == NIVEOT;
            self.db.extend_item(1, spent, kept, binds).unwrap()
        }

        /// Puts a loose rune, a bound one and a bound niveot into the first item of Alice's bag.
        fn socket(&mut self) {
            let crystal = |socket, item, bound| Crystal {
                socket,
                item,
                bound,
            };
            let state = ItemState {
                crystals: vec![
                    crystal(0, RUNE, false),
                    crystal(1, RUNE, true),
                    crystal(3, NIVEOT, true),
                ],
                ..Default::default()
            };
            let id = self.items(1, Container::Inventory)[0].db_id;
            assert!(self.db.set_item_state(1, id, &state).unwrap());
        }

        /// Takes everything out of the only mail of Alice that has something in it.
        fn take_mail(&mut self) {
            let parcels = self.db.full_parcels(1, 10).unwrap();
            assert_eq!(parcels.len(), 1);
            let taken = self.db.claim_parcel(1, parcels[0]).unwrap();
            assert!(matches!(taken, TakeParcel::Taken { .. }));
        }

        /// Template, bound, and the kind of gear a crystal is bound to.
        fn traits(&self) -> Vec<(u32, bool, u32)> {
            let row = |item: &Item| (item.template, item.soulbound, item.state.traits.bound_to);
            self.items(1, Container::Inventory)
                .iter()
                .map(row)
                .collect()
        }

        fn go(&mut self, from: Container, to: Container, slots: (u32, u32), amount: u32) -> bool {
            let template = if amount > 0 { POTION } else { 0 };
            let movement = MoveItem {
                from: ItemSlot {
                    container: from,
                    slot: slots.0,
                },
                to,
                destination: Some(slots.1),
                swap: false,
                expected_id: None,
            };
            let moved = self.db.move_quantity(1, movement, amount, template);
            matches!(moved.unwrap(), MoveOutcome::Moved(_))
        }
    }

    #[test]
    fn items_end_wherever_they_lie_and_nothing_else_does() {
        use Container::{Equipment, Inventory, Vault};
        let mut world = World::new();
        for _ in 0..3 {
            world.give(1, DRESS, 1);
        }
        world.give(1, RUNE, 1);
        world.give(2, DRESS, 1);
        assert!(world.go(Inventory, Equipment, (0, 17), 0));
        assert!(world.go(Inventory, Vault, (1, 4), 0));
        // Made before the server knew lifetimes: it lasts for good.
        world.db.limit_lifetimes(|_| None).unwrap();
        world.give(1, DRESS, 1);
        world.start_lifetimes();

        world.at(1_099);
        assert!(world.end(1).is_empty());
        let timed = world.db.timed_items(1).unwrap();
        assert_eq!(timed.len(), 3);
        assert_eq!((timed[0].worn, timed[0].ends_at), (Some(17), 1_100));
        world.at(1_100);
        assert_eq!(world.end(1), [DRESS; 3]);
        assert!(world.end(1).is_empty());
        let mut left = world.bag(1);
        left.sort_unstable();
        assert_eq!(left, [(DRESS, 1, None), (RUNE, 1, None)]);
        assert!(world.items(1, Equipment).is_empty() && world.items(1, Vault).is_empty());
        assert_eq!(
            world.bag(2),
            [(DRESS, 1, Some(1_100))],
            "Boris was not here"
        );
        world.at(i64::MAX / 2);
        assert!(world.end(1).is_empty());
    }

    #[test]
    fn copies_in_the_bag_share_the_latest_end() {
        use Container::{Inventory, Vault};
        let mut world = World::new();
        world.give(1, POTION, 8);
        assert_eq!(world.bag(1), [(POTION, 8, Some(1_050))]);
        world.at(1_020);
        world.give(1, POTION, 5);
        let both = [(POTION, 10, Some(1_070)), (POTION, 3, Some(1_070))];
        assert_eq!(world.bag(1), both);
        // A part of a stack ends with the rest; stacks with another end stay apart.
        assert!(world.go(Inventory, Vault, (0, 1), 4));
        assert_eq!(world.items(1, Vault)[0].ends_at, Some(1_070));
        world.at(1_030);
        world.give(1, POTION, 1);
        assert_eq!(world.bag(1)[0], (POTION, 7, Some(1_080)));
        assert!(!world.go(Inventory, Vault, (0, 1), 2));
        // One that has ended but still lies there is not brought back.
        world.at(1_080);
        world.give(1, POTION, 1);
        let ends: Vec<_> = world.bag(1).iter().map(|row| row.2.unwrap()).collect();
        assert_eq!(ends, [1_080, 1_080, 1_130]);
        assert_eq!(world.end(1), [POTION; 3], "the bank and two stacks");
        // What ends first is used up first, and what lasts for good last.
        world.db.limit_lifetimes(|_| None).unwrap();
        world.give(1, POTION, 1);
        assert_eq!(world.bag(1), [(POTION, 1, None), (POTION, 1, Some(1_130))]);
        world.db.exchange(1, &[(POTION, -1)], 0).unwrap().unwrap();
        assert_eq!(world.bag(1), [(POTION, 1, None)]);
    }

    #[test]
    fn mail_starts_the_time_when_a_new_item_is_taken() {
        let mut world = World::new();
        let gift = |item, amount| NewParcel {
            sender: "Event",
            title: "",
            body: "",
            money: 0,
            item_id: item,
            item_amount: amount,
        };
        let mut letters = Vec::new();
        for (item, amount) in [(DRESS, 1), (POTION, 12)] {
            letters.push(world.db.create_parcel(1, &gift(item, amount)).unwrap());
        }
        world.at(5_000);
        assert!(world.end(1).is_empty());
        for letter in letters {
            let taken = world.db.claim_parcel(1, letter.unwrap()).unwrap();
            assert!(matches!(taken, TakeParcel::Taken { .. }));
        }
        let taken = [
            (DRESS, 1, Some(5_100)),
            (POTION, 10, Some(5_050)),
            (POTION, 2, Some(5_050)),
        ];
        assert_eq!(world.bag(1), taken);
    }

    #[test]
    fn an_item_keeps_its_end_on_its_way_to_another_player() {
        let mut world = World::new();
        world.give(1, DRESS, 1);
        world.give(1, DRESS, 1);
        world.db.limit_lifetimes(|_| None).unwrap();
        world.give(1, POTION, 3);
        world.start_lifetimes();
        let bag = world.items(1, Container::Inventory);
        world.at(1_040);
        let offer = |owner, items| TradeOffer {
            owner,
            money: 0,
            items,
        };
        let traded = |item: &Item, stackable| TradeItem {
            db_id: item.db_id,
            template: item.template,
            amount: item.amount,
            condition: item.condition(),
            state: item.state.clone(),
            stackable,
        };
        let items = vec![traded(&bag[0], false), traded(&bag[2], true)];
        let offers = [offer(1, items), offer(2, Vec::new())];
        assert_eq!(world.db.settle_trade(&offers).unwrap(), TradeOutcome::Done);
        assert_eq!(
            world.bag(2),
            [(DRESS, 1, Some(1_100)), (POTION, 3, None)],
            "copies without an end do not get one"
        );
        // It runs out in the mail, stays there, and goes once it is taken.
        let letter = Letter {
            recipient: "Boris",
            title: "",
            body: "",
            money: 0,
            fee: 0,
            attachments: &[Attachment {
                instance: bag[1].db_id,
                item: DRESS,
                amount: 1,
            }],
        };
        let limits = MailLimits {
            mailbox: 10,
            account: 10,
        };
        let sent = world.db.send_parcel(1, &letter, limits).unwrap();
        assert_eq!(sent, SendParcel::Sent(2));
        world.at(1_100);
        assert_eq!(world.end(2), [DRESS], "the traded one");
        let parcel = world.db.list_parcels(2).unwrap()[0].id;
        let taken = world.db.claim_parcel(2, parcel).unwrap();
        assert!(matches!(taken, TakeParcel::Taken { .. }));
        assert_eq!(world.end(2), [DRESS]);
        assert_eq!(world.bag(2), [(POTION, 3, None)]);
    }

    #[test]
    fn crystals_come_back_by_mail() {
        let mut world = World::new();
        world.give(1, DRESS, 1);
        world.socket();
        world.at(1_100);
        assert!(world.db.end_items(1, |item| item == NIVEOT).unwrap().mailed);
        world.take_mail();
        let crystals = [(RUNE, false, 0), (RUNE, true, 0), (NIVEOT, true, DRESS)];
        assert_eq!(world.traits(), crystals);
        // They are not in the dress any more when it is given back.
        assert_eq!(world.db.return_ended_items(1, None).unwrap(), 1);
        world.take_mail();
        let bag = world.items(1, Container::Inventory);
        assert_eq!(bag[3].template, DRESS);
        assert!(bag[3].state.crystals.is_empty());
    }

    #[test]
    fn crystals_of_an_item_that_is_used_up_come_back_too() {
        let mut world = World::new();
        world.give(1, DRESS, 1);
        world.give(1, DRESS, 1);
        world.socket();
        let bag = world.items(1, Container::Inventory);
        assert_eq!(
            world.extend(bag[0].db_id, bag[1].db_id),
            Some((1_200, true))
        );
        world.take_mail();
        let left = [
            (RUNE, false, 0),
            (DRESS, false, 0),
            (RUNE, true, 0),
            (NIVEOT, true, DRESS),
        ];
        assert_eq!(world.traits(), left);
    }

    #[test]
    fn an_ended_item_is_kept_and_can_be_given_back() {
        const RUNNING_DAYS: i64 = KEPT_S / 86_400;
        let mut world = World::new();
        for _ in 0..7 {
            world.give(1, DRESS, 1);
        }
        world.give(1, POTION, 4);
        let bag = world.items(1, Container::Inventory);
        let (first, last) = (bag[0].db_id, bag[6].db_id);
        world
            .db
            .connection
            .execute(
                "UPDATE inventory_items SET enchant=3,soulbound=1 WHERE db_id=?1",
                [first],
            )
            .unwrap();
        world
            .db
            .connection
            .execute(
                "INSERT INTO equipment_presets VALUES (1,1,17,?1),(1,1,18,?1+100)",
                [first],
            )
            .unwrap();
        world.at(500_000_000);
        assert_eq!(world.end(1).len(), 8);
        let sets: i64 = world
            .db
            .connection
            .query_row("SELECT COUNT(*) FROM equipment_presets", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(sets, 1, "a set does not name what is gone");
        assert!(world.bag(1).is_empty());
        assert!(world.db.item(1, first).unwrap().is_none());
        assert!(world.db.ended_items(2).unwrap().is_empty());
        let kept = world.db.ended_items(1).unwrap();
        assert_eq!(kept.len(), 8);
        assert_eq!((kept[0].db_id, kept[0].ended_at), (first, 1_100));
        assert_eq!((kept[7].template, kept[7].amount), (POTION, 4));

        // One while its end is still behind, the rest once the clock is right again.
        assert_eq!(world.db.return_ended_items(1, Some(last)).unwrap(), 1);
        assert_eq!(world.db.return_ended_items(1, Some(last)).unwrap(), 0);
        assert_eq!(world.db.return_ended_items(2, Some(first)).unwrap(), 0);
        world.take_mail();
        assert_eq!(world.bag(1), [(DRESS, 1, Some(500_000_000 + GRACE_S))]);
        world.at(1_040);
        assert_eq!(world.db.return_ended_items(1, None).unwrap(), 7);
        for parcel in world.db.full_parcels(1, 10).unwrap() {
            let taken = world.db.claim_parcel(1, parcel).unwrap();
            assert!(matches!(taken, TakeParcel::Taken { .. }));
        }
        let back = world.db.item(1, first).unwrap().unwrap();
        assert_eq!((back.enchant, back.soulbound), (3, true));
        assert_eq!(back.ends_at, Some(1_100));
        assert!(world.bag(1).contains(&(POTION, 4, Some(1_050))));
        assert!(world.db.ended_items(1).unwrap().is_empty());

        // Only running time makes the server forget them.
        world.at(500_000_000);
        assert_eq!(world.end(1).len(), 7);
        world.db.delete_ended(100).unwrap();
        assert_eq!(world.db.ended_items(1).unwrap().len(), 7);
        let ran = |db: &Store, days: i64| {
            let sql = "UPDATE ended_items SET ran_at=server_ran()-?1";
            db.connection.execute(sql, [days * 86_400]).unwrap();
        };
        ran(&world.db, RUNNING_DAYS - 1);
        world.db.delete_ended(100).unwrap();
        assert_eq!(world.db.ended_items(1).unwrap().len(), 7);
        ran(&world.db, RUNNING_DAYS);
        world.db.delete_ended(3).unwrap();
        assert_eq!(world.db.ended_items(1).unwrap().len(), 4);
        // The rest goes with its owner.
        assert!(world.db.delete("Alice", 1).unwrap());
        let rows: i64 = world
            .db
            .connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM ended_items)+(SELECT COUNT(*) FROM inventory_items)
                        +(SELECT COUNT(*) FROM item_ends)",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn one_item_adds_its_time_to_another() {
        let mut world = World::new();
        world.give(1, DRESS, 1);
        world.at(1_030);
        world.give(1, DRESS, 1);
        world.give(1, RUNE, 1);
        world.give(2, DRESS, 1);
        let ids: Vec<i64> = [1, 2]
            .into_iter()
            .flat_map(|owner| world.items(owner, Container::Inventory))
            .map(|item| item.db_id)
            .collect();
        let [old, new, rune, foreign] = ids[..] else {
            panic!("{ids:?}")
        };
        world.at(1_050);
        for (spent, kept) in [
            (old, old),
            (old, rune),
            (rune, old),
            (old, foreign),
            (foreign, old),
        ] {
            assert_eq!(world.extend(spent, kept), None);
        }
        // 50 seconds are left of the old one, 80 of the new one.
        assert_eq!(world.extend(old, new), Some((1_180, false)));
        assert_eq!(world.extend(old, new), None);
        assert_eq!(world.bag(1), [(DRESS, 1, Some(1_180)), (RUNE, 1, None)]);
        // Nothing is added to or taken from an item that has ended.
        world.give(1, DRESS, 1);
        let last = world.items(1, Container::Inventory)[0].db_id;
        world.at(1_150);
        assert_eq!(world.extend(last, new), None);
        assert_eq!(world.extend(new, last), None);
    }
}
