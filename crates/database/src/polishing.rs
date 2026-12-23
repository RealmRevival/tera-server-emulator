// SPDX-License-Identifier: AGPL-3.0-only
//! Skill polishing: experience, and the levels and options a character paid for.

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use crate::{
    Store,
    inventory::changes::{change_balance, consume_inventory_item, remove_items},
};

/// A level or option a character has. Of a polishing with levels only the current one is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedPolishing {
    pub polishing: i32,
    pub effect: i32,
    /// An option may be switched off; a level never is.
    pub active: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PolishingState {
    /// Total experience. The level and the points earned follow from it.
    pub exp: i64,
    pub owned: Vec<OwnedPolishing>,
}

impl PolishingState {
    /// The active level or option of `polishing`.
    pub fn active(&self, polishing: i32) -> Option<i32> {
        self.owned
            .iter()
            .find(|owned| owned.polishing == polishing && owned.active)
            .map(|owned| owned.effect)
    }

    pub fn owns(&self, polishing: i32, effect: i32) -> bool {
        self.owned
            .iter()
            .any(|owned| (owned.polishing, owned.effect) == (polishing, effect))
    }
}

/// A level or option to buy.
pub struct PolishingPurchase<'a> {
    pub polishing: i32,
    pub effect: i32,
    /// An option joins the ones already unlocked; a level replaces the one before.
    pub option: bool,
    pub price: i64,
    pub materials: &'a [(u32, u32)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolishingOutcome {
    Bought,
    /// What the character has no longer allows it.
    Refused,
    NoMoney,
    NoMaterial,
}

fn read(db: &Connection, owner: i32) -> Result<PolishingState> {
    let exp = db
        .prepare_cached("SELECT exp FROM character_polishing_exp WHERE character_id=?1")?
        .query_row([owner], |row| row.get(0))
        .optional()?
        .unwrap_or(0);
    let owned = db
        .prepare_cached(
            "SELECT polishing_id,effect_id,active FROM character_skill_polishing
             WHERE character_id=?1 ORDER BY polishing_id,effect_id",
        )?
        .query_map([owner], |row| {
            Ok(OwnedPolishing {
                polishing: row.get(0)?,
                effect: row.get(1)?,
                active: row.get(2)?,
            })
        })?
        .collect::<Result<_>>()?;
    Ok(PolishingState { exp, owned })
}

/// Adds experience up to what the last level holds; returns the total before and after.
pub(crate) fn add_exp(db: &Connection, owner: i32, gained: i64) -> Result<(i64, i64)> {
    let before = read(db, owner)?.exp;
    let after = tera_assets::skill_polishing_progress(before.saturating_add(gained.max(0))).exp;
    db.execute(
        "INSERT INTO character_polishing_exp (character_id,exp) VALUES (?1,?2)
         ON CONFLICT(character_id) DO UPDATE SET exp=excluded.exp",
        params![owner, after],
    )?;
    Ok((before, after))
}

/// Makes `effect` the only active one of its polishing.
fn activate(db: &Connection, owner: i32, polishing: i32, effect: i32) -> Result<()> {
    db.execute(
        "UPDATE character_skill_polishing SET active=(effect_id=?3)
         WHERE character_id=?1 AND polishing_id=?2",
        params![owner, polishing, effect],
    )?;
    Ok(())
}

impl Store {
    pub fn skill_polishing(&self, owner: i32) -> Result<PolishingState> {
        read(&self.connection, owner)
    }

    /// Adds skill polishing experience; returns the total before and after.
    pub fn add_polishing_exp(&mut self, owner: i32, gained: i64) -> Result<(i64, i64)> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let totals = add_exp(&tx, owner, gained)?;
        tx.commit()?;
        Ok(totals)
    }

    /// Uses up one item for `gained` experience; `None` when the character does not hold it.
    pub fn use_polishing_item(
        &mut self,
        owner: i32,
        item: u32,
        db_id: Option<i64>,
        gained: i64,
    ) -> Result<Option<(i64, i64)>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !consume_inventory_item(&tx, owner, item, db_id)? {
            return Ok(None);
        }
        let totals = add_exp(&tx, owner, gained)?;
        tx.commit()?;
        Ok(Some(totals))
    }

    /// Buys a level or option, which becomes the active one. `allowed` judges what the character
    /// has at that moment, so of two requests for the same level only one pays.
    pub fn buy_polishing(
        &mut self,
        owner: i32,
        purchase: &PolishingPurchase<'_>,
        allowed: impl FnOnce(&PolishingState) -> bool,
    ) -> Result<PolishingOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if purchase.price < 0 || !allowed(&read(&tx, owner)?) {
            return Ok(PolishingOutcome::Refused);
        }
        if purchase.price > 0 && change_balance(&tx, owner, -purchase.price)?.is_none() {
            return Ok(PolishingOutcome::NoMoney);
        }
        for &(item, amount) in purchase.materials {
            if amount == 0 || !remove_items(&tx, owner, item, amount)? {
                return Ok(PolishingOutcome::NoMaterial);
            }
        }
        if !purchase.option {
            tx.execute(
                "DELETE FROM character_skill_polishing WHERE character_id=?1 AND polishing_id=?2",
                params![owner, purchase.polishing],
            )?;
        }
        tx.execute(
            "INSERT INTO character_skill_polishing (character_id,polishing_id,effect_id,active)
             VALUES (?1,?2,?3,1)",
            params![owner, purchase.polishing, purchase.effect],
        )?;
        activate(&tx, owner, purchase.polishing, purchase.effect)?;
        tx.commit()?;
        Ok(PolishingOutcome::Bought)
    }

    /// Turns an unlocked option on, which turns the others of its polishing off, or the active
    /// one off. False when the character does not have it, or it is not on.
    pub fn switch_polishing_option(
        &mut self,
        owner: i32,
        polishing: i32,
        effect: i32,
        on: bool,
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let state = read(&tx, owner)?;
        let allowed = if on {
            state.owns(polishing, effect)
        } else {
            state.active(polishing) == Some(effect)
        };
        if !allowed {
            return Ok(false);
        }
        // No effect has the ID 0, so nothing stays on.
        activate(&tx, owner, polishing, if on { effect } else { 0 })?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    fn store() -> Store {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let character = C_CREATE_USER {
            Name: "Polisher".into(),
            ..Default::default()
        };
        assert!(store.create("one", &character).unwrap());
        store.grant_loot(1, 98666, 30, 0).unwrap().unwrap();
        store
            .connection
            .execute("UPDATE characters SET money=1000", [])
            .unwrap();
        store
    }

    fn holdings(store: &Store) -> (i64, u32) {
        let money =
            store
                .connection
                .query_row("SELECT money FROM characters WHERE id=1", [], |row| {
                    row.get(0)
                });
        let items = store
            .items(1, crate::Container::Inventory)
            .unwrap()
            .iter()
            .map(|item| item.amount)
            .sum();
        (money.unwrap(), items)
    }

    const LEVEL: PolishingPurchase<'static> = PolishingPurchase {
        polishing: 101,
        effect: 1,
        option: false,
        price: 600,
        materials: &[(98666, 20)],
    };

    #[test]
    fn experience_adds_up_to_the_last_level() {
        let mut store = store();
        assert_eq!(store.skill_polishing(1).unwrap(), PolishingState::default());
        assert_eq!(store.add_polishing_exp(1, 500).unwrap(), (0, 500));
        assert_eq!(store.add_polishing_exp(1, -5).unwrap(), (500, 500));
        assert_eq!(
            store.add_polishing_exp(1, i64::MAX).unwrap(),
            (500, 24_362_201)
        );
        assert_eq!(store.use_polishing_item(1, 7, None, 10).unwrap(), None);
        let used = store.use_polishing_item(1, 98666, None, 10).unwrap();
        assert_eq!(used, Some((24_362_201, 24_362_201)));
        assert_eq!(holdings(&store), (1000, 29));
    }

    #[test]
    fn a_purchase_pays_everything_or_nothing() {
        let mut store = store();
        let mut buy = |purchase: &PolishingPurchase<'_>, allowed| {
            let outcome = store.buy_polishing(1, purchase, |_| allowed).unwrap();
            (outcome, holdings(&store))
        };
        assert_eq!(buy(&LEVEL, false), (PolishingOutcome::Refused, (1000, 30)));
        let dear = PolishingPurchase {
            price: 1001,
            ..LEVEL
        };
        assert_eq!(buy(&dear, true), (PolishingOutcome::NoMoney, (1000, 30)));
        let many = PolishingPurchase {
            materials: &[(98666, 31)],
            ..LEVEL
        };
        assert_eq!(buy(&many, true), (PolishingOutcome::NoMaterial, (1000, 30)));
        assert_eq!(buy(&LEVEL, true), (PolishingOutcome::Bought, (400, 10)));
        // The next level takes the place of this one.
        let next = PolishingPurchase {
            effect: 2,
            price: 0,
            materials: &[],
            ..LEVEL
        };
        assert_eq!(buy(&next, true), (PolishingOutcome::Bought, (400, 10)));
        let state = store.skill_polishing(1).unwrap();
        assert_eq!(state.active(101), Some(2));
        assert_eq!(state.owned.len(), 1);
    }

    #[test]
    fn one_option_is_on_at_a_time() {
        let mut store = store();
        for effect in [7, 8] {
            let option = PolishingPurchase {
                polishing: 102,
                effect,
                option: true,
                price: 0,
                materials: &[],
            };
            let bought = store
                .buy_polishing(1, &option, |state| !state.owns(102, effect))
                .unwrap();
            assert_eq!(bought, PolishingOutcome::Bought);
            let again = store.buy_polishing(1, &option, |state| !state.owns(102, effect));
            assert_eq!(again.unwrap(), PolishingOutcome::Refused);
        }
        let active = |store: &Store| store.skill_polishing(1).unwrap().active(102);
        assert_eq!(active(&store), Some(8));
        assert!(store.switch_polishing_option(1, 102, 7, true).unwrap());
        assert_eq!(active(&store), Some(7));
        assert!(!store.switch_polishing_option(1, 102, 8, false).unwrap());
        assert!(!store.switch_polishing_option(1, 102, 9, true).unwrap());
        assert!(store.switch_polishing_option(1, 102, 7, false).unwrap());
        assert_eq!(active(&store), None);
        assert_eq!(store.skill_polishing(1).unwrap().owned.len(), 2);
    }
}
