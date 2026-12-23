// SPDX-License-Identifier: AGPL-3.0-only
//! Production points, which gathering takes. All characters of an account share them.

use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};

use crate::Store;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProductionRules {
    pub most: i32,
    /// What an account begins with.
    pub first: i32,
    /// `growth` points come every `every_s` seconds.
    pub growth: i32,
    pub every_s: i64,
}

/// Points and when they were last counted.
type Saved = (i32, i64);

/// The points of the owner's account with what has grown since they were last counted. From now
/// on they grow every `next_s` seconds, and the time toward the next ones counts for as large a
/// part of that. A clock that is set back takes nothing, and growth goes on from there.
fn count(
    tx: &Transaction<'_>,
    owner: i32,
    rules: ProductionRules,
    next_s: i64,
) -> Result<Option<i32>> {
    let found: Option<(String, i64, Option<Saved>)> = tx
        .prepare_cached(
            "SELECT c.account_name,server_time(),p.points,p.counted_at FROM characters c
             LEFT JOIN account_production p ON p.account_name=c.account_name WHERE c.id=?1",
        )?
        .query_row([owner], |row| {
            let points: Option<i32> = row.get(2)?;
            let since: Option<i64> = row.get(3)?;
            Ok((row.get(0)?, row.get(1)?, points.zip(since)))
        })
        .optional()?;
    let Some((account, now, saved)) = found else {
        return Ok(None);
    };
    let (held, since) = saved.unwrap_or((rules.first, now));
    let (passed, every_s) = ((now - since).max(0), rules.every_s.max(1));
    let steps = passed / every_s;
    let grown = steps.saturating_mul(i64::from(rules.growth));
    let points = (i64::from(held) + grown).min(i64::from(rules.most.max(held))) as i32;
    // No time is kept while no more points fit.
    let since = if points >= rules.most {
        now
    } else {
        now - passed % every_s * next_s / every_s
    };
    save(tx, &account, points, since)?;
    Ok(Some(points))
}

fn save(tx: &Transaction<'_>, account: &str, points: i32, since: i64) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO account_production (account_name,points,counted_at) VALUES (?1,?2,?3)
         ON CONFLICT(account_name) DO UPDATE SET points=?2,counted_at=?3",
    )?
    .execute(params![account, points, since])?;
    Ok(())
}

/// Takes `cost` points and returns what is left; `None` when there are too few.
pub(crate) fn spend(
    tx: &Transaction<'_>,
    owner: i32,
    rules: ProductionRules,
    cost: i32,
) -> Result<Option<i32>> {
    let left = count(tx, owner, rules, rules.every_s)?.map(|points| points - cost.max(0));
    let left = left.filter(|&left| left >= 0);
    if let Some(left) = left {
        tx.execute(
            "UPDATE account_production SET points=?2
             WHERE account_name=(SELECT account_name FROM characters WHERE id=?1)",
            params![owner, left],
        )?;
    }
    Ok(left)
}

impl Store {
    /// The points the account of `owner` has now; 0 without such a character.
    pub fn production_points(&mut self, owner: i32, rules: ProductionRules) -> Result<i32> {
        self.change_production(owner, rules, rules.every_s)
    }

    /// [`Self::production_points`] at a login or logout: they grew by `rules` until now, and from
    /// now on every `next_s` seconds.
    pub fn change_production(
        &mut self,
        owner: i32,
        rules: ProductionRules,
        next_s: i64,
    ) -> Result<i32> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let points = count(&tx, owner, rules, next_s)?;
        tx.commit()?;
        Ok(points.unwrap_or(0))
    }

    /// Takes `cost` points and returns what is left. `None`, with nothing taken, when there are
    /// too few.
    pub fn spend_production_points(
        &mut self,
        owner: i32,
        rules: ProductionRules,
        cost: i32,
    ) -> Result<Option<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let left = spend(&tx, owner, rules, cost)?;
        tx.commit()?;
        Ok(left)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    const RULES: ProductionRules = ProductionRules {
        most: 100,
        first: 40,
        growth: 15,
        every_s: 300,
    };

    fn store() -> Store {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        for (account, name) in [("one", "Alice"), ("one", "Berta"), ("two", "Carl")] {
            let user = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(db.create(account, &user).unwrap());
        }
        db
    }

    /// Moves the last count `seconds` into the past.
    fn wait(db: &Store, seconds: i64) {
        let sql = "UPDATE account_production SET counted_at=counted_at-?1";
        db.connection.execute(sql, [seconds]).unwrap();
    }

    #[test]
    fn the_characters_of_an_account_share_their_points() {
        let mut db = store();
        assert_eq!(db.production_points(1, RULES).unwrap(), 40);
        assert_eq!(db.spend_production_points(1, RULES, 30).unwrap(), Some(10));
        assert_eq!(db.spend_production_points(2, RULES, 30).unwrap(), None);
        assert_eq!(db.production_points(2, RULES).unwrap(), 10);
        assert_eq!(db.production_points(3, RULES).unwrap(), 40);
        assert_eq!(db.production_points(99, RULES).unwrap(), 0);
        assert_eq!(db.spend_production_points(99, RULES, 0).unwrap(), None);
    }

    #[test]
    fn points_grow_with_time_up_to_the_most() {
        let mut db = store();
        assert_eq!(db.spend_production_points(1, RULES, 40).unwrap(), Some(0));
        wait(&db, 250);
        assert_eq!(db.production_points(1, RULES).unwrap(), 0);
        // The 250 seconds count toward the next points.
        wait(&db, 100);
        assert_eq!(db.production_points(1, RULES).unwrap(), 15);
        wait(&db, 1_000_000);
        assert_eq!(db.production_points(1, RULES).unwrap(), 100);
        // A clock that is set back takes nothing.
        wait(&db, -1_000_000);
        assert_eq!(db.production_points(1, RULES).unwrap(), 100);
        assert_eq!(db.spend_production_points(1, RULES, 60).unwrap(), Some(40));
        wait(&db, 300);
        assert_eq!(db.production_points(1, RULES).unwrap(), 55);
    }

    #[test]
    fn a_login_does_not_turn_waiting_into_points() {
        let away = ProductionRules {
            every_s: 1_200,
            ..RULES
        };
        let mut db = store();
        assert_eq!(db.spend_production_points(1, RULES, 40).unwrap(), Some(0));
        // Nineteen of twenty minutes away are worth 285 of 300 seconds here.
        wait(&db, 1_140);
        assert_eq!(db.change_production(1, away, RULES.every_s).unwrap(), 0);
        assert_eq!(db.production_points(1, RULES).unwrap(), 0);
        wait(&db, 20);
        assert_eq!(db.production_points(1, RULES).unwrap(), 15);
        // And the other way round.
        wait(&db, 145);
        assert_eq!(db.change_production(1, RULES, away.every_s).unwrap(), 15);
        wait(&db, 560);
        assert_eq!(db.production_points(1, away).unwrap(), 15);
        wait(&db, 60);
        assert_eq!(db.production_points(1, away).unwrap(), 30);
    }
}
