// SPDX-License-Identifier: AGPL-3.0-only
//! Guild quests: what a guild has accepted, the deeds of its members, the pay, and the weekly
//! tokens with their rewards. A quest is a row while it runs; handing it in or giving it up takes
//! the row away in the transaction that pays, so nobody is paid twice.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};
use tera_assets::{GuildDeed, GuildQuest, constant, guild_quest, guild_quests};

use super::growth::{contribute, week};
use super::{Seat, seat};
use crate::{Store, inventory::changes::add_item};

/// Rank authority to give up guild quests.
pub const AUTHORITY_QUESTS: i32 = 0x40;
/// The weekly rewards of a guild.
pub const REWARD_STEPS: usize = 3;

/// Why a request about a guild quest changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestRefusal {
    NoGuild,
    /// Joined this week; quests and rewards begin with the next one.
    Newcomer,
    /// The rank lacks the authority.
    NoAuthority,
    /// No such quest, or not in a state for this.
    NotNow,
    /// The guild has all the tokens of the week, or will with the quests that run.
    WeekFull,
    BagFull,
}

pub type QuestAnswer<T> = std::result::Result<T, QuestRefusal>;

/// A quest a guild has accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunningQuest {
    pub quest: i32,
    pub value: i32,
    /// Unix time.
    pub accepted: i64,
}

impl RunningQuest {
    pub fn reached(&self, quest: &GuildQuest) -> bool {
        self.value >= quest.goal
    }

    /// Seconds until the guild fails it.
    pub fn left(&self, quest: &GuildQuest, now: i64) -> i64 {
        (self.accepted + quest.seconds() - now).max(0)
    }
}

/// What a member sees of its guild's quests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QuestBoard {
    pub running: Vec<RunningQuest>,
    /// Tokens of this week.
    pub tokens: i64,
    pub newcomer: bool,
    /// The rewards the character already took this week.
    pub rewarded: [bool; REWARD_STEPS],
}

/// A deed that counted for a quest of `guild`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QuestProgress {
    pub guild: i32,
    pub run: RunningQuest,
    /// The quest was not at its goal before.
    pub advanced: bool,
}

/// The tokens a guild of `size` can get in a week.
pub fn weekly_tokens(size: i32) -> i64 {
    constant(match size {
        ..=0 => "guild_weekly_tokens_small",
        1 => "guild_weekly_tokens_medium",
        _ => "guild_weekly_tokens_large",
    }) as i64
}

fn running(db: &Connection, guild: i32, now: i64) -> Result<Vec<RunningQuest>> {
    let runs: Vec<RunningQuest> = db
        .prepare_cached(
            "SELECT quest_id, value, accepted FROM guild_quests WHERE guild_id = ?1
             ORDER BY quest_id",
        )?
        .query_map([guild], |row| {
            Ok(RunningQuest {
                quest: row.get(0)?,
                value: row.get(1)?,
                accepted: row.get(2)?,
            })
        })?
        .collect::<Result<_>>()?;
    let lives = |run: &RunningQuest| {
        guild_quest(run.quest).is_some_and(|quest| run.reached(quest) || run.left(quest, now) > 0)
    };
    Ok(runs.into_iter().filter(lives).collect())
}

fn tokens(db: &Connection, guild: i32, now: i64) -> Result<i64> {
    let tokens = db
        .prepare_cached("SELECT tokens FROM guild_tokens WHERE guild_id = ?1 AND week = ?2")?
        .query_row(params![guild, week(now)], |row| row.get(0))
        .optional()?;
    Ok(tokens.unwrap_or(0))
}

/// Whether `character` joined its guild this week. Nobody knows when members of older databases
/// joined, so they did before.
fn newcomer(db: &Connection, character: i32, now: i64) -> Result<bool> {
    let joined: Option<i64> = db
        .prepare_cached("SELECT joined FROM guild_joined WHERE character_id = ?1")?
        .query_row([character], |row| row.get(0))
        .optional()?;
    Ok(joined.is_some_and(|joined| week(joined) >= week(now)))
}

/// The seat of a member that takes part in guild quests.
fn settled(db: &Connection, character: i32, now: i64) -> Result<QuestAnswer<Seat>> {
    let Some(seat) = seat(db, character)? else {
        return Ok(Err(QuestRefusal::NoGuild));
    };
    if newcomer(db, character, now)? {
        return Ok(Err(QuestRefusal::Newcomer));
    }
    Ok(Ok(seat))
}

pub(super) fn accounts(db: &Connection, guild: i32) -> Result<usize> {
    db.prepare_cached(
        "SELECT COUNT(DISTINCT c.account_name)
         FROM guild_members m JOIN characters c ON c.id = m.character_id
         WHERE m.guild_id = ?1",
    )?
    .query_row([guild], |row| row.get(0))
}

impl Store {
    pub fn guild_quest_board(&self, guild: i32, character: i32, now: i64) -> Result<QuestBoard> {
        let db = &self.connection;
        let mut rewarded = [false; REWARD_STEPS];
        for (step, taken) in rewarded.iter_mut().enumerate() {
            *taken = db
                .prepare_cached(
                    "SELECT EXISTS(SELECT 1 FROM guild_rewards
                                   WHERE character_id = ?1 AND step = ?2 AND week = ?3)",
                )?
                .query_row(params![character, step as i32, week(now)], |row| row.get(0))?;
        }
        Ok(QuestBoard {
            running: running(db, guild, now)?,
            tokens: tokens(db, guild, now)?,
            newcomer: newcomer(db, character, now)?,
            rewarded,
        })
    }

    /// `character` accepts `quest` for its guild, whose size `size_of` tells from its accounts.
    /// Returns the guild.
    pub fn accept_guild_quest(
        &mut self,
        character: i32,
        quest: i32,
        size_of: impl Fn(usize) -> i32,
        now: i64,
    ) -> Result<QuestAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let guild = match settled(&tx, character, now)? {
            Ok(seat) => seat.guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let Some(quest) = guild_quest(quest) else {
            return Ok(Err(QuestRefusal::NotNow));
        };
        let runs = running(&tx, guild, now)?;
        if runs.iter().any(|run| run.quest == quest.id)
            || runs.len() >= constant("guild_quests_at_once") as usize
        {
            return Ok(Err(QuestRefusal::NotNow));
        }
        let most = weekly_tokens(size_of(accounts(&tx, guild)?));
        let coming = runs.iter().filter_map(|run| guild_quest(run.quest));
        let coming: i64 = coming.map(|quest| quest.tokens).sum();
        if tokens(&tx, guild, now)? + coming >= most {
            return Ok(Err(QuestRefusal::WeekFull));
        }
        // An old run that failed unseen makes room.
        tx.execute(
            "INSERT OR REPLACE INTO guild_quests(guild_id, quest_id, value, accepted)
             VALUES (?1, ?2, 0, ?3)",
            params![guild, quest.id, now],
        )?;
        tx.commit()?;
        Ok(Ok(guild))
    }

    /// `character` gives `quest` up for its guild. Returns the guild.
    pub fn cancel_guild_quest(
        &mut self,
        character: i32,
        quest: i32,
        now: i64,
    ) -> Result<QuestAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let seat = match settled(&tx, character, now)? {
            Ok(seat) => seat,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if !seat.may(AUTHORITY_QUESTS) {
            return Ok(Err(QuestRefusal::NoAuthority));
        }
        let gone = tx.execute(
            "DELETE FROM guild_quests WHERE guild_id = ?1 AND quest_id = ?2",
            [seat.guild, quest],
        )?;
        if gone == 0 {
            return Ok(Err(QuestRefusal::NotNow));
        }
        tx.commit()?;
        Ok(Ok(seat.guild))
    }

    /// `character` hands `quest` in; its guild gets the pay. Returns the guild and its funds.
    pub fn finish_guild_quest(
        &mut self,
        character: i32,
        quest: i32,
        now: i64,
    ) -> Result<QuestAnswer<(i32, i64)>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let guild = match settled(&tx, character, now)? {
            Ok(seat) => seat.guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let Some(quest) = guild_quest(quest) else {
            return Ok(Err(QuestRefusal::NotNow));
        };
        let done = tx.execute(
            "DELETE FROM guild_quests WHERE guild_id = ?1 AND quest_id = ?2 AND value >= ?3",
            [guild, quest.id, quest.goal],
        )?;
        if done == 0 {
            return Ok(Err(QuestRefusal::NotNow));
        }
        let funds = tx.query_row(
            "UPDATE guilds SET funds = funds + ?2, exp = exp + ?3 WHERE id = ?1 RETURNING funds",
            params![guild, quest.funds, quest.exp],
            |row| row.get(0),
        )?;
        tx.execute(
            "INSERT INTO guild_tokens(guild_id, week, tokens) VALUES (?1, ?2, ?3)
             ON CONFLICT(guild_id) DO UPDATE SET
                 tokens = IIF(week = ?2, tokens, 0) + ?3, week = ?2",
            params![guild, week(now), quest.tokens],
        )?;
        tx.commit()?;
        Ok(Ok((guild, funds)))
    }

    /// Counts one `deed` done together by `who` for the quests of their guilds: once for each
    /// guild, however many of its members had a part in it, and each of them contributed.
    pub fn guild_deed(
        &mut self,
        who: &[i32],
        deed: GuildDeed,
        now: i64,
    ) -> Result<Vec<QuestProgress>> {
        let mut guilds: BTreeMap<i32, Vec<i32>> = BTreeMap::new();
        for &character in who {
            if let Some(seat) = seat(&self.connection, character)? {
                guilds.entry(seat.guild).or_default().push(character);
            }
        }
        // Most deeds count for nothing, and those write nothing.
        let mut counting = Vec::new();
        for (guild, members) in guilds {
            let runs = running(&self.connection, guild, now)?;
            let wanted = guild_quests().iter().filter(|quest| quest.deed == deed);
            for quest in wanted {
                if let Some(&run) = runs.iter().find(|run| run.quest == quest.id) {
                    counting.push((guild, quest, run, members.clone()));
                }
            }
        }
        if counting.is_empty() {
            return Ok(Vec::new());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut progress = Vec::new();
        for (guild, quest, mut run, members) in counting {
            let advanced = !run.reached(quest);
            if advanced {
                run.value += 1;
                tx.execute(
                    "UPDATE guild_quests SET value = ?3 WHERE guild_id = ?1 AND quest_id = ?2",
                    [guild, quest.id, run.value],
                )?;
            }
            for member in members {
                contribute(&tx, member, quest.contribution, now)?;
            }
            progress.push(QuestProgress {
                guild,
                run,
                advanced,
            });
        }
        tx.commit()?;
        Ok(progress)
    }

    /// Ends the quests whose time ran out before their goal. Returns the guild and quest of each.
    pub fn fail_guild_quests(&mut self, now: i64) -> Result<Vec<(i32, i32)>> {
        let mut failed = Vec::new();
        for quest in guild_quests() {
            let late: Vec<i32> = self
                .connection
                .prepare_cached(
                    "DELETE FROM guild_quests
                     WHERE quest_id = ?1 AND value < ?2 AND accepted <= ?3 RETURNING guild_id",
                )?
                .query_map(
                    params![quest.id, quest.goal, now - quest.seconds()],
                    |row| row.get(0),
                )?
                .collect::<Result<_>>()?;
            failed.extend(late.into_iter().map(|guild| (guild, quest.id)));
        }
        Ok(failed)
    }

    /// Gives `character` a reward for the tokens of its guild this week, once a week for each
    /// step. Returns the guild.
    pub fn take_guild_reward(
        &mut self,
        character: i32,
        step: i32,
        size_of: impl Fn(usize) -> i32,
        now: i64,
    ) -> Result<QuestAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let guild = match settled(&tx, character, now)? {
            Ok(seat) => seat.guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let size = size_of(accounts(&tx, guild)?);
        let Some(reward) = tera_assets::guild_weekly_reward(size, step) else {
            return Ok(Err(QuestRefusal::NotNow));
        };
        if tokens(&tx, guild, now)? < reward.tokens {
            return Ok(Err(QuestRefusal::NotNow));
        }
        let first = tx.execute(
            "INSERT INTO guild_rewards(character_id, step, week) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET week = excluded.week WHERE week < excluded.week",
            params![character, step, week(now)],
        )?;
        if first == 0 {
            return Ok(Err(QuestRefusal::NotNow));
        }
        if !add_item(&tx, character, reward.item, reward.amount)? {
            return Ok(Err(QuestRefusal::BagFull));
        }
        tx.commit()?;
        Ok(Ok(guild))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{LIMITS, NOW, founded, store};
    use super::*;
    use crate::Container;

    const WEEK: i64 = 7 * 86_400;
    const MONSTERS: i32 = 10_002;
    const FISH: i32 = 10_004;

    /// The guild of characters 1 and 2, a week after its founding, and the time.
    fn ready(db: &mut Store) -> (i32, i64) {
        (founded(db), NOW + WEEK)
    }

    fn small(_: usize) -> i32 {
        0
    }

    fn reach(db: &Store, quest: i32) {
        let goal = guild_quest(quest).unwrap().goal;
        db.connection
            .execute(
                "UPDATE guild_quests SET value = ?2 WHERE quest_id = ?1",
                [quest, goal],
            )
            .unwrap();
    }

    #[test]
    fn a_quest_counts_the_deeds_of_members_and_pays_the_guild_once() {
        let mut db = store();
        let (guild, now) = ready(&mut db);
        let quest = guild_quest(FISH).unwrap();
        // Nothing counts before.
        assert!(
            db.guild_deed(&[1], GuildDeed::Fish, now)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            db.accept_guild_quest(2, FISH, small, now).unwrap(),
            Ok(guild)
        );
        let again = db.accept_guild_quest(1, FISH, small, now).unwrap();
        assert_eq!(again, Err(QuestRefusal::NotNow));

        // One deed of two members and a stranger counts once; another deed not at all.
        let progress = db.guild_deed(&[1, 2, 3], GuildDeed::Fish, now).unwrap();
        assert_eq!(progress.len(), 1);
        assert_eq!((progress[0].run.value, progress[0].advanced), (1, true));
        assert!(
            db.guild_deed(&[1], GuildDeed::Boss, now)
                .unwrap()
                .is_empty()
        );
        db.clock().stop(now);
        let known = db.guild(guild).unwrap().unwrap();
        let given: Vec<i64> = known.members.iter().map(|one| one.contribution).collect();
        assert_eq!(given, [quest.contribution; 2]);

        let early = db.finish_guild_quest(1, FISH, now).unwrap();
        assert_eq!(early, Err(QuestRefusal::NotNow));
        for _ in 1..quest.goal {
            db.guild_deed(&[1], GuildDeed::Fish, now).unwrap();
        }
        let more = db.guild_deed(&[1], GuildDeed::Fish, now).unwrap();
        assert_eq!((more[0].run.value, more[0].advanced), (quest.goal, false));
        // At its goal it waits for as long as nobody hands it in.
        let late = now + 2 * quest.seconds();
        assert!(db.fail_guild_quests(late).unwrap().is_empty());
        let paid = db.finish_guild_quest(1, FISH, late).unwrap();
        assert_eq!(paid, Ok((guild, quest.funds)));
        let twice = db.finish_guild_quest(2, FISH, late).unwrap();
        assert_eq!(twice, Err(QuestRefusal::NotNow));
        let known = db.guild(guild).unwrap().unwrap();
        assert_eq!((known.funds, known.exp), (quest.funds, quest.exp));
        let board = db.guild_quest_board(guild, 1, late).unwrap();
        assert_eq!((board.tokens, board.running.len()), (quest.tokens, 0));
        // It can be accepted again, and the next week begins without tokens.
        assert!(db.accept_guild_quest(1, FISH, small, late).unwrap().is_ok());
        let board = db.guild_quest_board(guild, 1, late + WEEK).unwrap();
        assert_eq!(board.tokens, 0);
    }

    #[test]
    fn newcomers_wait_for_the_next_week_and_giving_up_needs_the_right() {
        let mut db = store();
        let (guild, now) = ready(&mut db);
        let founder = db.accept_guild_quest(1, FISH, small, NOW).unwrap();
        assert_eq!(founder, Err(QuestRefusal::Newcomer));
        db.join_guild(3, guild, false, LIMITS, now)
            .unwrap()
            .unwrap();
        assert!(db.guild_quest_board(guild, 3, now).unwrap().newcomer);
        db.accept_guild_quest(2, FISH, small, now).unwrap().unwrap();
        reach(&db, FISH);
        let hand_in = db.finish_guild_quest(3, FISH, now).unwrap();
        assert_eq!(hand_in, Err(QuestRefusal::Newcomer));
        let cancel = db.cancel_guild_quest(2, FISH, now).unwrap();
        assert_eq!(cancel, Err(QuestRefusal::NoAuthority));
        let stranger = db.cancel_guild_quest(4, FISH, now).unwrap();
        assert_eq!(stranger, Err(QuestRefusal::NoGuild));
        assert_eq!(db.cancel_guild_quest(1, FISH, now).unwrap(), Ok(guild));
        let paid = db.finish_guild_quest(1, FISH, now).unwrap();
        assert_eq!(paid, Err(QuestRefusal::NotNow));
    }

    #[test]
    fn a_quest_fails_when_its_time_is_over() {
        let mut db = store();
        let (guild, now) = ready(&mut db);
        db.accept_guild_quest(1, MONSTERS, small, now)
            .unwrap()
            .unwrap();
        let end = now + guild_quest(MONSTERS).unwrap().seconds();
        assert!(db.fail_guild_quests(end - 1).unwrap().is_empty());
        // Nothing counts any more, even when nobody has looked yet.
        assert!(
            db.guild_deed(&[1], GuildDeed::Monster, end)
                .unwrap()
                .is_empty()
        );
        assert_eq!(db.fail_guild_quests(end).unwrap(), [(guild, MONSTERS)]);
        assert!(db.fail_guild_quests(end).unwrap().is_empty());
        assert!(
            db.accept_guild_quest(1, MONSTERS, small, end)
                .unwrap()
                .is_ok()
        );
    }

    #[test]
    fn the_tokens_of_a_week_have_a_limit_and_bring_each_member_its_rewards_once() {
        let mut db = store();
        let (guild, now) = ready(&mut db);
        let reward = tera_assets::guild_weekly_reward(0, 0).unwrap();
        let have = |db: &Store, tokens: i64| {
            db.connection
                .execute(
                    "INSERT OR REPLACE INTO guild_tokens(guild_id, week, tokens)
                     VALUES (?1, ?2, ?3)",
                    params![guild, week(now), tokens],
                )
                .unwrap();
        };
        let take = |db: &mut Store, who| db.take_guild_reward(who, 0, small, now).unwrap();
        have(&db, reward.tokens - 1);
        assert_eq!(take(&mut db, 1), Err(QuestRefusal::NotNow));
        have(&db, reward.tokens);
        // A full bag keeps the reward for later.
        let rows = "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 199)
                    INSERT INTO inventory_items(character_id, item_id, amount, container, slot)
                    SELECT 1, 1, 1, 0, i FROM n";
        db.connection.execute(rows, []).unwrap();
        assert_eq!(take(&mut db, 1), Err(QuestRefusal::BagFull));
        assert!(!db.guild_quest_board(guild, 1, now).unwrap().rewarded[0]);
        db.connection
            .execute("DELETE FROM inventory_items WHERE item_id = 1", [])
            .unwrap();
        for member in [1, 2] {
            assert_eq!(take(&mut db, member), Ok(guild));
            assert_eq!(take(&mut db, member), Err(QuestRefusal::NotNow));
            let bag = db.items(member, Container::Inventory).unwrap();
            let boxes = bag.iter().filter(|item| item.template == reward.item);
            assert_eq!(boxes.count(), 1);
        }
        for step in [-1, 1, 3] {
            let other = db.take_guild_reward(1, step, small, now).unwrap();
            assert_eq!(other, Err(QuestRefusal::NotNow));
        }
        // What runs counts against the limit too.
        let fish = guild_quest(FISH).unwrap();
        have(&db, weekly_tokens(0) - fish.tokens);
        db.accept_guild_quest(1, FISH, small, now).unwrap().unwrap();
        let full = db.accept_guild_quest(1, MONSTERS, small, now).unwrap();
        assert_eq!(full, Err(QuestRefusal::WeekFull));
        // A larger guild may go on.
        assert!(
            db.accept_guild_quest(1, MONSTERS, |_| 1, now)
                .unwrap()
                .is_ok()
        );
    }
}
