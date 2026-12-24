// SPDX-License-Identifier: AGPL-3.0-only
//! Crystals between the bag and the sockets of worn gear. Bag and socket change together or not
//! at all.
use super::{
    Container, Crystal, Item, SOCKETS,
    changes::{add_item, free_place, remove_stack},
};
use crate::Store;
use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

/// What became of a request to take a crystal out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detached {
    Done,
    /// The gear holds no such crystal.
    Missing,
    /// The bag has no room for it.
    BagFull,
}

impl Store {
    /// Puts one of the crystals `crystal` from the bag into the lowest free one of the `sockets`
    /// of the worn `gear`. One that `binds` belongs to the template of that gear from then on.
    /// `false`, with nothing changed, when no socket is free or when the crystal or the gear is
    /// no longer as it was read.
    pub fn attach_crystal(
        &mut self,
        owner: i32,
        crystal: &Item,
        gear: &Item,
        sockets: u32,
        binds: bool,
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let worn: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM inventory_items
             WHERE character_id=?1 AND db_id=?2 AND item_id=?3 AND container=?4 AND slot=?5
               AND amount=1)",
            params![
                owner,
                gear.db_id,
                gear.template,
                Container::Equipment as u32,
                gear.position.slot
            ],
            |row| row.get(0),
        )?;
        let used: Vec<u32> = tx
            .prepare_cached("SELECT socket FROM item_crystals WHERE instance=?1")?
            .query_map([gear.db_id], |row| row.get(0))?
            .collect::<Result<_>>()?;
        let sockets = sockets.min(SOCKETS as u32);
        let free = (0..sockets).find(|socket| !used.contains(socket));
        let Some(socket) = free.filter(|_| worn && used.len() < sockets as usize) else {
            return Ok(false);
        };
        if !remove_stack(&tx, owner, crystal.db_id, crystal.amount, 1)? {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO item_crystals(instance,socket,item_id,bound) VALUES (?1,?2,?3,?4)",
            params![
                gear.db_id,
                socket,
                crystal.template,
                binds || crystal.soulbound
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Takes the first crystal of kind `crystal` out of the gear worn in `slot`, back into the
    /// bag. A bound one comes back bound: to the template of the gear if it is of a kind that
    /// `binds`, else to the player only.
    pub fn detach_crystal(
        &mut self,
        owner: i32,
        slot: u32,
        crystal: u32,
        binds: bool,
    ) -> Result<Detached> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found: Option<(i64, u32, u32, bool)> = tx
            .query_row(
                "SELECT db_id,i.item_id,socket,bound
                 FROM inventory_items i JOIN item_crystals c ON c.instance=i.db_id
                 WHERE character_id=?1 AND container=?2 AND slot=?3 AND c.item_id=?4
                 ORDER BY db_id,socket LIMIT 1",
                params![owner, Container::Equipment as u32, slot, crystal],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((gear, template, socket, bound)) = found else {
            return Ok(Detached::Missing);
        };
        tx.execute(
            "DELETE FROM item_crystals WHERE instance=?1 AND socket=?2",
            params![gear, socket],
        )?;
        if bound {
            let Some(place) = free_place(&tx, owner, crystal)? else {
                return Ok(Detached::BagFull);
            };
            tx.execute(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount,soulbound)
                 VALUES (?1,?2,?4,?3,1,1)",
                params![owner, crystal, place.slot, place.container as u32],
            )?;
            if binds {
                tx.execute(
                    "INSERT INTO item_traits(instance,bound_to) VALUES (?1,?2)",
                    params![tx.last_insert_rowid(), template],
                )?;
            }
        } else if !add_item(&tx, owner, crystal, 1)? {
            return Ok(Detached::BagFull);
        }
        tx.commit()?;
        Ok(Detached::Done)
    }

    /// Destroys `crystal` in the item `gear` of the character. `false` when it is not there.
    pub fn break_crystal(&mut self, owner: i32, gear: i64, crystal: &Crystal) -> Result<bool> {
        let broken = self.connection.execute(
            "DELETE FROM item_crystals WHERE instance=?2 AND socket=?3 AND item_id=?4
               AND EXISTS(SELECT 1 FROM inventory_items WHERE db_id=?2 AND character_id=?1)",
            params![owner, gear, crystal.socket, crystal.item],
        )?;
        Ok(broken == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemTraits;
    use tera_protocol::packets::C_CREATE_USER;

    const SWORD: u32 = 10;
    const RUNE: u32 = 20;
    const NIVEOT: u32 = 21;

    /// Alice wears a sword (1) and carries five runes (2), two loose niveots (3, 4) and a second
    /// sword (5).
    fn store() -> Store {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        for name in ["Alice", "Boris"] {
            let user = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(db.create(name, &user).unwrap());
        }
        db.connection
            .execute_batch(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                 VALUES (1,10,14,1,1),(1,20,0,0,5),(1,21,0,1,1),(1,21,0,2,1),(1,10,0,3,1);",
            )
            .unwrap();
        // Ownership by another character never helps.
        assert!(!db.break_crystal(2, 1, &socketed(0, RUNE, false)).unwrap());
        db.grant_loot(2, RUNE, 1, 0).unwrap();
        db
    }

    fn item(db: &Store, id: i64) -> Item {
        db.item(1, id).unwrap().unwrap()
    }

    fn socketed(socket: u32, item: u32, bound: bool) -> Crystal {
        Crystal {
            socket,
            item,
            bound,
        }
    }

    /// Attaches the bag item `id` to the worn sword with `sockets`.
    fn attach(db: &mut Store, id: i64, sockets: u32, binds: bool) -> bool {
        let (crystal, gear) = (item(db, id), item(db, 1));
        db.attach_crystal(1, &crystal, &gear, sockets, binds)
            .unwrap()
    }

    #[test]
    fn crystals_fill_the_lowest_free_socket_until_none_is_left() {
        let mut db = store();
        for left in (1..=4).rev() {
            assert!(attach(&mut db, 2, 4, false));
            assert_eq!(item(&db, 2).amount, left);
        }
        assert!(!attach(&mut db, 2, 4, false), "a fifth");
        assert_eq!(item(&db, 2).amount, 1);
        // Another kind goes into the socket that is emptied, the lowest.
        assert!(
            db.break_crystal(1, 1, &socketed(1, RUNE, false)).unwrap()
                && db.break_crystal(1, 1, &socketed(3, RUNE, false)).unwrap()
        );
        assert!(!db.break_crystal(1, 1, &socketed(0, NIVEOT, false)).unwrap());
        assert!(attach(&mut db, 3, 4, true));
        let runes = [0, 1, 2].map(|socket| match socket {
            1 => socketed(1, NIVEOT, true),
            socket => socketed(socket, RUNE, false),
        });
        assert_eq!(item(&db, 1).state.crystals, runes);
        assert!(db.item(1, 3).unwrap().is_none(), "it left the bag");
        // The last of a stack goes with its row.
        assert!(attach(&mut db, 2, 4, false));
        assert!(db.item(1, 2).unwrap().is_none());
    }

    #[test]
    fn nothing_is_attached_to_or_from_what_changed_meanwhile() {
        let mut db = store();
        let (runes, sword, spare) = (item(&db, 2), item(&db, 1), item(&db, 5));
        let mut refused = |crystal: &Item, gear: &Item| {
            assert!(!db.attach_crystal(1, crystal, gear, 4, false).unwrap());
            assert!(!db.attach_crystal(2, crystal, gear, 4, false).unwrap());
        };
        refused(&runes, &spare);
        // A crystal that is itself worn, or a stack that shrank.
        refused(&sword, &sword);
        let mut stale = item(&db, 2);
        stale.amount = 6;
        let mut refused = |crystal: &Item| {
            assert!(!db.attach_crystal(1, crystal, &sword, 4, false).unwrap());
        };
        refused(&stale);
        assert!(item(&db, 1).state.crystals.is_empty());
        assert_eq!(item(&db, 2).amount, 5);
        assert!(!attach(&mut db, 2, 0, false), "no sockets");
    }

    #[test]
    fn a_crystal_comes_back_as_it_went_in() {
        let mut db = store();
        for (id, binds) in [(2, false), (3, true), (2, false)] {
            assert!(attach(&mut db, id, 4, binds));
        }
        // The first of two equal ones, onto the stack it came from.
        assert_eq!(
            db.detach_crystal(1, 1, RUNE, false).unwrap(),
            Detached::Done
        );
        assert_eq!(item(&db, 2).amount, 4);
        let left = [socketed(1, NIVEOT, true), socketed(2, RUNE, false)];
        assert_eq!(item(&db, 1).state.crystals, left);
        // A bound one belongs to the sword's template and stays apart from the loose one.
        assert_eq!(
            db.detach_crystal(1, 1, NIVEOT, true).unwrap(),
            Detached::Done
        );
        let bag = db.items(1, Container::Inventory).unwrap();
        let bound = bag.iter().find(|item| item.position.slot == 1).unwrap();
        let traits = ItemTraits {
            bound_to: SWORD,
            ..Default::default()
        };
        assert_eq!((bound.template, bound.amount), (NIVEOT, 1));
        assert!(bound.soulbound && bound.state.traits == traits);
        for (slot, kind) in [(1, NIVEOT), (3, RUNE), (1, SWORD)] {
            let missing = db.detach_crystal(1, slot, kind, false).unwrap();
            assert_eq!(missing, Detached::Missing);
        }
        assert_eq!(
            db.detach_crystal(2, 1, RUNE, false).unwrap(),
            Detached::Missing
        );
    }

    #[test]
    fn a_full_bag_keeps_the_crystal_in_its_socket() {
        let mut db = store();
        for id in [3, 4] {
            assert!(attach(&mut db, id, 4, id == 3));
        }
        let slots = db.container_slots(1, Container::Inventory).unwrap();
        for slot in 1..slots {
            db.connection
                .execute(
                    "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                     SELECT 1,30,0,?1,1 WHERE NOT EXISTS
                     (SELECT 1 FROM inventory_items WHERE character_id=1 AND container=0 AND slot=?1)",
                    [slot],
                )
                .unwrap();
        }
        let before = item(&db, 1).state;
        let refused = db.detach_crystal(1, 1, NIVEOT, true).unwrap();
        assert_eq!(refused, Detached::BagFull);
        assert_eq!(item(&db, 1).state, before);
        // The other one is not bound.
        assert!(db.break_crystal(1, 1, &before.crystals[0]).unwrap());
        let refused = db.detach_crystal(1, 1, NIVEOT, true).unwrap();
        assert_eq!(refused, Detached::BagFull);
        assert_eq!(item(&db, 1).state.crystals, before.crystals[1..]);
    }
}
