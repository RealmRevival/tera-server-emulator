// SPDX-License-Identifier: AGPL-3.0-only
//! Pets and partners a character owns. Each has its own ID, so a character can own two of the
//! same kind. A time-limited companion counts as gone from its end time on.

mod adventures;
mod changes;

use rusqlite::{OptionalExtension, Result, Row, Transaction, TransactionBehavior, params};

use crate::{
    Container, NewParcel, Store,
    inventory::changes::{Arrival, consume_inventory_item, put_in_bag},
    parcels::mail_items,
};

pub use adventures::{Adventure, Homecoming, SendOff};
pub use changes::{Change, ChangeOutcome, Newborn, Spent};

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
    /// What it wears.
    pub clothes: Option<Clothes>,
    /// The kind whose look it has taken; 0 for its own.
    pub look: i32,
    /// What it can do, once that is not what its kind can do at first.
    pub abilities: Option<Vec<i32>>,
    /// Its gifts, once they were drawn.
    pub gifts: Option<Vec<i32>>,
    /// It is on an adventure, or waits there with its reward.
    pub away: bool,
}

/// A companion that takes the look of another one.
#[derive(Clone, Copy, Debug)]
pub struct Remodel {
    pub target: i64,
    /// The one that is used up.
    pub material: i64,
    /// The item it costs.
    pub voucher: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookOutcome {
    /// The companion with its new look.
    Changed(Companion),
    /// Both look alike already.
    Same,
    /// One of them wears something.
    Dressed,
    /// One of them is on an adventure.
    Away,
    NoVoucher,
    /// The owner has not both of them.
    Nothing,
}

/// A piece of clothing on a companion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clothes {
    pub db_id: i64,
    pub template: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DressOutcome {
    Dressed,
    /// What the companion wore before finds no room in the bag.
    BagFull,
    /// The companion or the item are not there.
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndressOutcome {
    Undressed,
    BagFull,
    /// The owner has no such companion, or it wears nothing.
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseOutcome {
    Released,
    /// It wears something, which would be lost.
    Dressed,
    /// It is on an adventure.
    Away,
    /// The owner has no such companion.
    Nothing,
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
    /// It is on an adventure.
    Away,
    /// Neither the companion nor the food are there.
    Nothing,
}

/// The companion an item gives.
#[derive(Clone, Copy, Debug)]
pub struct NewCompanion {
    pub template: i32,
    pub level: i32,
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
    (SELECT group_concat(ability) FROM companion_switches WHERE companion_id=id),
    (SELECT instance FROM companion_clothes WHERE companion_id=id),
    (SELECT item_id FROM companion_clothes JOIN inventory_items ON db_id=instance
     WHERE companion_id=id),
    COALESCE((SELECT look FROM companion_looks WHERE companion_id=id),0),
    (SELECT list FROM companion_abilities WHERE companion_id=id),
    (SELECT list FROM companion_gifts WHERE companion_id=id),
    EXISTS (SELECT 1 FROM companion_adventures WHERE companion_id=id)";

/// The numbers of a list in one column.
fn numbers(list: &str) -> Vec<i32> {
    let list = list.split(',');
    list.filter_map(|number| number.parse().ok()).collect()
}

/// Level and experience after `gained` more. `levels` is what each level needs, from 1 on; at
/// `most` nothing is left over.
pub fn grown(mut level: i32, exp: i32, gained: i64, levels: &[i32], most: i32) -> (i32, i32) {
    let mut exp = i64::from(exp) + gained;
    while let Some(&needed) = usize::try_from(level - 1)
        .ok()
        .and_then(|level| levels.get(level))
        .filter(|&&needed| needed > 0 && level < most && exp >= i64::from(needed))
    {
        exp -= i64::from(needed);
        level += 1;
    }
    let left = if level >= most { 0 } else { exp };
    (level, left.try_into().unwrap_or(i32::MAX))
}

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
            .map_or_else(Vec::new, |list| numbers(&list)),
        clothes: match (row.get(10)?, row.get(11)?) {
            (Some(db_id), Some(template)) => Some(Clothes { db_id, template }),
            _ => None,
        },
        look: row.get(12)?,
        abilities: row.get::<_, Option<String>>(13)?.map(|list| numbers(&list)),
        gifts: row.get::<_, Option<String>>(14)?.map(|list| numbers(&list)),
        away: row.get(15)?,
    })
}

/// The companion `id`, if `owner` has it at Unix time `now`.
fn owned(tx: &Transaction<'_>, owner: i32, id: i64, now: i64) -> Result<Option<Companion>> {
    tx.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM owned_companions
         WHERE id=?1 AND character_id=?2 AND (expires_at=0 OR expires_at>?3)"
    ))?
    .query_row(params![id, owner, now], read)
    .optional()
}

/// Lets the companions of `owner` go whose time is over. What they wore goes back by mail, as it
/// is: the bag may be full. Returns whether something was mailed.
fn let_expired_go(tx: &Transaction<'_>, owner: i32, now: i64) -> Result<bool> {
    let clothes = tx
        .prepare_cached(
            "SELECT instance FROM companion_clothes JOIN owned_companions ON id=companion_id
             WHERE character_id=?1 AND expires_at>0 AND expires_at<=?2 ORDER BY id",
        )?
        .query_map(params![owner, now], |row| row.get(0))?
        .collect::<Result<Vec<i64>>>()?;
    let letter = NewParcel {
        sender: "TERA System",
        title: "Clothes of a companion",
        body: "Your companion has left. This is what it wore.",
        money: 0,
        item_id: 0,
        item_amount: 0,
    };
    mail_items(tx, owner, &clothes, &letter, owner)?;
    tx.execute(
        "DELETE FROM owned_companions WHERE character_id=?1 AND expires_at>0 AND expires_at<=?2",
        params![owner, now],
    )?;
    Ok(!clothes.is_empty())
}

/// Takes off what `companion` wears and puts it into the bag. `None` when it wears nothing,
/// `false` without room.
fn undress(tx: &Transaction<'_>, owner: i32, companion: i64) -> Result<Option<bool>> {
    let worn: Option<i64> = tx
        .query_row(
            "SELECT instance FROM companion_clothes JOIN owned_companions ON id=companion_id
             WHERE companion_id=?1 AND character_id=?2",
            params![companion, owner],
            |row| row.get(0),
        )
        .optional()?;
    let Some(worn) = worn else {
        return Ok(None);
    };
    let from = (owner, Container::Companion);
    if put_in_bag(tx, owner, worn, from, Arrival::Back)? != Some(true) {
        return Ok(Some(false));
    }
    tx.execute(
        "DELETE FROM companion_clothes WHERE companion_id=?1",
        [companion],
    )?;
    Ok(Some(true))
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
        let_expired_go(&tx, owner, now)?;
        let owned: u32 = tx.query_row(
            "SELECT COUNT(*) FROM owned_companions WHERE character_id=?1",
            [owner],
            |row| row.get(0),
        )?;
        if owned >= storage {
            return Ok(AdoptOutcome::StorageFull);
        }
        tx.execute(
            "INSERT INTO owned_companions (character_id,template,energy,expires_at,level)
             VALUES (?1,?2,?3,?4,?5)",
            params![owner, new.template, new.energy, new.expires_at, new.level],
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
        let Some(mut eater) = owned(&tx, owner, companion, now)? else {
            return Ok(MealOutcome::Nothing);
        };
        if eater.away {
            return Ok(MealOutcome::Away);
        }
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
        (eater.level, eater.exp) =
            grown(eater.level, eater.exp, gained, meal.levels, meal.max_level);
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

    /// Lets `companion` go, unless it wears something.
    pub fn release_companion(&mut self, owner: i32, companion: i64) -> Result<ReleaseOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let state: Option<(bool, bool)> = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM companion_clothes WHERE companion_id=id),
                        EXISTS (SELECT 1 FROM companion_adventures WHERE companion_id=id)
                 FROM owned_companions WHERE id=?1 AND character_id=?2",
                params![companion, owner],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match state {
            None => return Ok(ReleaseOutcome::Nothing),
            Some((_, true)) => return Ok(ReleaseOutcome::Away),
            Some((true, _)) => return Ok(ReleaseOutcome::Dressed),
            Some(_) => {}
        }
        tx.execute("DELETE FROM owned_companions WHERE id=?1", [companion])?;
        tx.commit()?;
        Ok(ReleaseOutcome::Released)
    }

    /// Lets the companions of `owner` go whose time is over at Unix time `now`. Returns whether
    /// they wore something, which went back by mail.
    pub fn release_expired_companions(&mut self, owner: i32, now: i64) -> Result<bool> {
        let expired: bool = self
            .connection
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM owned_companions
                 WHERE character_id=?1 AND expires_at>0 AND expires_at<=?2)",
            )?
            .query_row(params![owner, now], |row| row.get(0))?;
        if !expired {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mailed = let_expired_go(&tx, owner, now)?;
        tx.commit()?;
        Ok(mailed)
    }

    /// Puts the item `clothes` from a bag of `owner` on `companion`, and binds it. What the
    /// companion wore before goes into the bag.
    pub fn dress_companion(
        &mut self,
        owner: i32,
        companion: i64,
        clothes: i64,
        now: i64,
    ) -> Result<DressOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let there: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM owned_companions
             WHERE id=?1 AND character_id=?2 AND (expires_at=0 OR expires_at>?3))",
            params![companion, owner, now],
            |row| row.get(0),
        )?;
        // It leaves the bag first, so that what was worn finds its place.
        let taken = there
            && tx.execute(
                "UPDATE inventory_items SET container=?3,slot=0,soulbound=1
                 WHERE db_id=?1 AND character_id=?2 AND container IN (?4,?5) AND amount=1",
                params![
                    clothes,
                    owner,
                    Container::Companion as u32,
                    Container::Inventory as u32,
                    Container::Pocket as u32
                ],
            )? == 1;
        if !taken {
            return Ok(DressOutcome::Nothing);
        }
        if undress(&tx, owner, companion)? == Some(false) {
            return Ok(DressOutcome::BagFull);
        }
        tx.execute(
            "INSERT INTO companion_clothes (companion_id,instance) VALUES (?1,?2)",
            [companion, clothes],
        )?;
        tx.commit()?;
        Ok(DressOutcome::Dressed)
    }

    /// Takes off what `companion` wears.
    pub fn undress_companion(&mut self, owner: i32, companion: i64) -> Result<UndressOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        Ok(match undress(&tx, owner, companion)? {
            None => UndressOutcome::Nothing,
            Some(false) => UndressOutcome::BagFull,
            Some(true) => {
                tx.commit()?;
                UndressOutcome::Undressed
            }
        })
    }

    /// Gives a companion of `owner` the look of another one, which is gone after that.
    pub fn change_companion_look(
        &mut self,
        owner: i32,
        remodel: Remodel,
        now: i64,
    ) -> Result<LookOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let target = owned(&tx, owner, remodel.target, now)?;
        let material = owned(&tx, owner, remodel.material, now)?;
        let (Some(target), Some(material)) = (target, material) else {
            return Ok(LookOutcome::Nothing);
        };
        if target.away || material.away {
            return Ok(LookOutcome::Away);
        }
        let looks_like = |one: &Companion| {
            if one.look == 0 {
                one.template
            } else {
                one.look
            }
        };
        let look = looks_like(&material);
        // Nobody is the material for itself: that would be the same look, too.
        if target.id == material.id || looks_like(&target) == look {
            return Ok(LookOutcome::Same);
        }
        if target.clothes.is_some() || material.clothes.is_some() {
            return Ok(LookOutcome::Dressed);
        }
        if !consume_inventory_item(&tx, owner, remodel.voucher, None)? {
            return Ok(LookOutcome::NoVoucher);
        }
        tx.execute("DELETE FROM owned_companions WHERE id=?1", [material.id])?;
        tx.execute(
            "DELETE FROM companion_looks WHERE companion_id=?1",
            [target.id],
        )?;
        if look != target.template {
            tx.execute(
                "INSERT INTO companion_looks (companion_id,look) VALUES (?1,?2)",
                params![target.id, look],
            )?;
        }
        tx.commit()?;
        let look = if look == target.template { 0 } else { look };
        Ok(LookOutcome::Changed(Companion { look, ..target }))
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
            level: 1,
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
        let release = |db: &mut Store, owner| db.release_companion(owner, id).unwrap();
        assert_eq!(release(&mut db, 2), ReleaseOutcome::Nothing);
        assert_eq!(release(&mut db, 1), ReleaseOutcome::Released);
        assert_eq!(release(&mut db, 1), ReleaseOutcome::Nothing);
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
    fn clothes_move_between_bag_and_companion_and_are_never_lost() {
        let mut db = store();
        db.limit_stacks(|item| if item < 500 { 10 } else { 1 })
            .unwrap();
        let mut adopt = |ends| match db.adopt_companion(1, 100, None, pet(ends), 10, 0).unwrap() {
            AdoptOutcome::Adopted(id) => id,
            other => panic!("{other:?}"),
        };
        let (stays, leaves) = (adopt(0), adopt(DAY));
        db.connection
            .execute_batch(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                 VALUES (1,500,0,10,1),(1,501,0,11,1),(2,500,0,0,1),(1,502,0,12,2);",
            )
            .unwrap();
        let item = |db: &Store, owner, template: u32| {
            let bag = db.items(owner, Container::Inventory).unwrap();
            bag.into_iter().find(|item| item.template == template)
        };
        let worn = |db: &Store, id| {
            let all = db.companions(1, 0).unwrap();
            let one = all.into_iter().find(|companion| companion.id == id);
            one.unwrap().clothes.map(|clothes| clothes.template)
        };
        let id = |db: &Store, owner, template| item(db, owner, template).unwrap().db_id;
        let (first, second) = (id(&db, 1, 500), id(&db, 1, 501));
        let (foreign, stack) = (id(&db, 2, 500), id(&db, 1, 502));
        for (owner, clothes) in [(1, foreign), (1, stack), (2, first), (2, foreign)] {
            let outcome = db.dress_companion(owner, stays, clothes, 0).unwrap();
            assert_eq!(outcome, DressOutcome::Nothing);
        }
        let dress = |db: &mut Store, id, clothes| db.dress_companion(1, id, clothes, 0).unwrap();
        assert_eq!(dress(&mut db, stays, first), DressOutcome::Dressed);
        assert_eq!((worn(&db, stays), item(&db, 1, 500)), (Some(500), None));
        // One piece dresses one companion, and nobody lets a dressed one go.
        assert_eq!(dress(&mut db, leaves, first), DressOutcome::Nothing);
        let kept = db.release_companion(1, stays).unwrap();
        assert_eq!(kept, ReleaseOutcome::Dressed);

        // Another piece sends the first one back, bound, also into a full bag.
        db.connection
            .execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i<119)
                 INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                 SELECT 1,900,0,i,1 FROM n WHERE i NOT IN
                 (SELECT slot FROM inventory_items WHERE character_id=1 AND container=0);",
            )
            .unwrap();
        assert_eq!(dress(&mut db, stays, second), DressOutcome::Dressed);
        assert_eq!(worn(&db, stays), Some(501));
        let back = item(&db, 1, 500).unwrap();
        let stands = (back.db_id, back.soulbound, back.position.slot);
        assert_eq!(stands, (first, true, 11));
        // Now there is no room, and everything stays as it is.
        let undress = |db: &mut Store, owner| db.undress_companion(owner, stays).unwrap();
        assert_eq!(undress(&mut db, 1), UndressOutcome::BagFull);
        assert_eq!(worn(&db, stays), Some(501));
        assert_eq!(dress(&mut db, leaves, first), DressOutcome::Dressed);
        assert_eq!(undress(&mut db, 2), UndressOutcome::Nothing);
        assert_eq!(undress(&mut db, 1), UndressOutcome::Undressed);
        assert_eq!(undress(&mut db, 1), UndressOutcome::Nothing);
        assert_eq!(item(&db, 1, 501).unwrap().db_id, second);

        // What a companion wears whose time is over comes by mail.
        assert!(!db.release_expired_companions(1, DAY - 1).unwrap());
        assert!(db.release_expired_companions(1, DAY).unwrap());
        assert!(!db.release_expired_companions(1, DAY).unwrap());
        let mail = db.items(1, Container::Mail).unwrap();
        assert_eq!(mail.len(), 1);
        assert_eq!((mail[0].db_id, mail[0].soulbound), (first, true));
        assert_eq!(db.companions(1, 0).unwrap().len(), 1);
    }

    #[test]
    fn a_look_costs_the_other_companion_and_a_voucher() {
        let mut db = store();
        let mut adopt = |template| {
            let new = NewCompanion { template, ..pet(0) };
            match db.adopt_companion(1, 100, None, new, 10, 0).unwrap() {
                AdoptOutcome::Adopted(id) => id,
                other => panic!("{other:?}"),
            }
        };
        let (first, second, third) = (adopt(84), adopt(80), adopt(84));
        db.exchange(1, &[(300, 2)], 0).unwrap().unwrap();
        let vouchers = |db: &Store| -> u32 {
            let bag = db.items(1, Container::Inventory).unwrap();
            let vouchers = bag.iter().filter(|item| item.template == 300);
            vouchers.map(|item| item.amount).sum()
        };
        let change = |db: &mut Store, owner, target, material| {
            let remodel = Remodel {
                target,
                material,
                voucher: 300,
            };
            db.change_companion_look(owner, remodel, 0).unwrap()
        };
        assert_eq!(change(&mut db, 2, first, second), LookOutcome::Nothing);
        assert_eq!(change(&mut db, 1, first, 999), LookOutcome::Nothing);
        assert_eq!(change(&mut db, 1, first, first), LookOutcome::Same);
        assert_eq!(change(&mut db, 1, first, third), LookOutcome::Same);
        assert_eq!((db.companions(1, 0).unwrap().len(), vouchers(&db)), (3, 2));

        let changed = change(&mut db, 1, first, second);
        assert!(matches!(changed, LookOutcome::Changed(one) if (one.id, one.look) == (first, 80)));
        assert_eq!(change(&mut db, 1, first, second), LookOutcome::Nothing);
        let owned = db.companions(1, 0).unwrap();
        let known = owned.iter().map(|one| (one.id, one.template, one.look));
        assert_eq!(known.collect::<Vec<_>>(), [(first, 84, 80), (third, 84, 0)]);
        // A look that was taken passes on, and the own one comes back as such.
        let changed = change(&mut db, 1, first, third);
        assert!(matches!(changed, LookOutcome::Changed(one) if one.look == 0));
        assert_eq!(db.companions(1, 0).unwrap()[0].look, 0);
        assert_eq!(vouchers(&db), 0);
    }

    #[test]
    fn a_dressed_companion_changes_no_look_and_neither_does_one_without_voucher() {
        let mut db = store();
        db.limit_stacks(|item| if item < 500 { 10 } else { 1 })
            .unwrap();
        let mut adopt = |template| {
            let new = NewCompanion { template, ..pet(0) };
            match db.adopt_companion(1, 100, None, new, 10, 0).unwrap() {
                AdoptOutcome::Adopted(id) => id,
                other => panic!("{other:?}"),
            }
        };
        let (first, second) = (adopt(1001), adopt(1007));
        db.exchange(1, &[(500, 1)], 0).unwrap().unwrap();
        let bag = db.items(1, Container::Inventory).unwrap();
        let dress = bag.iter().find(|item| item.template == 500).unwrap().db_id;
        db.dress_companion(1, first, dress, 0).unwrap();
        let change = |db: &mut Store, target, material| {
            let remodel = Remodel {
                target,
                material,
                voucher: 300,
            };
            db.change_companion_look(1, remodel, 0).unwrap()
        };
        assert_eq!(change(&mut db, first, second), LookOutcome::Dressed);
        assert_eq!(change(&mut db, second, first), LookOutcome::Dressed);
        db.undress_companion(1, first).unwrap();
        assert_eq!(change(&mut db, first, second), LookOutcome::NoVoucher);
        assert_eq!(db.companions(1, 0).unwrap().len(), 2);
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
