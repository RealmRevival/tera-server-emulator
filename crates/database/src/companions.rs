// SPDX-License-Identifier: AGPL-3.0-only
//! Pets and partners a character owns. Each has its own ID, so a character can own two of the
//! same kind. A time-limited companion counts as gone from its end time on.

use rusqlite::{OptionalExtension, Result, Row, TransactionBehavior, params};

use crate::{Store, inventory::changes::consume_inventory_item};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Companion {
    pub id: i64,
    /// Its kind (`ServantData@id`).
    pub template: i32,
    /// The name its owner gave it; empty for the default one.
    pub name: String,
    pub level: i32,
    pub exp: i32,
    pub energy: i32,
    pub fellowship: i32,
    /// Unix time it leaves at; 0 for one that stays.
    pub expires_at: i64,
    /// Place in the owner's own order; -1 until it is sorted.
    pub slot_order: i32,
}

/// The companion an item gives.
#[derive(Clone, Copy, Debug)]
pub struct NewCompanion {
    pub template: i32,
    pub energy: i32,
    pub expires_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdoptOutcome {
    /// The new companion's ID.
    Adopted(i64),
    StorageFull,
    NoItem,
}

const COLUMNS: &str = "id,template,name,level,exp,energy,fellowship,expires_at,slot_order";

fn read(row: &Row<'_>) -> Result<Companion> {
    Ok(Companion {
        id: row.get(0)?,
        template: row.get(1)?,
        name: row.get(2)?,
        level: row.get(3)?,
        exp: row.get(4)?,
        energy: row.get(5)?,
        fellowship: row.get(6)?,
        expires_at: row.get(7)?,
        slot_order: row.get(8)?,
    })
}

impl Store {
    /// The companions `owner` has at Unix time `now`, oldest first.
    pub fn companions(&self, owner: i32, now: i64) -> Result<Vec<Companion>> {
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM owned_companions
             WHERE character_id=?1 AND (expires_at=0 OR expires_at>?2) ORDER BY id"
        ))?;
        query.query_map(params![owner, now], read)?.collect()
    }

    /// Takes one `item` (the stack `db_id` when given) and adds the companion it gives, unless
    /// `owner` already keeps `storage` of them.
    pub fn adopt_companion(
        &mut self,
        owner: i32,
        item: u32,
        db_id: Option<i64>,
        new: NewCompanion,
        storage: u32,
        now: i64,
    ) -> Result<AdoptOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !consume_inventory_item(&tx, owner, item, db_id)? {
            return Ok(AdoptOutcome::NoItem);
        }
        tx.execute(
            "DELETE FROM owned_companions
             WHERE character_id=?1 AND expires_at>0 AND expires_at<=?2",
            params![owner, now],
        )?;
        let owned: u32 = tx.query_row(
            "SELECT COUNT(*) FROM owned_companions WHERE character_id=?1",
            [owner],
            |row| row.get(0),
        )?;
        if owned >= storage {
            return Ok(AdoptOutcome::StorageFull);
        }
        tx.execute(
            "INSERT INTO owned_companions (character_id,template,energy,expires_at)
             VALUES (?1,?2,?3,?4)",
            params![owner, new.template, new.energy, new.expires_at],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(AdoptOutcome::Adopted(id))
    }

    /// The companion that comes back when `owner` enters the world.
    pub fn active_companion(&self, owner: i32, now: i64) -> Result<Option<Companion>> {
        self.connection
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM owned_companions
                 WHERE character_id=?1 AND active AND (expires_at=0 OR expires_at>?2)"
            ))?
            .query_row(params![owner, now], read)
            .optional()
    }

    /// Remembers `companion` as the active one, or that none is.
    pub fn set_active_companion(&self, owner: i32, companion: Option<i64>) -> Result<()> {
        self.connection.execute(
            "UPDATE owned_companions SET active=(id IS ?2) WHERE character_id=?1",
            params![owner, companion],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tera_protocol::packets::C_CREATE_USER;

    use super::*;
    use crate::Container;

    const DAY: i64 = 86_400;

    fn store() -> Store {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        for (account, name) in [("one", "Alice"), ("two", "Boris")] {
            let character = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(db.create(account, &character).unwrap());
        }
        db.exchange(1, &[(100, 4)], 0).unwrap().unwrap();
        db
    }

    fn pet(expires_at: i64) -> NewCompanion {
        NewCompanion {
            template: 84,
            energy: 100,
            expires_at,
        }
    }

    fn left(db: &Store) -> u32 {
        let bag = db.items(1, Container::Inventory).unwrap();
        bag.iter().map(|item| item.amount).sum()
    }

    #[test]
    fn two_companions_of_one_kind_cost_two_items_and_full_storage_costs_none() {
        let mut db = store();
        let adopt = |db: &mut Store, owner| db.adopt_companion(owner, 100, None, pet(0), 2, DAY);
        assert_eq!(adopt(&mut db, 2).unwrap(), AdoptOutcome::NoItem);
        let first = adopt(&mut db, 1).unwrap();
        let second = adopt(&mut db, 1).unwrap();
        assert_ne!(first, second);
        assert_eq!(adopt(&mut db, 1).unwrap(), AdoptOutcome::StorageFull);
        assert_eq!(left(&db), 2);

        let owned = db.companions(1, DAY).unwrap();
        assert_eq!(owned.len(), 2);
        assert_eq!(AdoptOutcome::Adopted(owned[0].id), first);
        let fresh = &owned[1];
        assert_eq!(
            (fresh.template, fresh.name.as_str(), fresh.level, fresh.exp),
            (84, "", 1, 0)
        );
        assert_eq!(
            (fresh.energy, fresh.fellowship, fresh.slot_order),
            (100, 1, -1)
        );
        assert!(db.companions(2, DAY).unwrap().is_empty());
    }

    #[test]
    fn a_timed_companion_leaves_at_its_end_and_frees_its_place() {
        let mut db = store();
        let AdoptOutcome::Adopted(id) = db
            .adopt_companion(1, 100, None, pet(3 * DAY), 1, DAY)
            .unwrap()
        else {
            panic!("not adopted");
        };
        db.set_active_companion(1, Some(id)).unwrap();
        assert_eq!(db.companions(1, 3 * DAY - 1).unwrap().len(), 1);
        assert!(db.active_companion(1, 3 * DAY - 1).unwrap().is_some());
        assert!(db.companions(1, 3 * DAY).unwrap().is_empty());
        assert!(db.active_companion(1, 3 * DAY).unwrap().is_none());
        let next = db
            .adopt_companion(1, 100, None, pet(0), 1, 3 * DAY)
            .unwrap();
        assert!(matches!(next, AdoptOutcome::Adopted(_)));
    }

    #[test]
    fn one_companion_at_a_time_is_active() {
        let mut db = store();
        for _ in 0..2 {
            db.adopt_companion(1, 100, None, pet(0), 10, 0).unwrap();
        }
        let ids: Vec<_> = db.companions(1, 0).unwrap().iter().map(|c| c.id).collect();
        let active = |db: &Store| db.active_companion(1, 0).unwrap().map(|c| c.id);
        assert_eq!(active(&db), None);
        for id in ids {
            db.set_active_companion(1, Some(id)).unwrap();
            assert_eq!(active(&db), Some(id));
        }
        // Another character's ID activates nothing.
        db.set_active_companion(2, Some(1)).unwrap();
        assert!(db.active_companion(2, 0).unwrap().is_none());
        db.set_active_companion(1, None).unwrap();
        assert_eq!(active(&db), None);
    }
}
