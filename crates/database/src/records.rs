// SPDX-License-Identifier: AGPL-3.0-only
//! The best times of characters in ranked dungeons, by season. Every question reads a bounded part
//! of an index, however many times there are.

use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};

use crate::{
    Store,
    parcels::{NewParcel, mail_copies},
};

/// A ranking: season, dungeon and class, or all classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Board {
    pub season: i32,
    pub continent: i32,
    pub class: Option<i32>,
}

/// A place in a ranking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ranked {
    pub name: String,
    pub class: i32,
    pub time_ms: i64,
}

/// A season of the leaderboards, with its times in Unix seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Season {
    pub number: i32,
    pub began: i64,
    pub ends: i64,
}

impl Store {
    /// The running season. When the last one is over, its best of every class get their prizes by
    /// mail and the next one begins, all at once. Seasons in which the server did not run are not
    /// counted.
    pub fn season(&mut self) -> Result<Season> {
        let length = tera_assets::constant("leaderboard_season_days") as i64 * 86_400;
        let now = self.clock().now();
        let read = |db: &rusqlite::Connection| {
            db.prepare_cached("SELECT number,began FROM leaderboard_season")?
                .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()
        };
        let season = |(number, began): (i32, i64)| Season {
            number,
            began,
            ends: began + length,
        };
        if let Some(known) = read(&self.connection)?.map(season)
            && now < known.ends
        {
            return Ok(known);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let next = match read(&tx)? {
            Some((number, began)) if now >= began + length => {
                pay_season(&tx, number)?;
                (number + 1, now - (now - began) % length)
            }
            Some(known) => known,
            // Times from before seasons ended belong to the first one that does.
            None => (
                tx.query_row(
                    "SELECT COALESCE(MAX(season),1) FROM dungeon_records",
                    [],
                    |row| row.get(0),
                )?,
                now,
            ),
        };
        tx.execute(
            "INSERT INTO leaderboard_season (only_row,number,began) VALUES (0,?1,?2)
             ON CONFLICT(only_row) DO UPDATE SET number=?1,began=?2",
            params![next.0, next.1],
        )?;
        tx.commit()?;
        Ok(season(next))
    }

    /// Notes a time of `owner` and returns whether it is its best one of the season.
    pub fn record_dungeon_time(
        &mut self,
        owner: i32,
        season: i32,
        continent: i32,
        time_ms: i64,
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "INSERT INTO dungeon_records
                (season,continent_id,character_id,class,time_ms,set_at)
             SELECT ?2,?3,id,class,?4,server_time() FROM characters WHERE id=?1
             ON CONFLICT(season,continent_id,character_id) DO UPDATE SET
                class=excluded.class,time_ms=excluded.time_ms,set_at=excluded.set_at
             WHERE excluded.time_ms<time_ms",
            params![owner, season, continent, time_ms],
        )?;
        tx.commit()?;
        Ok(changed == 1)
    }

    /// The first `most` of a ranking. Who had an equal time first is before the others.
    pub fn dungeon_ranking(&self, board: Board, most: u32) -> Result<Vec<Ranked>> {
        let class = board.class.map_or("", |_| "AND r.class=?4");
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT c.name,r.class,r.time_ms FROM dungeon_records r
             JOIN characters c ON c.id=r.character_id
             WHERE r.season=?1 AND r.continent_id=?2 {class}
             ORDER BY r.time_ms,r.set_at,r.character_id LIMIT ?3"
        ))?;
        let mut rows = match board.class {
            Some(class) => query.query(params![board.season, board.continent, most, class])?,
            None => query.query(params![board.season, board.continent, most])?,
        };
        let mut ranking = Vec::new();
        while let Some(row) = rows.next()? {
            ranking.push(Ranked {
                name: row.get(0)?,
                class: row.get(1)?,
                time_ms: row.get(2)?,
            });
        }
        Ok(ranking)
    }

    /// The place of `owner` in a ranking, from 1 on, and its time. `None` without a time, in the
    /// ranking of another class, and behind the first `most`.
    pub fn dungeon_rank(&self, owner: i32, board: Board, most: u32) -> Result<Option<(u32, i64)>> {
        let own: Option<(i64, i64, i32)> = self
            .connection
            .prepare_cached(
                "SELECT time_ms,set_at,class FROM dungeon_records
                 WHERE season=?1 AND continent_id=?2 AND character_id=?3",
            )?
            .query_row(params![board.season, board.continent, owner], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        let Some((time, set_at, class)) = own else {
            return Ok(None);
        };
        if board.class.is_some_and(|wanted| wanted != class) {
            return Ok(None);
        }
        let of_class = board.class.map_or("", |_| "AND class=?7");
        let mut query = self.connection.prepare_cached(&format!(
            "SELECT COUNT(*) FROM (SELECT 1 FROM dungeon_records
             WHERE season=?1 AND continent_id=?2 {of_class}
               AND (time_ms,set_at,character_id)<(?3,?4,?5) LIMIT ?6)"
        ))?;
        let (season, continent) = (board.season, board.continent);
        let before: u32 = match board.class {
            Some(class) => query.query_row(
                params![season, continent, time, set_at, owner, most, class],
                |row| row.get(0),
            )?,
            None => query.query_row(
                params![season, continent, time, set_at, owner, most],
                |row| row.get(0),
            )?,
        };
        Ok((before < most).then_some((before + 1, time)))
    }
}

/// Mails the prizes of `season` to the best of every class.
fn pay_season(tx: &Transaction<'_>, season: i32) -> Result<()> {
    let mut places = tx.prepare(
        "SELECT character_id FROM dungeon_records
         WHERE season=?1 AND continent_id=?2 AND class=?3
         ORDER BY time_ms,set_at,character_id LIMIT ?4 OFFSET ?5",
    )?;
    for prize in tera_assets::leaderboard_prizes() {
        let title = format!("@Leaderboards:{}", prize.title);
        let letter = NewParcel {
            sender: "@Leaderboards:3001",
            title: &title,
            body: "@Leaderboards:3003",
            money: 0,
            item_id: 0,
            item_amount: 0,
        };
        for class in 0..13 {
            let (before, many) = (prize.from - 1, prize.to + 1 - prize.from);
            let who = places
                .query_map(params![season, prize.content, class, many, before], |row| {
                    row.get::<_, i32>(0)
                })?;
            for owner in who.collect::<Result<Vec<_>>>()? {
                mail_copies(tx, owner, &letter, &prize.items)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    fn store(classes: &[i32]) -> Store {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        for (index, &class) in classes.iter().enumerate() {
            let user = C_CREATE_USER {
                Name: format!("Player{}", char::from(b'a' + index as u8)),
                Class: class,
                ..Default::default()
            };
            assert!(store.create(&format!("account{index}"), &user).unwrap());
        }
        store.clock().stop(1_000);
        store
    }

    fn board(class: Option<i32>) -> Board {
        Board {
            season: 1,
            continent: 9982,
            class,
        }
    }

    #[test]
    fn a_ranking_holds_the_best_time_of_each_character() {
        let mut store = store(&[0, 1, 0]);
        for (owner, time, best) in [(1, 9_000, true), (2, 8_000, true), (1, 9_500, false)] {
            let noted = store.record_dungeon_time(owner, 1, 9982, time);
            assert_eq!(noted.unwrap(), best);
        }
        assert!(store.record_dungeon_time(1, 1, 9982, 8_000).unwrap());
        store.clock().stop(2_000);
        assert!(store.record_dungeon_time(3, 1, 9982, 8_000).unwrap());
        assert!(store.record_dungeon_time(3, 2, 9982, 10).unwrap());
        assert!(store.record_dungeon_time(3, 1, 3126, 10).unwrap());
        assert!(!store.record_dungeon_time(99, 1, 9982, 10).unwrap());
        let names = |store: &Store, board, most| {
            let ranking = store.dungeon_ranking(board, most).unwrap();
            ranking.into_iter().map(|one| one.name).collect::<Vec<_>>()
        };
        // Equal times: who had it first, then the older character.
        assert_eq!(
            names(&store, board(None), 9),
            ["Playera", "Playerb", "Playerc"]
        );
        assert_eq!(names(&store, board(Some(0)), 9), ["Playera", "Playerc"]);
        assert_eq!(names(&store, board(None), 1), ["Playera"]);
        let rank = |owner, board, most| store.dungeon_rank(owner, board, most).unwrap();
        assert_eq!(rank(3, board(None), 9), Some((3, 8_000)));
        assert_eq!(rank(3, board(Some(0)), 9), Some((2, 8_000)));
        assert_eq!(rank(3, board(None), 2), None, "too far behind");
        assert_eq!(rank(2, board(Some(0)), 9), None, "another class");
        assert_eq!(rank(99, board(None), 9), None);
    }

    #[test]
    fn a_season_ends_after_four_weeks_and_pays_its_best_once() {
        const DAY: i64 = 86_400;
        let mut store = store(&[0, 0, 1]);
        let first = store.season().unwrap();
        assert_eq!(
            (first.number, first.began, first.ends),
            (1, 1_000, 1_000 + 28 * DAY)
        );
        for (owner, time) in [(1, 9_000), (2, 8_000), (3, 9_500)] {
            store.record_dungeon_time(owner, 1, 9982, time).unwrap();
        }
        let paid = |store: &Store| -> Vec<(i32, i64, i64)> {
            let sql = "SELECT character_id,item_id,SUM(amount) FROM inventory_items
                 WHERE item_id IN (98649,98650,98651) GROUP BY 1,2 ORDER BY 1,2";
            let mut query = store.connection.prepare(sql).unwrap();
            let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
            rows.unwrap().map(Result::unwrap).collect()
        };
        store.clock().stop(first.ends - 1);
        assert_eq!(store.season().unwrap(), first);
        assert_eq!(paid(&store), []);
        // The best of each class, and the second one of a class, ten days late.
        store.clock().stop(first.ends + 38 * DAY);
        let second = store.season().unwrap();
        assert_eq!((second.number, second.began), (2, first.ends + 28 * DAY));
        let prizes = [
            (1, 98_649, 10),
            (1, 98_650, 1),
            (2, 98_649, 15),
            (2, 98_651, 1),
            (3, 98_649, 15),
            (3, 98_651, 1),
        ];
        assert_eq!(paid(&store), prizes);
        assert_eq!(store.season().unwrap(), second);
        assert_eq!(paid(&store), prizes);
    }

    #[test]
    fn rankings_read_an_index_and_not_the_table() {
        let store = store(&[0]);
        for (class, order) in [
            ("", "time_ms,set_at,character_id"),
            ("AND class=0", "time_ms,set_at,character_id"),
        ] {
            let sql = format!(
                "EXPLAIN QUERY PLAN SELECT * FROM dungeon_records
                 WHERE season=1 AND continent_id=9982 {class} ORDER BY {order} LIMIT 100"
            );
            let mut query = store.connection.prepare(&sql).unwrap();
            let plan = query.query_map([], |row| row.get::<_, String>(3)).unwrap();
            let plan = plan.map(Result::unwrap).collect::<Vec<_>>().join("; ");
            assert!(plan.contains("idx_dungeon_records"), "{plan}");
            assert!(!plan.contains("SCAN") && !plan.contains("B-TREE"), "{plan}");
        }
    }
}
