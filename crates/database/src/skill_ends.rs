// SPDX-License-Identifier: AGPL-3.0-only
//! Skills an item teaches for some days. The time runs on whether the character plays or not.

use crate::{
    Store,
    inventory::{changes::consume_inventory_item, lifetimes::GRACE_S},
};
use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

/// What using a skill item did. The item is used up by a lesson only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkillLesson {
    Learned,
    /// The character has the skill for longer now.
    Extended,
    /// The character has the skill already: for good, or for some days while the item teaches it
    /// for good. The item stays.
    Known,
    /// The item is gone.
    Refused,
}

impl Store {
    /// Uses up one `item` (the stack `db_id`, if given) that teaches `skill`, for so many
    /// `seconds` or for good.
    pub fn learn_from_item(
        &mut self,
        owner: i32,
        item: u32,
        db_id: Option<i64>,
        skill: u64,
        seconds: Option<i64>,
    ) -> Result<SkillLesson> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let skill = skill as i64;
        let known: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM character_learned_skills
             WHERE character_id=?1 AND skill_id=?2)",
            params![owner, skill],
            |row| row.get(0),
        )?;
        let end: Option<i64> = tx
            .query_row(
                "SELECT ends_at FROM skill_ends WHERE character_id=?1 AND skill_id=?2",
                params![owner, skill],
                |row| row.get(0),
            )
            .optional()?;
        if known && (end.is_none() || seconds.is_none()) {
            return Ok(SkillLesson::Known);
        }
        if !consume_inventory_item(&tx, owner, item, db_id)? {
            return Ok(SkillLesson::Refused);
        }
        tx.execute(
            "INSERT OR IGNORE INTO character_learned_skills(character_id,skill_id) VALUES (?1,?2)",
            params![owner, skill],
        )?;
        if let Some(seconds) = seconds {
            tx.execute(
                "INSERT INTO skill_ends(character_id,skill_id,ends_at)
                 VALUES (?1,?2,server_time()+?3)
                 ON CONFLICT(character_id,skill_id) DO UPDATE
                 SET ends_at=MAX(ends_at,server_time())+?3",
                params![owner, skill, seconds],
            )?;
        }
        tx.commit()?;
        Ok(if known {
            SkillLesson::Extended
        } else {
            SkillLesson::Learned
        })
    }

    /// The skills of `owner` that end, each with its end in Unix seconds, the next one first.
    pub fn skill_ends(&self, owner: i32) -> Result<Vec<(u64, i64)>> {
        self.connection
            .prepare_cached(
                "SELECT skill_id,ends_at FROM skill_ends WHERE character_id=?1
                 ORDER BY ends_at,skill_id",
            )?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Makes `owner` forget the skills that have ended, and returns them.
    pub fn end_skills(&mut self, owner: i32) -> Result<Vec<u64>> {
        let now = self.clock.now();
        let mut ended = self.skill_ends(owner)?;
        ended.retain(|&(_, ends_at)| ends_at <= now);
        if ended.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // They are kept for a while, like ended items. Their ends go with them.
        for &(skill, ends_at) in &ended {
            tx.execute(
                "INSERT OR REPLACE INTO ended_skills(character_id,skill_id,ends_at,ran_at)
                 VALUES (?1,?2,?3,server_ran())",
                params![owner, skill as i64, ends_at],
            )?;
            tx.execute(
                "DELETE FROM character_learned_skills WHERE character_id=?1 AND skill_id=?2",
                params![owner, skill as i64],
            )?;
        }
        tx.commit()?;
        Ok(ended.into_iter().map(|(skill, _)| skill).collect())
    }

    /// The skills `owner` has lost that way and that are still kept, with their ends.
    pub fn ended_skills(&self, owner: i32) -> Result<Vec<(u64, i64)>> {
        self.connection
            .prepare_cached(
                "SELECT skill_id,ends_at FROM ended_skills WHERE character_id=?1
                 ORDER BY ends_at DESC,skill_id",
            )?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Teaches `owner` ended skills again, `only` one or all: until their end if that lies ahead
    /// again, otherwise for a week. One learned again meanwhile stays as it is. Returns how many
    /// came back.
    pub fn return_ended_skills(&mut self, owner: i32, only: Option<u64>) -> Result<usize> {
        let mut ended = self.ended_skills(owner)?;
        ended.retain(|&(skill, _)| only.is_none_or(|only| only == skill));
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut back = 0;
        for (skill, ends_at) in ended {
            let skill = skill as i64;
            let learned = tx.execute(
                "INSERT OR IGNORE INTO character_learned_skills(character_id,skill_id)
                 VALUES (?1,?2)",
                params![owner, skill],
            )?;
            if learned == 1 {
                tx.execute(
                    "INSERT INTO skill_ends(character_id,skill_id,ends_at)
                     VALUES (?1,?2,IIF(?3>server_time(),?3,server_time()+?4))",
                    params![owner, skill, ends_at, GRACE_S],
                )?;
            }
            tx.execute(
                "DELETE FROM ended_skills WHERE character_id=?1 AND skill_id=?2",
                params![owner, skill],
            )?;
            back += learned;
        }
        tx.commit()?;
        Ok(back)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    #[test]
    fn a_skill_for_some_days_is_extended_and_forgotten() {
        const WEEK_BOOK: u32 = 650;
        const BOOK: u32 = 651;
        const RIDING: u64 = 111202;
        const WEEK: i64 = 7 * 86_400;
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("one", &user).unwrap());
        db.clock().stop(1_000);
        db.exchange(1, &[(WEEK_BOOK, 3), (BOOK, 2)], 0)
            .unwrap()
            .unwrap();
        let week = |db: &mut Store| {
            db.learn_from_item(1, WEEK_BOOK, None, RIDING, Some(WEEK))
                .unwrap()
        };
        assert_eq!(week(&mut db), SkillLesson::Learned);
        db.clock().stop(5_000);
        assert_eq!(week(&mut db), SkillLesson::Extended);
        assert_eq!(db.skill_ends(1).unwrap(), [(RIDING, 1_000 + 2 * WEEK)]);
        let for_good = |db: &mut Store| db.learn_from_item(1, BOOK, None, RIDING, None).unwrap();
        assert_eq!(for_good(&mut db), SkillLesson::Known);
        assert_eq!(db.amount_in_bag(1, BOOK).unwrap(), 2);

        db.clock().stop(999 + 2 * WEEK);
        assert!(db.end_skills(1).unwrap().is_empty());
        db.clock().stop(1_000 + 2 * WEEK);
        assert_eq!(db.end_skills(1).unwrap(), [RIDING]);
        assert!(db.learned_skills(1).unwrap().is_empty());
        assert!(db.skill_ends(1).unwrap().is_empty());

        // It is kept, and comes back for a week, or until its end once the clock is right.
        assert_eq!(db.ended_skills(1).unwrap(), [(RIDING, 1_000 + 2 * WEEK)]);
        assert_eq!(db.return_ended_skills(1, Some(RIDING + 1)).unwrap(), 0);
        assert_eq!(db.return_ended_skills(1, Some(RIDING)).unwrap(), 1);
        assert_eq!(db.skill_ends(1).unwrap(), [(RIDING, 1_000 + 3 * WEEK)]);
        db.clock().stop(1_000 + 3 * WEEK);
        assert_eq!(db.end_skills(1).unwrap(), [RIDING]);
        db.clock().stop(1_500);
        assert_eq!(db.return_ended_skills(1, None).unwrap(), 1);
        assert_eq!(db.skill_ends(1).unwrap(), [(RIDING, 1_000 + 3 * WEEK)]);
        assert!(db.ended_skills(1).unwrap().is_empty());
        db.clock().stop(1_000 + 3 * WEEK);
        assert_eq!(db.end_skills(1).unwrap(), [RIDING]);

        // Learned for good, it has no end, and a week adds none.
        assert_eq!(for_good(&mut db), SkillLesson::Learned);
        assert_eq!(week(&mut db), SkillLesson::Known);
        assert_eq!(db.amount_in_bag(1, WEEK_BOOK).unwrap(), 1);
        db.clock().stop(i64::MAX / 2);
        assert!(db.end_skills(1).unwrap().is_empty());
    }
}
