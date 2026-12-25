// SPDX-License-Identifier: AGPL-3.0-only
//! Experience that waits for rested characters: it grows while a character that logged out in a
//! town is away, and doubles what its kills give until it is used up.

use rusqlite::{Connection, OptionalExtension, Result, params};

use crate::Store;

/// Only whole steps of this length count.
const STEP_S: i64 = 1_800;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rest {
    /// The experience that waits, and the most there can be at the level of the character.
    pub points: i64,
    pub most: i64,
}

/// What waits for `owner`, with what has grown since it left, and the present time.
fn grown(db: &Connection, owner: i32) -> Result<Option<(Rest, i64)>> {
    db.prepare_cached(
        "SELECT c.level,c.world_id,c.guard_id,c.section_id,COALESCE(c.last_logout_time,0),
                COALESCE(r.points,0),COALESCE(r.counted_until,0),server_time(),c.created_at_unix
         FROM characters c LEFT JOIN character_rest r ON r.character_id=c.id WHERE c.id=?1",
    )?
    .query_row([owner], |row| {
        let rule = tera_assets::rest_rule(row.get(0)?);
        let place = (row.get(1)?, row.get(2)?, row.get(3)?);
        let (left, points, counted): (i64, i64, i64) = (row.get(4)?, row.get(5)?, row.get(6)?);
        let now: i64 = row.get(7)?;
        // A new character has its creation as last logout, and a town as place.
        let created: i64 = row.get(8)?;
        let steps = if left > created && tera_assets::is_rest_place(place) {
            (now - left.max(counted)).max(0) / STEP_S
        } else {
            0
        };
        let step = (rule.most as f64 * rule.share) as i64;
        let points = points.saturating_add(step.saturating_mul(steps));
        let rest = Rest {
            points: points.min(rule.most),
            most: rule.most,
        };
        Ok((rest, now))
    })
    .optional()
}

impl Store {
    /// The experience that waits for `owner`. While it plays, this is what was left at the last
    /// kill, since the time it was away counts once, in [`Self::begin_after_rest`].
    pub fn rest(&self, owner: i32) -> Result<Rest> {
        Ok(grown(&self.connection, owner)?.map_or_else(Rest::default, |(rest, _)| rest))
    }

    /// Books what has grown while `owner` was away.
    pub fn begin_after_rest(&mut self, owner: i32) -> Result<Rest> {
        let Some((rest, now)) = grown(&self.connection, owner)? else {
            return Ok(Rest::default());
        };
        self.connection.execute(
            "INSERT INTO character_rest (character_id,points,counted_until) VALUES (?1,?2,?3)
             ON CONFLICT(character_id) DO UPDATE
             SET points=excluded.points,counted_until=excluded.counted_until",
            params![owner, rest.points, now],
        )?;
        Ok(rest)
    }

    /// Takes up to `wanted` points and returns how many there were.
    pub fn use_rest(&mut self, owner: i32, wanted: i64) -> Result<i64> {
        let held: Option<i64> = self
            .connection
            .query_row(
                "SELECT points FROM character_rest WHERE character_id=?1",
                [owner],
                |row| row.get(0),
            )
            .optional()?;
        let used = wanted.clamp(0, held.unwrap_or(0));
        if used > 0 {
            self.connection.execute(
                "UPDATE character_rest SET points=points-?2 WHERE character_id=?1",
                params![owner, used],
            )?;
        }
        Ok(used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    const TOWN: (i32, i32, i32) = (1, 24, 183_001);
    const NOW: i64 = 1_800_000_000;

    fn store() -> Store {
        let db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let request = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("one", &request).unwrap());
        db.clock().stop(NOW);
        db
    }

    fn away(db: &Store, seconds: i64, (world, guard, section): (i32, i32, i32), level: i32) {
        db.connection
            .execute(
                "UPDATE characters SET last_logout_time=?1,world_id=?2,guard_id=?3,section_id=?4,
                                       level=?5",
                params![db.clock().now() - seconds, world, guard, section, level],
            )
            .unwrap();
    }

    #[test]
    fn rest_grows_in_towns_by_half_hours_and_is_counted_once() {
        let mut db = store();
        // A new character has never been away.
        db.connection
            .execute(
                "UPDATE characters SET created_at_unix=1,last_logout_time=1",
                [],
            )
            .unwrap();
        assert_eq!(
            db.begin_after_rest(1).unwrap(),
            Rest {
                points: 0,
                most: 419
            }
        );

        db.clock().stop(NOW + 10 * 3_600);
        away(&db, 3 * STEP_S + 100, TOWN, 10);
        // 0.01964 of 9,897 is 194 for each half hour.
        let rested = Rest {
            points: 3 * 194,
            most: 9_897,
        };
        assert_eq!(db.rest(1).unwrap(), rested);
        assert_eq!(db.begin_after_rest(1).unwrap(), rested);
        assert_eq!(db.begin_after_rest(1).unwrap(), rested);

        // Nothing grows in the wild, and nowhere more than fits.
        db.clock().stop(NOW + 20 * 3_600);
        away(&db, 5 * STEP_S, (1, 24, 1), 10);
        assert_eq!(db.begin_after_rest(1).unwrap(), rested);
        db.clock().stop(NOW + 2_000 * 3_600);
        away(&db, 1_000 * 3_600, TOWN, 10);
        assert_eq!(db.begin_after_rest(1).unwrap().points, 9_897);
    }

    #[test]
    fn no_more_is_used_than_waits() {
        let mut db = store();
        assert_eq!(db.use_rest(1, 100).unwrap(), 0);
        db.clock().stop(NOW + 10 * 3_600);
        away(&db, STEP_S, TOWN, 10);
        db.begin_after_rest(1).unwrap();
        assert_eq!(db.use_rest(1, 150).unwrap(), 150);
        assert_eq!(db.use_rest(1, 150).unwrap(), 44);
        assert_eq!(db.use_rest(1, 150).unwrap(), 0);
        assert_eq!(db.use_rest(1, -5).unwrap(), 0);
    }
}
