// SPDX-License-Identifier: AGPL-3.0-only
//! What fishing takes out of the bag and puts into it.
use super::{
    IN_BAG,
    boxes::put,
    changes::{WriteScope, free_slots, remove_items},
};
use crate::{
    Store,
    parcels::{NewParcel, mail_copies, waiting_parcels},
};
use rusqlite::{Result, TransactionBehavior, params};

/// What a player needs in the bag to fish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tackle {
    pub rod: bool,
    pub bait: bool,
    /// Whether as many slots are free as asked for.
    pub room: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landed {
    /// The rod has left the bag.
    NoRod,
    /// Something finds no room, and no mail takes it.
    Full,
    /// The goods came; for each whether some of it went by mail.
    Landed(Vec<bool>),
}

fn holds(tx: &impl WriteScope, owner: i32, item: u32, instance: Option<i64>) -> Result<bool> {
    tx.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM inventory_items WHERE character_id=?1 AND {IN_BAG}
                             AND item_id=?2 AND (?3 IS NULL OR db_id=?3))"
        ),
        params![owner, item, instance],
        |row| row.get(0),
    )
}

impl Store {
    /// Looks for the rod, as item and instance, for bait and for `slots` free slots.
    pub fn fishing_tackle(
        &mut self,
        owner: i32,
        (rod, instance): (u32, i64),
        bait: u32,
        slots: usize,
    ) -> Result<Tackle> {
        let tx = self.connection.transaction()?;
        Ok(Tackle {
            rod: holds(&tx, owner, rod, Some(instance))?,
            bait: holds(&tx, owner, bait, None)?,
            room: free_slots(&tx, owner, slots)?.len() == slots,
        })
    }

    /// A fish bites: one `bait` goes. Returns whether there is more of it, or `None` when it or
    /// the rod is not in the bag any more; then nothing changes.
    pub fn take_bait(
        &mut self,
        owner: i32,
        (rod, instance): (u32, i64),
        bait: u32,
    ) -> Result<Option<bool>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !holds(&tx, owner, rod, Some(instance))? || !remove_items(&tx, owner, bait, 1)? {
            return Ok(None);
        }
        let more = holds(&tx, owner, bait, None)?;
        tx.commit()?;
        Ok(Some(more))
    }

    /// Puts a catch, as items and amounts, into the bag. What finds no room goes by mail like
    /// `letter`, while fewer mails of the system than its number wait for the character. Anything
    /// but [`Landed::Landed`] changes nothing.
    pub fn land_catch(
        &mut self,
        owner: i32,
        (rod, instance): (u32, i64),
        goods: &[(u32, u32)],
        (letter, most): (&NewParcel<'_>, u32),
    ) -> Result<Landed> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !holds(&tx, owner, rod, Some(instance))? {
            return Ok(Landed::NoRod);
        }
        let (over, by_mail) = put(&tx, owner, goods)?;
        if !over.is_empty()
            && (waiting_parcels(&tx, owner)? >= most || !mail_copies(&tx, owner, letter, &over)?)
        {
            return Ok(Landed::Full);
        }
        tx.commit()?;
        Ok(Landed::Landed(by_mail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Container;
    use tera_protocol::packets::C_CREATE_USER;

    const ROD: u32 = 206_700;
    const BAIT: u32 = 206_000;
    const FISH: u32 = 206_400;
    const TOKEN: u32 = 204_051;
    const LETTER: NewParcel<'static> = NewParcel {
        sender: "Sender",
        title: "Title",
        body: "Body",
        money: 0,
        item_id: 0,
        item_amount: 0,
    };

    /// A character with a rod, two pieces of bait and `fish` fish, one in each slot.
    fn angler(fish: u32) -> (Store, (u32, i64)) {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.limit_stacks(|item| if item == FISH { 1 } else { 100 })
            .unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("alice", &user).unwrap());
        for (item, amount) in [(ROD, 1), (BAIT, 2)] {
            assert!(db.grant_loot(1, item, amount, 0).unwrap().is_some());
        }
        for _ in 0..fish {
            assert!(db.grant_loot(1, FISH, 1, 0).unwrap().is_some());
        }
        let bag = db.items(1, Container::Inventory).unwrap();
        let rod = bag.iter().find(|item| item.template == ROD).unwrap().db_id;
        (db, (ROD, rod))
    }

    fn held(db: &Store, item: u32) -> u32 {
        let bag = db.items(1, Container::Inventory).unwrap();
        let of = bag.iter().filter(|held| held.template == item);
        of.map(|held| held.amount).sum()
    }

    /// How many slots of the bag are free.
    fn free(db: &mut Store) -> u32 {
        let tx = db.connection.transaction().unwrap();
        free_slots(&tx, 1, 1_000).unwrap().len() as u32
    }

    #[test]
    fn a_bite_costs_one_bait_and_needs_the_rod() {
        let (mut db, rod) = angler(0);
        let all = Tackle {
            rod: true,
            bait: true,
            room: true,
        };
        assert_eq!(db.fishing_tackle(1, rod, BAIT, 3).unwrap(), all);
        assert_eq!(db.take_bait(1, (ROD, rod.1 + 100), BAIT).unwrap(), None);
        for more in [Some(true), Some(false), None] {
            assert_eq!(db.take_bait(1, rod, BAIT).unwrap(), more);
        }
        assert_eq!(held(&db, BAIT), 0);
        let tackle = db.fishing_tackle(1, rod, BAIT, 3).unwrap();
        assert_eq!(tackle, Tackle { bait: false, ..all });
    }

    #[test]
    fn a_catch_without_room_goes_by_mail_as_long_as_mails_fit() {
        let (mut db, rod) = angler(0);
        let catch = [(FISH, 1), (TOKEN, 1)];
        let free = free(&mut db);
        let (mut db, _) = angler(free - 1);
        // One slot is left: the fish takes it, the token goes by mail.
        let landed = db.land_catch(1, rod, &catch, (&LETTER, 1)).unwrap();
        assert_eq!(landed, Landed::Landed(vec![false, true]));
        assert_eq!((held(&db, FISH), held(&db, TOKEN)), (free, 0));
        assert!(!db.fishing_tackle(1, rod, BAIT, 1).unwrap().room);
        // The mailbox takes no more, and nothing happens.
        let landed = db.land_catch(1, rod, &catch, (&LETTER, 1)).unwrap();
        assert_eq!((landed, held(&db, FISH)), (Landed::Full, free));
        let gone = (ROD, rod.1 + 1_000);
        let landed = db.land_catch(1, gone, &catch, (&LETTER, 9)).unwrap();
        assert_eq!(landed, Landed::NoRod);
    }
}
