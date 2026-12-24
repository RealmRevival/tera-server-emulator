// SPDX-License-Identifier: AGPL-3.0-only
//! What makes a guild grow: the experience its members bring, their contribution, and the skills
//! it learns with the points of its levels.

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};
use tera_assets::constant;

use super::led_guild;
use crate::Store;

const DAY_SECONDS: i64 = 86_400;
/// 1970-01-01 was a Thursday, three days after a Monday.
const EPOCH_WEEKDAY: i64 = 3;
/// Reapers begin at a higher level than others.
const REAPER: i32 = 8;

/// The week at `now`. Weeks begin on Monday, 0:00 UTC.
pub(super) fn week(now: i64) -> i64 {
    (now.div_euclid(DAY_SECONDS) + EPOCH_WEEKDAY).div_euclid(7)
}

/// A skill to learn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerkTerms {
    pub id: i32,
    /// The guild level it needs.
    pub level: i32,
    pub points: i64,
    /// The rank before it.
    pub previous: Option<i32>,
}

/// Why a guild learned nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerkRefusal {
    /// Only the leader chooses.
    NoAuthority,
    GuildLevel,
    Points,
    /// The rank before is missing.
    Previous,
    Known,
}

/// The level and experience of a guild after a look at what its members brought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuildGrowth {
    pub guild: i32,
    /// The level before.
    pub from: i32,
    pub level: i32,
    pub exp: i64,
    /// The points left for skills.
    pub points: i64,
}

/// The points a guild of `level` has left.
fn points(db: &Connection, guild: i32, level: i32) -> Result<i64> {
    let spent: i64 = db
        .prepare_cached("SELECT COALESCE(SUM(points), 0) FROM guild_perks WHERE guild_id = ?1")?
        .query_row([guild], |row| row.get(0))?;
    Ok(i64::from(level) * constant("guild_points_per_level") as i64 - spent)
}

/// Adds to what `character` did for its guild, up to the limit of the week.
pub(super) fn contribute(db: &Connection, character: i32, amount: i64, now: i64) -> Result<()> {
    let most = constant("guild_weekly_contribution") as i64;
    db.prepare_cached(
        "INSERT INTO guild_contributions(character_id, total, week, weekly)
         SELECT ?1, MIN(?2, ?4), ?3, MIN(?2, ?4) FROM guild_members WHERE character_id = ?1
         ON CONFLICT(character_id) DO UPDATE SET
             total = total + MAX(0, MIN(?2, ?4 - IIF(week = ?3, weekly, 0))),
             weekly = MAX(IIF(week = ?3, weekly, 0),
                          MIN(?4, IIF(week = ?3, weekly, 0) + ?2)),
             week = ?3",
    )?
    .execute(params![character, amount, week(now), most])?;
    Ok(())
}

/// Books what the guild of `character` gets for the levels it reaches with `level`. To be called
/// before the new level is stored, in the same transaction.
pub(crate) fn member_level(db: &Connection, character: i32, level: i32, now: i64) -> Result<()> {
    let before: Option<(i32, i32)> = db
        .prepare_cached("SELECT level, class FROM characters WHERE id = ?1")?
        .query_row([character], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let Some((from, class)) = before.filter(|&(from, _)| from < level) else {
        return Ok(());
    };
    let reached = tera_assets::guild_member_levels()
        .iter()
        .filter(|reward| (from + 1..=level).contains(&reward.level))
        .filter(|reward| reward.reapers || class != REAPER);
    let (exp, contribution) = reached.fold((0, 0), |(exp, contribution), reward| {
        (exp + reward.guild_exp, contribution + reward.contribution)
    });
    if exp == 0 {
        return Ok(());
    }
    db.execute(
        "UPDATE guilds SET exp = exp + ?2
         WHERE id = (SELECT guild_id FROM guild_members WHERE character_id = ?1)",
        params![character, exp],
    )?;
    contribute(db, character, contribution, now)
}

/// Why a guild skill was not used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuildSkillRefusal {
    /// Only the leader may.
    NoAuthority,
    /// The guild has not learned it.
    NotLearned,
    NoFunds,
}

impl Store {
    /// Takes the `funds` that the skill `perk` costs from the guild `leader` leads. Returns the
    /// guild and what it has left.
    pub fn pay_guild_skill(
        &mut self,
        leader: i32,
        perk: i32,
        funds: i64,
    ) -> Result<std::result::Result<(i32, i64), GuildSkillRefusal>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildSkillRefusal::NoAuthority));
        };
        let learned: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM guild_perks WHERE guild_id = ?1 AND perk_id = ?2)",
            [guild, perk],
            |row| row.get(0),
        )?;
        if !learned {
            return Ok(Err(GuildSkillRefusal::NotLearned));
        }
        let left: Option<i64> = tx
            .query_row(
                "UPDATE guilds SET funds = funds - ?2 WHERE id = ?1 AND funds >= ?2 RETURNING funds",
                params![guild, funds.max(0)],
                |row| row.get(0),
            )
            .optional()?;
        let Some(left) = left else {
            return Ok(Err(GuildSkillRefusal::NoFunds));
        };
        tx.commit()?;
        Ok(Ok((guild, left)))
    }

    /// Raises the level of `guild` to what its experience has reached, as `level_of` tells.
    /// Levels are never lost.
    pub fn settle_guild_level(
        &mut self,
        guild: i32,
        level_of: impl Fn(i64) -> i32,
    ) -> Result<Option<GuildGrowth>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let known: Option<(i32, i64)> = tx
            .prepare_cached("SELECT level, exp FROM guilds WHERE id = ?1")?
            .query_row([guild], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((from, exp)) = known else {
            return Ok(None);
        };
        let level = level_of(exp).max(from);
        if level != from {
            tx.execute("UPDATE guilds SET level = ?2 WHERE id = ?1", [guild, level])?;
        }
        let points = points(&tx, guild, level)?;
        tx.commit()?;
        Ok(Some(GuildGrowth {
            guild,
            from,
            level,
            exp,
            points,
        }))
    }

    /// The points `guild` of `level` has left for skills.
    pub(super) fn guild_points(&self, guild: i32, level: i32) -> Result<i64> {
        points(&self.connection, guild, level)
    }

    /// The skills `guild` learned, by ID.
    pub fn guild_perks(&self, guild: i32) -> Result<Vec<i32>> {
        self.connection
            .prepare_cached("SELECT perk_id FROM guild_perks WHERE guild_id = ?1 ORDER BY perk_id")?
            .query_map([guild], |row| row.get(0))?
            .collect()
    }

    /// The guild `leader` leads learns all of `wanted`, or nothing. Returns the guild.
    pub fn learn_guild_perks(
        &mut self,
        leader: i32,
        wanted: &[PerkTerms],
    ) -> Result<std::result::Result<i32, PerkRefusal>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(PerkRefusal::NoAuthority));
        };
        let level: i32 =
            tx.query_row("SELECT level FROM guilds WHERE id = ?1", [guild], |row| {
                row.get(0)
            })?;
        let mut left = points(&tx, guild, level)?;
        let knows = |perk: i32| {
            tx.prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM guild_perks WHERE guild_id = ?1 AND perk_id = ?2)",
            )?
            .query_row([guild, perk], |row| row.get::<_, bool>(0))
        };
        // A client may ask for several ranks at once, in any order.
        let mut wanted = wanted.to_vec();
        wanted.sort_by_key(|perk| perk.id);
        for perk in wanted {
            if knows(perk.id)? {
                return Ok(Err(PerkRefusal::Known));
            }
            if level < perk.level {
                return Ok(Err(PerkRefusal::GuildLevel));
            }
            if let Some(previous) = perk.previous
                && !knows(previous)?
            {
                return Ok(Err(PerkRefusal::Previous));
            }
            left -= perk.points;
            if left < 0 {
                return Ok(Err(PerkRefusal::Points));
            }
            tx.execute(
                "INSERT INTO guild_perks(guild_id, perk_id, points) VALUES (?1, ?2, ?3)",
                params![guild, perk.id, perk.points],
            )?;
        }
        tx.commit()?;
        Ok(Ok(guild))
    }
}

#[cfg(test)]
mod tests {
    /// Only the leader pays, for what the guild knows, with funds it has.
    #[test]
    fn a_guild_skill_costs_funds_of_the_guild_or_nothing_happens() {
        let mut db = store();
        let guild = founded(&mut db);
        let set = |sql: &str| db.connection.execute(sql, [guild]).unwrap();
        set("UPDATE guilds SET funds = 500 WHERE id = ?1");
        set("INSERT INTO guild_perks(guild_id, perk_id, points) VALUES (?1, 7, 5)");
        use GuildSkillRefusal::*;
        assert_eq!(db.pay_guild_skill(2, 7, 100).unwrap(), Err(NoAuthority));
        assert_eq!(db.pay_guild_skill(99, 7, 100).unwrap(), Err(NoAuthority));
        assert_eq!(db.pay_guild_skill(1, 8, 100).unwrap(), Err(NotLearned));
        assert_eq!(db.pay_guild_skill(1, 7, 501).unwrap(), Err(NoFunds));
        assert_eq!(db.pay_guild_skill(1, 7, 480).unwrap(), Ok((guild, 20)));
        assert_eq!(db.pay_guild_skill(1, 7, 480).unwrap(), Err(NoFunds));
        assert_eq!(db.guild_funds(1).unwrap(), Ok((guild, 20)));
    }

    use super::super::tests::{NOW, founded, store};
    use super::*;
    use crate::CharacterProgression;

    /// Moves `character` to `level` as a kill or a quest does.
    fn reach(db: &mut Store, character: i32, level: i32) {
        let now = db.progression(character).unwrap().unwrap();
        let next = CharacterProgression { level, ..now };
        assert!(db.save_progression(character, next).unwrap());
    }

    fn contributions(db: &Store, guild: i32, member: i32) -> (i64, i64) {
        let guild = db.guild(guild).unwrap().unwrap();
        let member = guild.member(member).unwrap();
        (member.contribution, member.total_contribution)
    }

    #[test]
    fn members_bring_their_guild_experience_once_for_each_step_they_reach() {
        let mut db = store();
        let guild = founded(&mut db);
        let exp = |db: &Store| db.guild(guild).unwrap().unwrap().exp;
        reach(&mut db, 2, 19);
        assert_eq!(exp(&db), 0);
        // Two steps with one quest; staying there or falling back brings nothing.
        reach(&mut db, 2, 26);
        assert_eq!(exp(&db), 20 + 25);
        reach(&mut db, 2, 26);
        reach(&mut db, 2, 25);
        assert_eq!(exp(&db), 45);
        assert_eq!(contributions(&db, guild, 2), (135, 135));
        // Without a guild nobody gets anything, and Reapers count from 60 on.
        reach(&mut db, 3, 65);
        db.connection
            .execute("UPDATE characters SET class = 8 WHERE id = 1", [])
            .unwrap();
        reach(&mut db, 1, 59);
        assert_eq!(exp(&db), 45);
        reach(&mut db, 1, 60);
        assert_eq!(exp(&db), 105);
    }

    #[test]
    fn contribution_has_a_limit_a_week_and_ends_with_the_membership() {
        let mut db = store();
        let guild = founded(&mut db);
        db.clock().stop(NOW);
        let give = |db: &Store, amount, now| contribute(&db.connection, 2, amount, now).unwrap();
        give(&db, 700, NOW);
        give(&db, 700, NOW);
        assert_eq!(contributions(&db, guild, 2), (1_000, 1_000));
        // Monday 1970-01-05 begins the next week.
        let monday = 4 * DAY_SECONDS;
        assert_eq!((week(monday - 1), week(monday)), (0, 1));
        db.clock().stop(monday);
        assert_eq!(contributions(&db, guild, 2), (0, 1_000));
        give(&db, 5_000, monday);
        assert_eq!(contributions(&db, guild, 2), (1_000, 2_000));
        // Strangers have none.
        contribute(&db.connection, 3, 10, monday).unwrap();
        let rows: i64 = db
            .connection
            .query_row("SELECT COUNT(*) FROM guild_contributions", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 1);
        db.join_guild(3, guild, false, super::super::tests::LIMITS, monday)
            .unwrap()
            .unwrap();
        db.leave_guild(2, monday).unwrap().unwrap();
        db.join_guild(2, guild, false, super::super::tests::LIMITS, monday + 200)
            .unwrap()
            .unwrap();
        assert_eq!(contributions(&db, guild, 2), (0, 0));
    }

    #[test]
    fn levels_give_points_and_only_the_leader_spends_them_in_order() {
        let mut db = store();
        let guild = founded(&mut db);
        let terms = |id, level, points, previous| PerkTerms {
            id,
            level,
            points,
            previous,
        };
        let first = terms(1, 1, 1, None);
        let second = terms(2, 1, 2, Some(1));
        let high = terms(3, 5, 1, None);
        let refused = |db: &mut Store, who, wanted: &[PerkTerms]| {
            db.learn_guild_perks(who, wanted).unwrap().unwrap_err()
        };
        assert_eq!(refused(&mut db, 2, &[first]), PerkRefusal::NoAuthority);
        assert_eq!(refused(&mut db, 1, &[second]), PerkRefusal::Previous);
        assert_eq!(refused(&mut db, 1, &[high]), PerkRefusal::GuildLevel);
        // Both together cost more than a guild of level 1 has, and nothing is learned.
        assert_eq!(refused(&mut db, 1, &[second, first]), PerkRefusal::Points);
        assert!(db.guild_perks(guild).unwrap().is_empty());

        db.connection
            .execute("UPDATE guilds SET exp = 250", [])
            .unwrap();
        let level_of = |exp: i64| 1 + (exp / 100) as i32;
        let grown = db.settle_guild_level(guild, level_of).unwrap().unwrap();
        assert_eq!((grown.from, grown.level, grown.points), (1, 3, 3));
        // The ranks come in any order.
        assert_eq!(
            db.learn_guild_perks(1, &[second, first]).unwrap(),
            Ok(guild)
        );
        assert_eq!(db.guild_perks(guild).unwrap(), [1, 2]);
        assert_eq!(db.guild(guild).unwrap().unwrap().points, 0);
        assert_eq!(refused(&mut db, 1, &[first]), PerkRefusal::Known);
        // A guild keeps its level with less experience.
        let kept = db.settle_guild_level(guild, |_| 1).unwrap().unwrap();
        assert_eq!((kept.from, kept.level), (3, 3));
        db.disband_guild(1).unwrap().unwrap();
        assert!(db.guild_perks(guild).unwrap().is_empty());
        assert_eq!(db.settle_guild_level(guild, level_of).unwrap(), None);
    }
}
