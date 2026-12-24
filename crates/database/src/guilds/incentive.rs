// SPDX-License-Identifier: AGPL-3.0-only
//! Funds a guild shares out to its members as gold. The rights, the size of the guild, the time
//! since the last time and the funds are those of the moment of paying, and the funds leave the
//! guild in the transaction that mails the gold.

use std::{collections::HashMap, ops::RangeInclusive};

use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

use super::{GuildAnswer, GuildEvent, GuildRefusal, led_guild, log, note};
use crate::{
    Store,
    parcels::{NewParcel, insert_parcel},
};

const DAY_S: i64 = 86_400;

/// How a guild may share out its funds.
#[derive(Clone, Copy, Debug)]
pub struct IncentiveRules {
    /// The days between two times.
    pub days: i64,
    /// What is lost on the way.
    pub fee_percent: i64,
    /// The parts of the leader and of every other account.
    pub leader_shares: i64,
    pub member_shares: i64,
    /// What one of the funds is worth.
    pub fund_copper: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incentive {
    pub guild: i32,
    /// The funds that are left.
    pub funds: i64,
    /// Who got a mail, and the money in it.
    pub paid: Vec<(i32, i64)>,
}

/// Why nothing was shared out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IncentiveRefusal {
    /// Only the leader may.
    NoAuthority,
    TooSoon,
    /// A guild of this size may not share out so much or so little.
    Rate,
    NoFunds,
}

impl Store {
    /// The guild `leader` leads, and its funds.
    pub fn guild_funds(&self, leader: i32) -> Result<GuildAnswer<(i32, i64)>> {
        let Some(guild) = led_guild(&self.connection, leader)? else {
            return Ok(Err(GuildRefusal::NoAuthority));
        };
        let sql = "SELECT funds FROM guilds WHERE id = ?1";
        let funds = self.connection.query_row(sql, [guild], |row| row.get(0))?;
        Ok(Ok((guild, funds)))
    }

    /// Shares out `percent` of the funds of the guild `leader` leads, as mails like `letter`: one
    /// for every account, to its member that is in the world or was so last. `allowed` tells the
    /// percentages for a guild with so many accounts.
    pub fn share_guild_funds(
        &mut self,
        leader: i32,
        percent: i64,
        rules: IncentiveRules,
        allowed: impl FnOnce(usize) -> RangeInclusive<i64>,
        letter: &NewParcel<'_>,
        now: i64,
    ) -> Result<std::result::Result<Incentive, IncentiveRefusal>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(IncentiveRefusal::NoAuthority));
        };
        let last: Option<i64> = tx
            .query_row(
                "SELECT paid_at FROM guild_incentives WHERE guild_id = ?1",
                [guild],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(last) = last.filter(|last| now < last + rules.days * DAY_S) {
            // A clock that had run ahead keeps nobody waiting for longer.
            if last > now {
                tx.execute(
                    "UPDATE guild_incentives SET paid_at = ?2 WHERE guild_id = ?1",
                    params![guild, now],
                )?;
                tx.commit()?;
            }
            return Ok(Err(IncentiveRefusal::TooSoon));
        }

        // The member of each account that gets the mail.
        let members: Vec<(i32, String, i64)> = tx
            .prepare_cached(
                "SELECT c.id, c.account_name, c.last_logout_time
                 FROM guild_members m JOIN characters c ON c.id = m.character_id
                 WHERE m.guild_id = ?1 ORDER BY c.id",
            )?
            .query_map([guild], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_>>()?;
        let mut latest: HashMap<&str, ((bool, bool, i64), i32)> = HashMap::new();
        for (id, account, logout) in &members {
            let seen = (*id == leader, self.selected_ids.contains(id), *logout);
            let known = latest.entry(account).or_insert((seen, *id));
            if seen > known.0 {
                *known = (seen, *id);
            }
        }
        if !allowed(latest.len()).contains(&percent) {
            return Ok(Err(IncentiveRefusal::Rate));
        }

        let funds: i64 =
            tx.query_row("SELECT funds FROM guilds WHERE id = ?1", [guild], |row| {
                row.get(0)
            })?;
        let amount = funds.max(0) / 100 * percent + funds.max(0) % 100 * percent / 100;
        let gold = amount
            .saturating_mul(rules.fund_copper)
            .saturating_div(100)
            .saturating_mul(100 - rules.fee_percent);
        let shares = |id: i32| match id == leader {
            true => rules.leader_shares,
            false => rules.member_shares,
        };
        let mut receivers: Vec<i32> = latest.values().map(|one| one.1).collect();
        receivers.sort_unstable();
        // What does not divide evenly is lost.
        let share = gold / receivers.iter().map(|&id| shares(id)).sum::<i64>().max(1);
        if amount < 1 || share < 1 {
            return Ok(Err(IncentiveRefusal::NoFunds));
        }
        let mut paid = Vec::new();
        for id in receivers {
            let money = share * shares(id);
            insert_parcel(&tx, id, &NewParcel { money, ..*letter })?;
            paid.push((id, money));
        }
        let funds = tx.query_row(
            "UPDATE guilds SET funds = funds - ?2 WHERE id = ?1 RETURNING funds",
            params![guild, amount],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO guild_incentives (guild_id, paid_at) VALUES (?1, ?2)
             ON CONFLICT(guild_id) DO UPDATE SET paid_at = excluded.paid_at",
            params![guild, now],
        )?;
        let name = log::name(&tx, leader)?;
        note(&tx, guild, GuildEvent::Incentive, leader, [&name, ""])?;
        tx.commit()?;
        Ok(Ok(Incentive { guild, funds, paid }))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{LIMITS, NOW, founded, store};
    use super::*;

    const RULES: IncentiveRules = IncentiveRules {
        days: 7,
        fee_percent: 20,
        leader_shares: 5,
        member_shares: 1,
        fund_copper: 10_000,
    };
    const LETTER: NewParcel<'static> = NewParcel {
        sender: "Hero1",
        title: "Funds",
        body: "",
        money: 0,
        item_id: 0,
        item_amount: 0,
    };
    const WEEK: i64 = 7 * DAY_S;

    fn share(
        db: &mut Store,
        who: i32,
        percent: i64,
        now: i64,
    ) -> std::result::Result<Incentive, IncentiveRefusal> {
        let allowed = |_| 10..=30;
        let shared = db.share_guild_funds(who, percent, RULES, allowed, &LETTER, now);
        shared.unwrap()
    }

    fn fund(db: &Store, guild: i32, funds: i64) {
        let sql = "UPDATE guilds SET funds = ?2 WHERE id = ?1";
        db.connection.execute(sql, params![guild, funds]).unwrap();
    }

    fn mailed(db: &Store) -> i64 {
        let sql = "SELECT COALESCE(SUM(money), 0) FROM character_parcels";
        db.connection.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    /// Hero 1 leads and hero 2 follows; 3 joins, and 5 and 6 are on the account of 1.
    fn guild_of_four(db: &mut Store) -> i32 {
        let guild = founded(db);
        for hero in [3, 5] {
            db.join_guild(hero, guild, false, LIMITS, NOW)
                .unwrap()
                .unwrap();
        }
        guild
    }

    #[test]
    fn every_account_gets_one_part_and_the_leader_five() {
        let mut db = store();
        let guild = guild_of_four(&mut db);
        fund(&db, guild, 1_001);
        // 300 funds, 2,400,000 copper without the fee, seven parts.
        let shared = share(&mut db, 1, 30, NOW).unwrap();
        assert_eq!(shared.funds, 701);
        let part = 2_400_000 / 7;
        assert_eq!(shared.paid, [(1, 5 * part), (2, part), (3, part)]);
        assert_eq!(mailed(&db), 7 * part);
        assert!(mailed(&db) <= 300 * RULES.fund_copper * 80 / 100);
        let log = db.guild_log(guild, 1, 1).unwrap().0;
        assert_eq!(
            (log[0].event, log[0].by.as_str()),
            (GuildEvent::Incentive, "Hero1")
        );
    }

    #[test]
    fn it_happens_once_a_week_whatever_the_clock_does() {
        let mut db = store();
        let guild = founded(&mut db);
        fund(&db, guild, 1_000);
        assert_eq!(share(&mut db, 1, 10, NOW).unwrap().funds, 900);
        let before = mailed(&db);
        for now in [NOW, NOW + WEEK - 1] {
            assert_eq!(share(&mut db, 1, 10, now), Err(IncentiveRefusal::TooSoon));
        }
        assert_eq!(
            (mailed(&db), db.guild_funds(1).unwrap()),
            (before, Ok((guild, 900)))
        );
        assert_eq!(share(&mut db, 1, 10, NOW + 50 * WEEK).unwrap().funds, 810);
        // The clock is right again: a week from now on, not fifty.
        let now = NOW + 2 * WEEK;
        assert_eq!(share(&mut db, 1, 10, now), Err(IncentiveRefusal::TooSoon));
        assert_eq!(share(&mut db, 1, 10, now + WEEK).unwrap().funds, 729);
    }

    #[test]
    fn a_refused_one_costs_nothing() {
        let mut db = store();
        let guild = founded(&mut db);
        use IncentiveRefusal::*;
        assert_eq!(share(&mut db, 1, 10, NOW), Err(NoFunds));
        fund(&db, guild, 9);
        assert_eq!(share(&mut db, 1, 10, NOW), Err(NoFunds), "less than one");
        fund(&db, guild, 1_000);
        for percent in [i64::MIN, -10, 0, 9, 31, i64::MAX] {
            assert_eq!(share(&mut db, 1, percent, NOW), Err(Rate));
        }
        for who in [2, 4, 99] {
            assert_eq!(share(&mut db, who, 10, NOW), Err(NoAuthority));
            assert!(db.guild_funds(who).unwrap().is_err());
        }
        assert_eq!(db.guild_funds(1).unwrap(), Ok((guild, 1_000)));
        assert_eq!(mailed(&db), 0);
        // Whoever has handed the guild on has no say any more, at once.
        db.change_guild_leader(1, "Hero2").unwrap().unwrap();
        assert_eq!(share(&mut db, 1, 10, NOW), Err(NoAuthority));
        assert_eq!(share(&mut db, 2, 10, NOW).unwrap().paid[0].0, 1);
    }

    #[test]
    fn the_mail_goes_to_the_member_an_account_plays() {
        let mut db = store();
        let guild = founded(&mut db);
        for hero in [5, 6] {
            db.join_guild(hero, guild, false, LIMITS, NOW)
                .unwrap()
                .unwrap();
        }
        fund(&db, guild, 1_000_000);
        // Hero 2 leads now; 1, 5 and 6 are one account, and 5 was in the world last.
        db.change_guild_leader(1, "Hero2").unwrap().unwrap();
        db.connection
            .execute("UPDATE characters SET last_logout_time = id % 6", [])
            .unwrap();
        let paid = |db: &mut Store, now| -> Vec<i32> {
            let paid = share(db, 2, 10, now).unwrap().paid;
            paid.into_iter().map(|one| one.0).collect()
        };
        assert_eq!(paid(&mut db, NOW), [2, 5]);
        // One that is in the world comes before all others.
        db.selected_ids.insert(6);
        assert_eq!(paid(&mut db, NOW + WEEK), [2, 6]);
    }
}
