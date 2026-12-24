// SPDX-License-Identifier: AGPL-3.0-only
//! What characters get at the end of a battleground match.

use rusqlite::{Connection, Result, TransactionBehavior, params};

use crate::{
    NewParcel, ReputationPay, RequestPaid, Store,
    requests::{add_reputation, pay_items},
};

/// What a match changes on the rating of a character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RatingChange {
    pub battleground: i32,
    /// The rating of somebody who has none yet.
    pub first: i32,
    pub change: i32,
}

fn change_rating(connection: &Connection, owner: i32, rating: RatingChange) -> Result<()> {
    connection.execute(
        "INSERT INTO battleground_ratings (character_id,battleground,rating)
         VALUES (?1,?2,MAX(0,?3+?4))
         ON CONFLICT (character_id,battleground) DO UPDATE SET rating=MAX(0,rating+?4)",
        params![owner, rating.battleground, rating.first, rating.change],
    )?;
    Ok(())
}

/// The pay of one player for a match.
pub struct BattlegroundReport<'a> {
    /// The other team, when the match was too small to pay as often as anybody likes.
    pub opponents: &'a [i32],
    /// How many matches a day against the same account pay then.
    pub most: u32,
    /// Days since 1970.
    pub day: i64,
    pub items: &'a [(u32, u32)],
    pub reputation: ReputationPay,
    pub rating: RatingChange,
    /// The mail for items that find no room.
    pub letter: NewParcel<'a>,
}

impl Store {
    /// The battlegrounds `owner` has fought in, with its rating there.
    pub fn battleground_ratings(&self, owner: i32) -> Result<Vec<(i32, i32)>> {
        let mut rows = self.connection.prepare_cached(
            "SELECT battleground,rating FROM battleground_ratings
             WHERE character_id=?1 ORDER BY battleground",
        )?;
        rows.query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Changes the rating of somebody who gets no pay, as a deserter.
    pub fn change_battleground_rating(&mut self, owner: i32, rating: RatingChange) -> Result<()> {
        change_rating(&self.connection, owner, rating)
    }

    /// Pays `owner` for a match, all or nothing. `None` when it has been paid often enough today
    /// for matches against one of the accounts it met, when it met its own account, or when not
    /// even the mail takes the items. The rating changes only with the pay.
    pub fn pay_battleground(
        &mut self,
        owner: i32,
        report: &BattlegroundReport<'_>,
    ) -> Result<Option<RequestPaid>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM battleground_meetings WHERE character_id=?1 AND day<>?2",
            params![owner, report.day],
        )?;
        for opponent in report.opponents {
            let itself: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM characters own JOIN characters other
                                ON own.account_name=other.account_name
                                WHERE own.id=?1 AND other.id=?2)",
                params![owner, opponent],
                |row| row.get(0),
            )?;
            if itself {
                return Ok(None);
            }
            tx.execute(
                "INSERT INTO battleground_meetings (character_id,opponent_account,day,paid)
                 SELECT ?1,account_name,?3,0 FROM characters WHERE id=?2
                 ON CONFLICT DO NOTHING",
                params![owner, opponent, report.day],
            )?;
            let paid: u32 = tx.query_row(
                "SELECT COALESCE(MAX(paid),0) FROM battleground_meetings
                 WHERE character_id=?1
                   AND opponent_account=(SELECT account_name FROM characters WHERE id=?2)",
                params![owner, opponent],
                |row| row.get(0),
            )?;
            if paid >= report.most {
                return Ok(None);
            }
            tx.execute(
                "UPDATE battleground_meetings SET paid=paid+1
                 WHERE character_id=?1
                   AND opponent_account=(SELECT account_name FROM characters WHERE id=?2)",
                params![owner, opponent],
            )?;
        }
        let Some(items) = pay_items(&tx, owner, report.items, &report.letter)? else {
            return Ok(None);
        };
        let reputation = vec![add_reputation(&tx, owner, report.reputation)?];
        change_rating(&tx, owner, report.rating)?;
        tx.commit()?;
        Ok(Some(RequestPaid { items, reputation }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    fn store() -> Store {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        // Boris and Clara belong to the same person.
        for (account, name) in [
            ("a", "Alice"),
            ("b", "Boris"),
            ("b", "Clara"),
            ("d", "Dora"),
        ] {
            let character = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(store.create(account, &character).unwrap());
        }
        store
    }

    fn report(opponents: &[i32], day: i64) -> BattlegroundReport<'_> {
        BattlegroundReport {
            opponents,
            most: 2,
            day,
            items: &[(9368, 4)],
            reputation: ReputationPay {
                reputation: 901,
                points: 13_500,
                most: 30_000,
            },
            rating: RatingChange {
                battleground: 38,
                first: 1_000,
                change: 37,
            },
            letter: NewParcel {
                sender: "Valkyon",
                title: "Reward",
                body: "No room",
                money: 0,
                item_id: 0,
                item_amount: 0,
            },
        }
    }

    #[test]
    fn small_matches_against_one_account_pay_only_so_often_a_day() {
        let mut store = store();
        let mut pays = |opponents: &[i32], day| {
            let paid = store.pay_battleground(1, &report(opponents, day)).unwrap();
            paid.map(|paid| (paid.items.bag, paid.reputation[0].points))
        };
        assert_eq!(pays(&[2], 5), Some((vec![(9368, 4)], 13_500)));
        assert_eq!(pays(&[3], 5).unwrap().1, 27_000, "the other character");
        assert_eq!(pays(&[2], 5), None);
        assert_eq!(pays(&[4, 3], 5), None, "one of them is enough");
        assert_eq!(pays(&[4], 5).unwrap().1, 30_000, "never above the most");
        assert!(pays(&[], 5).is_some(), "a full match always pays");
        let own = store.pay_battleground(2, &report(&[3], 5)).unwrap();
        assert!(own.is_none(), "nobody is paid for beating itself");
        let mut pays = |opponents: &[i32], day| {
            let paid = store.pay_battleground(1, &report(opponents, day)).unwrap();
            paid.is_some()
        };
        assert!(pays(&[2], 6), "a new day");

        // Five matches have paid the first one, none the second.
        assert_eq!(store.battleground_ratings(1).unwrap(), [(38, 1_185)]);
        assert_eq!(store.battleground_ratings(2).unwrap(), []);
        let deserted = RatingChange {
            battleground: 37,
            first: 1_000,
            change: -33,
        };
        store.change_battleground_rating(2, deserted).unwrap();
        store.change_battleground_rating(2, deserted).unwrap();
        assert_eq!(store.battleground_ratings(2).unwrap(), [(37, 934)]);
        let ruined = RatingChange {
            change: -5_000,
            ..deserted
        };
        store.change_battleground_rating(2, ruined).unwrap();
        assert_eq!(store.battleground_ratings(2).unwrap(), [(37, 0)]);
    }
}
