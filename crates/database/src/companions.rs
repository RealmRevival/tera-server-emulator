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
    /// Its abilities that are turned on.
    pub switches: Vec<i32>,
}

/// What one meal of a companion is made of.
#[derive(Clone, Copy, Debug)]
pub struct Meal<'a> {
    pub item: u32,
    /// How many the owner wants to give; no more are used than fit.
    pub amount: u32,
    /// What each gives. The experience shrinks with the part of the energy that finds no room.
    pub energy: i32,
    pub experience: i32,
    pub max_energy: i32,
    pub max_level: i32,
    /// The experience each level needs, from level 1 on.
    pub levels: &'a [i32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MealOutcome {
    /// The companion after the meal.
    Eaten(Companion),
    Full,
    /// Neither the companion nor the food are there.
    Nothing,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameOutcome {
    /// `paid` with a voucher.
    Renamed {
        paid: bool,
    },
    NoVoucher,
    /// The owner has no such companion.
    Nothing,
}

/// Two items, 0 for none, each with the percentage below which a companion uses it.
pub type CompanionCare = [(u32, i32); 2];

const COLUMNS: &str = "id,template,name,level,exp,energy,fellowship,expires_at,slot_order,
    (SELECT group_concat(ability) FROM companion_switches WHERE companion_id=id)";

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
        switches: row
            .get::<_, Option<String>>(9)?
            .iter()
            .flat_map(|list| list.split(','))
            .filter_map(|ability| ability.parse().ok())
            .collect(),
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

    /// Remembers which abilities of `companion` are turned on.
    pub fn set_companion_switches(
        &mut self,
        owner: i32,
        companion: i64,
        switches: &[i32],
    ) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "DELETE FROM companion_switches WHERE companion_id IN
             (SELECT id FROM owned_companions WHERE id=?1 AND character_id=?2)",
            [companion, i64::from(owner)],
        )?;
        for ability in switches {
            tx.execute(
                "INSERT INTO companion_switches (companion_id,ability)
                 SELECT id,?3 FROM owned_companions WHERE id=?1 AND character_id=?2",
                params![companion, owner, ability],
            )?;
        }
        tx.commit()
    }

    /// Takes one energy from `companion`; returns what is left.
    pub fn tire_companion(&self, owner: i32, companion: i64) -> Result<i32> {
        self.connection
            .query_row(
                "UPDATE owned_companions SET energy=max(energy-1,0)
                 WHERE id=?1 AND character_id=?2 RETURNING energy",
                params![companion, owner],
                |row| row.get(0),
            )
            .optional()
            .map(Option::unwrap_or_default)
    }

    pub fn feed_companion(
        &mut self,
        owner: i32,
        companion: i64,
        meal: Meal<'_>,
        now: i64,
    ) -> Result<MealOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let eater = tx
            .query_row(
                &format!(
                    "SELECT {COLUMNS} FROM owned_companions
                     WHERE id=?1 AND character_id=?2 AND (expires_at=0 OR expires_at>?3)"
                ),
                params![companion, owner, now],
                read,
            )
            .optional()?;
        let Some(mut eater) = eater else {
            return Ok(MealOutcome::Nothing);
        };
        let room = meal.max_energy - eater.energy;
        if room <= 0 {
            return Ok(MealOutcome::Full);
        }
        let fitting = (room as u32).div_ceil(meal.energy.max(1) as u32);
        let mut eaten = 0;
        while eaten < fitting.min(meal.amount)
            && consume_inventory_item(&tx, owner, meal.item, None)?
        {
            eaten += 1;
        }
        if eaten == 0 {
            return Ok(MealOutcome::Nothing);
        }
        let (offered, eaten) = (meal.energy.max(1) * eaten as i32, i64::from(eaten));
        let taken = offered.min(room);
        eater.energy += taken;
        let gained = i64::from(meal.experience) * eaten * i64::from(taken) / i64::from(offered);
        eater.exp += gained as i32;
        while let Some(&needed) = usize::try_from(eater.level - 1)
            .ok()
            .and_then(|level| meal.levels.get(level))
            .filter(|&&needed| needed > 0 && eater.level < meal.max_level && eater.exp >= needed)
        {
            eater.exp -= needed;
            eater.level += 1;
        }
        if eater.level >= meal.max_level {
            eater.exp = 0;
        }
        tx.execute(
            "UPDATE owned_companions SET energy=?2,exp=?3,level=?4 WHERE id=?1",
            params![companion, eater.energy, eater.exp, eater.level],
        )?;
        tx.commit()?;
        Ok(MealOutcome::Eaten(eater))
    }

    /// Gives `companion` a name. Its first one is free; every other takes the item `voucher`,
    /// unless that is `bound` elsewhere.
    pub fn rename_companion(
        &mut self,
        owner: i32,
        companion: i64,
        name: &str,
        (voucher, bound): (u32, bool),
        now: i64,
    ) -> Result<RenameOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before: Option<String> = tx
            .query_row(
                "SELECT name FROM owned_companions
                 WHERE id=?1 AND character_id=?2 AND (expires_at=0 OR expires_at>?3)",
                params![companion, owner, now],
                |row| row.get(0),
            )
            .optional()?;
        let Some(before) = before else {
            return Ok(RenameOutcome::Nothing);
        };
        if before == name {
            return Ok(RenameOutcome::Renamed { paid: false });
        }
        let paid = !before.is_empty();
        if paid && (bound || !consume_inventory_item(&tx, owner, voucher, None)?) {
            return Ok(RenameOutcome::NoVoucher);
        }
        tx.execute(
            "UPDATE owned_companions SET name=?2 WHERE id=?1",
            params![companion, name],
        )?;
        tx.commit()?;
        Ok(RenameOutcome::Renamed { paid })
    }

    /// Lets `companion` go; `false` when `owner` has no such one.
    pub fn release_companion(&self, owner: i32, companion: i64) -> Result<bool> {
        let gone = self.connection.execute(
            "DELETE FROM owned_companions WHERE id=?1 AND character_id=?2",
            params![companion, owner],
        )?;
        Ok(gone == 1)
    }

    /// What companions of `owner` use by themselves, as items and percentages.
    pub fn companion_care(&self, owner: i32, kind: u8) -> Result<Option<CompanionCare>> {
        self.connection
            .prepare_cached(
                "SELECT first_item,first_percent,second_item,second_percent
                 FROM character_companion_care WHERE character_id=?1 AND kind=?2",
            )?
            .query_row(params![owner, kind], |row| {
                Ok([(row.get(0)?, row.get(1)?), (row.get(2)?, row.get(3)?)])
            })
            .optional()
    }

    pub fn set_companion_care(&self, owner: i32, kind: u8, care: CompanionCare) -> Result<()> {
        let [first, second] = care;
        self.connection.execute(
            "INSERT OR REPLACE INTO character_companion_care VALUES (?1,?2,?3,?4,?5,?6)",
            params![owner, kind, first.0, first.1, second.0, second.1],
        )?;
        Ok(())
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
    fn the_first_name_is_free_and_only_the_owner_lets_a_companion_go() {
        let mut db = store();
        let AdoptOutcome::Adopted(id) = db.adopt_companion(1, 100, None, pet(DAY), 10, 0).unwrap()
        else {
            panic!("a companion");
        };
        let name = |db: &mut Store, owner, name: &str, bound| {
            db.rename_companion(owner, id, name, (100, bound), 0)
                .unwrap()
        };
        let named = |db: &Store| db.companions(1, 0).unwrap()[0].name.clone();
        assert_eq!(name(&mut db, 2, "Luna", false), RenameOutcome::Nothing);
        let free = RenameOutcome::Renamed { paid: false };
        assert_eq!(name(&mut db, 1, "Luna", true), free);
        assert_eq!((named(&db).as_str(), left(&db)), ("Luna", 3));
        assert_eq!(name(&mut db, 1, "Sol", true), RenameOutcome::NoVoucher);
        let paid = RenameOutcome::Renamed { paid: true };
        assert_eq!(name(&mut db, 1, "Sol", false), paid);
        assert_eq!((named(&db).as_str(), left(&db)), ("Sol", 2));
        // The name it has already costs nothing.
        assert_eq!(name(&mut db, 1, "Sol", false), free);
        assert_eq!(left(&db), 2);
        for new in ["Luna", "Sol"] {
            assert_eq!(name(&mut db, 1, new, false), paid);
        }
        assert_eq!(name(&mut db, 1, "Luna", false), RenameOutcome::NoVoucher);
        assert_eq!(named(&db), "Sol");
        // Its time is over.
        let late = db.rename_companion(1, id, "Luna", (100, false), DAY);
        assert_eq!(late.unwrap(), RenameOutcome::Nothing);

        db.set_companion_switches(1, id, &[31]).unwrap();
        assert!(!db.release_companion(2, id).unwrap());
        assert!(db.release_companion(1, id).unwrap());
        assert!(!db.release_companion(1, id).unwrap());
        assert!(db.companions(1, 0).unwrap().is_empty());
    }

    #[test]
    fn a_meal_uses_no_more_food_than_fits_and_raises_the_level() {
        let mut db = store();
        let AdoptOutcome::Adopted(id) = db.adopt_companion(1, 100, None, pet(0), 10, 0).unwrap()
        else {
            panic!("a companion");
        };
        let set = |db: &Store, energy: i32| {
            let sql = "UPDATE owned_companions SET energy=?1";
            db.connection.execute(sql, [energy]).unwrap();
        };
        let meal = Meal {
            item: 100,
            amount: 5,
            energy: 30,
            experience: 1_500,
            max_energy: 100,
            max_level: 10,
            levels: &[1_633, 1_936],
        };
        let stands = |outcome| match outcome {
            MealOutcome::Eaten(eater) => (eater.energy, eater.level, eater.exp),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            db.feed_companion(1, id, meal, 0).unwrap(),
            MealOutcome::Full
        );
        assert_eq!(left(&db), 3);
        set(&db, 40);
        let fed = db.feed_companion(1, id, meal, 0).unwrap();
        assert_eq!((stands(fed), left(&db)), ((100, 2, 1_367), 1));
        // A third of the last one finds room, and gives a third of its experience.
        set(&db, 90);
        let fed = db.feed_companion(1, id, meal, 0).unwrap();
        assert_eq!((stands(fed), left(&db)), ((100, 2, 1_867), 0));
        set(&db, 1);
        assert_eq!(
            db.feed_companion(1, id, meal, 0).unwrap(),
            MealOutcome::Nothing
        );
        // Nobody feeds, tires or switches the companion of someone else.
        assert_eq!(
            db.feed_companion(2, id, meal, 0).unwrap(),
            MealOutcome::Nothing
        );
        db.set_companion_switches(2, id, &[31]).unwrap();
        assert_eq!(
            (db.tire_companion(2, id), db.tire_companion(1, id)),
            (Ok(0), Ok(0))
        );
        assert_eq!(db.tire_companion(1, id), Ok(0), "never below nothing");
        let known = |db: &Store| db.companions(1, 0).unwrap().remove(0);
        assert!(known(&db).switches.is_empty());
        db.set_companion_switches(1, id, &[31, 82]).unwrap();
        db.set_companion_switches(1, id, &[82, 41]).unwrap();
        assert_eq!(known(&db).switches, [41, 82]);
        db.set_companion_switches(2, id, &[]).unwrap();
        assert_eq!(known(&db).switches, [41, 82], "not those of someone else");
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
