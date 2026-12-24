// SPDX-License-Identifier: AGPL-3.0-only
//! Presents for accounts: one for each day they come, and one for players who were away for long.
//! Both belong to the account, so neither more characters nor a second session bring more of them.
//! All of them go by mail, for which a full bag is no obstacle.

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use crate::{
    Store,
    parcels::{NewParcel, mail_copies},
};

/// The accumulated logins of an account on one day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoginRewards {
    /// The presents of this round it has.
    pub claimed: u32,
    /// Today's is one of them.
    pub today: bool,
}

impl LoginRewards {
    /// The number of today's present, from 1 on.
    pub fn number(self) -> u32 {
        self.claimed + u32::from(!self.today)
    }
}

/// The logins of `account` on `day`, in rounds of `days`. A day the clock had run ahead to counts
/// as today: it brings nothing again, and does not hold up the days to come.
fn read(db: &Connection, account: &str, day: i64, days: u32) -> Result<LoginRewards> {
    let found: Option<(u32, i64)> = db
        .prepare_cached("SELECT claimed,last_day FROM account_login_rewards WHERE account_name=?1")?
        .query_row([account], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((claimed, last)) = found else {
        return Ok(LoginRewards::default());
    };
    if last > day {
        db.prepare_cached("UPDATE account_login_rewards SET last_day=?2 WHERE account_name=?1")?
            .execute(params![account, day])?;
    }
    let today = last >= day;
    let over = !today && claimed >= days;
    Ok(LoginRewards {
        claimed: if over { 0 } else { claimed.min(days) },
        today,
    })
}

fn account(db: &Connection, owner: i32) -> Result<Option<String>> {
    db.prepare_cached("SELECT account_name FROM characters WHERE id=?1")?
        .query_row([owner], |row| row.get(0))
        .optional()
}

impl Store {
    /// The accumulated logins of the account of `owner` on `day`, in rounds of `days`.
    pub fn login_rewards(&self, owner: i32, day: i64, days: u32) -> Result<LoginRewards> {
        match account(&self.connection, owner)? {
            Some(account) => read(&self.connection, &account, day, days),
            None => Ok(LoginRewards::default()),
        }
    }

    /// Mails `owner` the present its account gets on `day`, which `present` tells by its number.
    /// `None` when the account has it already or there is none.
    pub fn claim_login_reward(
        &mut self,
        owner: i32,
        (day, days): (i64, u32),
        letter: &NewParcel<'_>,
        present: impl FnOnce(u32) -> Option<(u32, u32)>,
    ) -> Result<Option<LoginRewards>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(account) = account(&tx, owner)? else {
            return Ok(None);
        };
        let state = read(&tx, &account, day, days)?;
        if state.today {
            // `read` may have set the day right.
            tx.commit()?;
            return Ok(None);
        }
        let mailed = match present(state.number()) {
            Some(item) => mail_copies(&tx, owner, letter, &[item])?,
            None => false,
        };
        if !mailed {
            return Ok(None);
        }
        let claimed = state.number();
        tx.execute(
            "INSERT INTO account_login_rewards (account_name,claimed,last_day) VALUES (?1,?2,?3)
             ON CONFLICT(account_name) DO UPDATE SET claimed=?2,last_day=?3",
            params![account, claimed, day],
        )?;
        tx.commit()?;
        Ok(Some(LoginRewards {
            claimed,
            today: true,
        }))
    }

    /// Notes that the account of `owner` comes into the world. It is a returning one when it was
    /// away for `away_s` seconds, and has its gift for `open_s` seconds from then on. Returns
    /// whether the gift waits.
    pub fn account_comes(&mut self, owner: i32, away_s: i64, open_s: i64) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(account) = account(&tx, owner)? else {
            return Ok(false);
        };
        let returned: Option<i64> = tx.query_row(
            "INSERT INTO account_visits (account_name,last_seen) VALUES (?1,server_time())
             ON CONFLICT(account_name) DO UPDATE SET
                returned_at=CASE WHEN server_time()-last_seen>=?2 THEN server_time()
                    WHEN server_time()-returned_at BETWEEN 0 AND ?3 THEN returned_at END,
                last_seen=server_time()
             RETURNING returned_at",
            params![account, away_s, open_s],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(returned.is_some())
    }

    /// Notes that the account of `owner` leaves the world.
    pub fn account_leaves(&self, owner: i32) -> Result<()> {
        self.connection.execute(
            "UPDATE account_visits SET last_seen=server_time()
             WHERE account_name=(SELECT account_name FROM characters WHERE id=?1)",
            [owner],
        )?;
        Ok(())
    }

    /// Mails `owner` the gift that waits for its account. `false` when none does.
    pub fn claim_return_gift(
        &mut self,
        owner: i32,
        open_s: i64,
        letter: &NewParcel<'_>,
        gift: (u32, u32),
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let waited = tx.execute(
            "UPDATE account_visits SET returned_at=NULL
             WHERE account_name=(SELECT account_name FROM characters WHERE id=?1)
               AND server_time()-returned_at BETWEEN 0 AND ?2",
            params![owner, open_s],
        )?;
        let given = waited == 1 && mail_copies(&tx, owner, letter, &[gift])?;
        if given {
            tx.commit()?;
        }
        Ok(given)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    const LETTER: NewParcel<'static> = NewParcel {
        sender: "Admin",
        title: "Present",
        body: "",
        money: 0,
        item_id: 0,
        item_amount: 0,
    };
    const DAY: i64 = 86_400;

    /// Characters 1 and 2 of one account, and 3 of another.
    fn store() -> Store {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        for (account, name) in [("one", "Alice"), ("one", "Anna"), ("two", "Boris")] {
            let user = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(store.create(account, &user).unwrap());
        }
        store.clock().stop(1_000 * DAY);
        store
    }

    fn claim(store: &mut Store, owner: i32, day: i64) -> Option<u32> {
        let present = |number| Some((100 + number, 1));
        let claimed = store.claim_login_reward(owner, (day, 3), &LETTER, present);
        claimed.unwrap().map(|state| state.claimed)
    }

    #[test]
    fn an_account_gets_one_present_a_day_whichever_character_asks() {
        let mut store = store();
        assert_eq!(claim(&mut store, 1, 10), Some(1));
        assert_eq!(claim(&mut store, 1, 10), None);
        assert_eq!(claim(&mut store, 2, 10), None);
        assert_eq!(claim(&mut store, 3, 10), Some(1));
        // Days without a visit do not count, and after the last present the round begins again.
        assert_eq!(claim(&mut store, 2, 15), Some(2));
        assert_eq!(claim(&mut store, 1, 16), Some(3));
        let state = store.login_rewards(2, 16, 3).unwrap();
        assert_eq!((state.claimed, state.today), (3, true));
        assert_eq!(store.login_rewards(2, 17, 3).unwrap().number(), 1);
        assert_eq!(claim(&mut store, 1, 17), Some(1));
        let mails = |owner| crate::parcels::waiting_parcels(&store.connection, owner).unwrap();
        assert_eq!([mails(1), mails(2), mails(3)], [3, 1, 1]);
    }

    #[test]
    fn a_clock_that_jumps_gives_no_present_twice_and_holds_none_up() {
        let mut store = store();
        assert_eq!(claim(&mut store, 1, 400), Some(1));
        assert_eq!(claim(&mut store, 1, 10), None);
        assert_eq!(claim(&mut store, 1, 10), None);
        assert_eq!(claim(&mut store, 1, 11), Some(2));
    }

    #[test]
    fn a_present_that_cannot_be_mailed_is_not_used_up() {
        let mut store = store();
        for broken in [None, Some((0, 1)), Some((7, 0))] {
            let claimed = store.claim_login_reward(1, (10, 3), &LETTER, |_| broken);
            assert_eq!(claimed.unwrap(), None);
        }
        assert_eq!(claim(&mut store, 1, 10), Some(1));
    }

    #[test]
    fn who_was_away_for_long_gets_one_gift_for_the_account() {
        let mut store = store();
        let clock = store.clock();
        let (away, open) = (30 * DAY, 30 * DAY);
        let gift = |store: &mut Store, owner| {
            let given = store.claim_return_gift(owner, open, &LETTER, (2230, 1));
            given.unwrap()
        };
        assert!(!store.account_comes(1, away, open).unwrap(), "a new one");
        clock.stop(1_010 * DAY);
        store.account_leaves(1).unwrap();
        clock.stop(1_040 * DAY - 1);
        assert!(!store.account_comes(2, away, open).unwrap(), "not long");
        assert!(!gift(&mut store, 2));

        clock.stop(1_080 * DAY);
        assert!(store.account_comes(2, away, open).unwrap());
        assert!(store.account_comes(1, away, open).unwrap(), "still open");
        assert!(!gift(&mut store, 3), "somebody else");
        assert!(gift(&mut store, 1));
        assert!(!gift(&mut store, 1) && !gift(&mut store, 2));
        assert!(!store.account_comes(2, away, open).unwrap());

        // Nobody can collect it for ever.
        clock.stop(1_120 * DAY);
        assert!(store.account_comes(1, away, open).unwrap());
        clock.stop(1_135 * DAY);
        assert!(store.account_comes(1, away, open).unwrap());
        clock.stop(1_151 * DAY);
        assert!(!gift(&mut store, 1));
        assert!(!store.account_comes(1, away, open).unwrap());
    }
}
