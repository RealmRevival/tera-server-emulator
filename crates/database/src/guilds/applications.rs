// SPDX-License-Identifier: AGPL-3.0-only
//! Applications to guilds. One ends when it is decided, when its character joins a guild, with
//! the guild or the character, or after [`APPLICATION_SECONDS`].

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use super::{
    AUTHORITY_INVITE, GuildAnswer, GuildLimits, GuildRefusal, JoinMethod, admit, guild_name,
    recruiting, seat, wait,
};
use crate::Store;

/// How long an application stays open (an emulator choice).
const APPLICATION_SECONDS: i64 = 14 * 86_400;
/// How many guilds a character can wait for at once (an emulator choice).
const OPEN_APPLICATIONS: i64 = 10;

/// Somebody who wants to join a guild.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Application {
    pub character: i32,
    pub name: String,
    pub class: i32,
    pub level: i32,
    pub message: String,
    pub applied: i64,
}

/// What became of an application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// It waits for a member who may decide.
    Waiting,
    /// The guild takes in everybody at once.
    Joined,
}

/// Whether `character` may apply to `guild`, and what an application does there.
fn way_in(
    db: &Connection,
    character: i32,
    guild: i32,
    limits: GuildLimits,
    now: i64,
) -> Result<GuildAnswer<JoinMethod>> {
    if seat(db, character)?.is_some() {
        return Ok(Err(GuildRefusal::InGuild));
    }
    if guild_name(db, guild)?.is_none() {
        return Ok(Err(GuildRefusal::NoSuchGuild));
    }
    let asked = recruiting(db, guild)?;
    let level: i32 = db.query_row(
        "SELECT level FROM characters WHERE id = ?1",
        [character],
        |row| row.get(0),
    )?;
    let fits = (asked.min_level..=asked.max_level).contains(&level);
    if !fits || asked.join_method == JoinMethod::Closed {
        return Ok(Err(GuildRefusal::NotTakenIn));
    }
    if let Some(until) = wait(db, character, limits.rejoin_seconds, now)? {
        return Ok(Err(GuildRefusal::TooSoon(until)));
    }
    Ok(Ok(asked.join_method))
}

impl Store {
    /// Whether `character` may apply to `guild` now.
    pub fn may_apply(
        &self,
        character: i32,
        guild: i32,
        limits: GuildLimits,
        now: i64,
    ) -> Result<GuildAnswer<()>> {
        let way = way_in(&self.connection, character, guild, limits, now)?;
        Ok(way.map(|_| ()))
    }

    /// Applies to `guild`, or joins it where everybody may. A second application replaces the
    /// message of the first.
    pub fn apply_to_guild(
        &mut self,
        character: i32,
        guild: i32,
        message: &str,
        limits: GuildLimits,
        now: i64,
    ) -> Result<GuildAnswer<Applied>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let applied = match way_in(&tx, character, guild, limits, now)? {
            Err(refusal) => return Ok(Err(refusal)),
            Ok(JoinMethod::Open) => {
                if let Err(refusal) = admit(&tx, character, guild, limits, now)? {
                    return Ok(Err(refusal));
                }
                Applied::Joined
            }
            Ok(_) => {
                tx.execute(
                    "DELETE FROM guild_applications WHERE applied <= ?1",
                    [now - APPLICATION_SECONDS],
                )?;
                let others: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM guild_applications
                     WHERE character_id = ?1 AND guild_id <> ?2",
                    [character, guild],
                    |row| row.get(0),
                )?;
                if others >= OPEN_APPLICATIONS {
                    return Ok(Err(GuildRefusal::NotTakenIn));
                }
                tx.execute(
                    "INSERT INTO guild_applications(character_id, guild_id, message, applied)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT DO UPDATE SET message = excluded.message,
                                               applied = excluded.applied",
                    params![character, guild, message, now],
                )?;
                Applied::Waiting
            }
        };
        tx.commit()?;
        Ok(Ok(applied))
    }

    /// The open applications to `guild`, the oldest first.
    pub fn guild_applications(&self, guild: i32, now: i64) -> Result<Vec<Application>> {
        self.connection
            .prepare_cached(
                "SELECT c.id, c.name, c.class, c.level, a.message, a.applied
                 FROM guild_applications a JOIN characters c ON c.id = a.character_id
                 WHERE a.guild_id = ?1 AND a.applied > ?2
                 ORDER BY a.applied, c.id",
            )?
            .query_map(params![guild, now - APPLICATION_SECONDS], |row| {
                Ok(Application {
                    character: row.get(0)?,
                    name: row.get(1)?,
                    class: row.get(2)?,
                    level: row.get(3)?,
                    message: row.get(4)?,
                    applied: row.get(5)?,
                })
            })?
            .collect()
    }

    /// How many applications wait for `guild`.
    pub fn guild_application_count(&self, guild: i32, now: i64) -> Result<i32> {
        self.connection
            .prepare_cached(
                "SELECT COUNT(*) FROM guild_applications WHERE guild_id = ?1 AND applied > ?2",
            )?
            .query_row(params![guild, now - APPLICATION_SECONDS], |row| row.get(0))
    }

    /// Takes `applicant` into the guild of `decider` or turns it down; it need not be online.
    /// Returns the guild. An application the guild has no room for stays.
    pub fn decide_application(
        &mut self,
        decider: i32,
        applicant: i32,
        accept: bool,
        limits: GuildLimits,
        now: i64,
    ) -> Result<GuildAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(seat) = seat(&tx, decider)? else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        if !seat.may(AUTHORITY_INVITE) {
            return Ok(Err(GuildRefusal::NoAuthority));
        }
        let open: Option<i32> = tx
            .query_row(
                "SELECT 1 FROM guild_applications
                 WHERE character_id = ?1 AND guild_id = ?2 AND applied > ?3",
                params![applicant, seat.guild, now - APPLICATION_SECONDS],
                |row| row.get(0),
            )
            .optional()?;
        if open.is_none() {
            return Ok(Err(GuildRefusal::NotAllowed));
        }
        if accept {
            // Joining ends all applications of the character.
            if let Err(refusal) = admit(&tx, applicant, seat.guild, limits, now)? {
                return Ok(Err(refusal));
            }
        } else {
            tx.execute(
                "DELETE FROM guild_applications WHERE character_id = ?1 AND guild_id = ?2",
                [applicant, seat.guild],
            )?;
        }
        tx.commit()?;
        Ok(Ok(seat.guild))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{LIMITS, NOW, founded, members, new, store};
    use super::*;

    fn recruit(db: &Store, guild: i32, levels: [i32; 2], method: JoinMethod) {
        db.connection
            .execute(
                "INSERT OR REPLACE INTO guild_recruiting VALUES (?1, '', 0, ?2, ?3, ?4)",
                params![guild, levels[0], levels[1], method as i32],
            )
            .unwrap();
    }

    #[test]
    fn an_application_waits_until_somebody_with_the_right_decides() {
        let mut db = store();
        let guild = founded(&mut db);
        let apply = |db: &mut Store, who, text, now| {
            db.apply_to_guild(who, guild, text, LIMITS, now).unwrap()
        };
        assert_eq!(apply(&mut db, 3, "Hello", NOW), Ok(Applied::Waiting));
        assert_eq!(apply(&mut db, 4, "Me too", NOW + 1), Ok(Applied::Waiting));
        // The second text replaces the first.
        assert_eq!(
            apply(&mut db, 3, "Hello again", NOW + 2),
            Ok(Applied::Waiting)
        );
        let open = db.guild_applications(guild, NOW + 2).unwrap();
        let texts: Vec<_> = open.iter().map(|it| (it.character, &*it.message)).collect();
        assert_eq!(texts, [(4, "Me too"), (3, "Hello again")]);

        // A member without the right, a stranger, and somebody who never applied.
        for (decider, applicant, refusal) in [
            (2, 3, GuildRefusal::NoAuthority),
            (4, 3, GuildRefusal::NotAllowed),
            (1, 5, GuildRefusal::NotAllowed),
        ] {
            let decided = db.decide_application(decider, applicant, true, LIMITS, NOW + 3);
            assert_eq!(decided.unwrap(), Err(refusal));
        }
        let decided = db.decide_application(1, 3, true, LIMITS, NOW + 3).unwrap();
        assert_eq!(decided, Ok(guild));
        let decided = db.decide_application(1, 4, false, LIMITS, NOW + 3).unwrap();
        assert_eq!(decided, Ok(guild));
        assert_eq!(members(&db, guild).len(), 3);
        assert_eq!(db.guild_application_count(guild, NOW + 3).unwrap(), 0);
        let again = db.decide_application(1, 3, true, LIMITS, NOW + 3).unwrap();
        assert_eq!(again, Err(GuildRefusal::NotAllowed));
        assert_eq!(apply(&mut db, 3, "", NOW + 4), Err(GuildRefusal::InGuild));
    }

    #[test]
    fn conditions_of_the_guild_decide_who_may_apply() {
        let mut db = store();
        let guild = founded(&mut db);
        let level: i32 = db
            .connection
            .query_row("SELECT level FROM characters WHERE id = 3", [], |row| {
                row.get(0)
            })
            .unwrap();
        for (levels, method, answer) in [
            ([1, 70], JoinMethod::Closed, Err(GuildRefusal::NotTakenIn)),
            (
                [level + 1, 70],
                JoinMethod::Open,
                Err(GuildRefusal::NotTakenIn),
            ),
            ([level, level], JoinMethod::Open, Ok(Applied::Joined)),
        ] {
            recruit(&db, guild, levels, method);
            assert_eq!(
                db.may_apply(3, guild, LIMITS, NOW).unwrap(),
                answer.map(|_| ())
            );
            let applied = db.apply_to_guild(3, guild, "", LIMITS, NOW).unwrap();
            assert_eq!(applied, answer);
        }
        assert_eq!(members(&db, guild).len(), 3);
        let applied = db.apply_to_guild(4, 999, "", LIMITS, NOW).unwrap();
        assert_eq!(applied, Err(GuildRefusal::NoSuchGuild));
        // Whoever left has to wait.
        db.leave_guild(3, NOW).unwrap().unwrap();
        assert!(matches!(
            db.apply_to_guild(3, guild, "", LIMITS, NOW).unwrap(),
            Err(GuildRefusal::TooSoon(_))
        ));
    }

    #[test]
    fn applications_end_with_time_a_guild_and_a_membership() {
        let mut db = store();
        let guild = founded(&mut db);
        let end = NOW + APPLICATION_SECONDS;
        db.apply_to_guild(3, guild, "", LIMITS, NOW)
            .unwrap()
            .unwrap();
        assert_eq!(db.guild_application_count(guild, end - 1).unwrap(), 1);
        assert_eq!(db.guild_application_count(guild, end).unwrap(), 0);
        let late = db.decide_application(1, 3, true, LIMITS, end).unwrap();
        assert_eq!(late, Err(GuildRefusal::NotAllowed));

        // Joining any guild ends it, and so does the end of the guild.
        db.join_guild(3, guild, false, LIMITS, NOW)
            .unwrap()
            .unwrap();
        let rows = |db: &Store| -> i32 {
            let all = "SELECT COUNT(*) FROM guild_applications";
            db.connection.query_row(all, [], |row| row.get(0)).unwrap()
        };
        assert_eq!(rows(&db), 0);
        db.apply_to_guild(4, guild, "", LIMITS, NOW)
            .unwrap()
            .unwrap();
        assert_eq!(rows(&db), 1);
        db.disband_guild(1).unwrap().unwrap();
        assert_eq!(rows(&db), 0);
    }

    #[test]
    fn a_right_lost_and_an_applicant_who_joined_elsewhere_end_the_decision() {
        let mut db = store();
        let guild = founded(&mut db);
        let bears = db.found_guild(3, 4, &new("Bears"), NOW).unwrap().unwrap();
        for wanted in [guild, bears] {
            let applied = db.apply_to_guild(5, wanted, "", LIMITS, NOW).unwrap();
            assert_eq!(applied, Ok(Applied::Waiting));
        }
        // Boris could decide a moment ago.
        let authority = |db: &Store, value: i32| {
            db.connection
                .execute(
                    "UPDATE guild_ranks SET authority = ?1 WHERE guild_id = ?2 AND id = 2",
                    [value, guild],
                )
                .unwrap();
        };
        authority(&db, AUTHORITY_INVITE);
        assert!(db.may_invite(2).unwrap());
        authority(&db, 0);
        let decided = db.decide_application(2, 5, true, LIMITS, NOW).unwrap();
        assert_eq!(decided, Err(GuildRefusal::NoAuthority));
        // The other guild was faster.
        let decided = db.decide_application(3, 5, true, LIMITS, NOW).unwrap();
        assert_eq!(decided, Ok(bears));
        assert_eq!(db.guild_application_count(guild, NOW).unwrap(), 0);
        let decided = db.decide_application(1, 5, true, LIMITS, NOW).unwrap();
        assert_eq!(decided, Err(GuildRefusal::NotAllowed));
        assert_eq!(db.guild_of(5).unwrap(), Some(bears));
    }

    #[test]
    fn nobody_waits_for_more_than_ten_guilds() {
        let mut db = store();
        let guild = founded(&mut db);
        for other in 100..100 + OPEN_APPLICATIONS as i32 {
            // Guilds without members do for this.
            db.connection
                .execute_batch(&format!(
                    "PRAGMA foreign_keys = OFF;
                     INSERT INTO guilds(id, name, name_key, leader_id, founded)
                         VALUES ({other}, 'G{other}', 'g{other}', {other}, 5);
                     PRAGMA foreign_keys = ON;"
                ))
                .unwrap();
            let applied = db.apply_to_guild(3, other, "", LIMITS, NOW).unwrap();
            assert_eq!(applied, Ok(Applied::Waiting));
        }
        let more = db.apply_to_guild(3, guild, "", LIMITS, NOW).unwrap();
        assert_eq!(more, Err(GuildRefusal::NotTakenIn));
        // A new text for one of the ten is no further application.
        let same = db.apply_to_guild(3, 100, "Please", LIMITS, NOW).unwrap();
        assert_eq!(same, Ok(Applied::Waiting));
    }
}
