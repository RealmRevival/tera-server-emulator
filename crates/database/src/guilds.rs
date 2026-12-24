// SPDX-License-Identifier: AGPL-3.0-only
//! Guilds: founding, membership, ranks and invitations. Every change checks the acting
//! character's guild and rank inside its own transaction, never what a client claims.

mod adverts;
mod applications;
mod emblems;
pub(crate) mod growth;
mod incentive;
pub(crate) mod log;
mod quests;
mod wars;

pub use adverts::{Advert, Adverts, Wish};
pub use applications::{Application, Applied};
pub use growth::{GuildGrowth, GuildSkillRefusal, PerkRefusal, PerkTerms};
pub use incentive::{Incentive, IncentiveRefusal, IncentiveRules};
pub(crate) use log::note;
pub use log::{GuildEntry, GuildEvent};
pub use quests::{
    AUTHORITY_QUESTS, QuestBoard, QuestProgress, QuestRefusal, REWARD_STEPS, RunningQuest,
    weekly_tokens,
};
pub use wars::{
    AUTHORITY_WAR, War, WarAnswer, WarChange, WarDeed, WarLine, WarQuote, WarRefusal, WarSide,
};

use rusqlite::{Connection, OptionalExtension, Result, Row, TransactionBehavior, params};

use crate::{Store, inventory::changes::change_balance};

/// The leader's rank.
pub const LEADER_RANK: i32 = 1;
/// The rank of new members, and of members whose rank is removed.
pub const MEMBER_RANK: i32 = 2;
/// Rank authority to invite players.
pub const AUTHORITY_INVITE: i32 = 1;
/// Rank authority to write the announcement.
pub const AUTHORITY_ANNOUNCE: i32 = 4;
/// Ranks a guild can have.
const RANK_LIMIT: u32 = 30;

/// Why a guild request changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuildRefusal {
    /// The acting character is in a guild already.
    InGuild,
    /// The other character is in a guild already.
    OtherInGuild,
    NameTaken,
    NotEnoughMoney,
    NoSuchGuild,
    NotInvited,
    /// The guild takes in nobody like this character.
    NotTakenIn,
    AlreadyInvited,
    /// The actor's rank lacks the authority.
    NoAuthority,
    Full,
    /// Left a guild too recently; this Unix time ends the wait.
    TooSoon(i64),
    /// The same for the other character.
    OtherTooSoon(i64),
    /// Something the client offers no button for.
    NotAllowed,
}

/// What a guild request came to; a refusal changed nothing.
pub type GuildAnswer<T> = std::result::Result<T, GuildRefusal>;

/// The guild and rank a character carries over its head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildTag {
    pub guild: i32,
    pub name: String,
    pub rank_id: i32,
    pub rank: String,
    /// The name of the guild's emblem, empty without one.
    pub emblem: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildRank {
    pub id: i32,
    pub name: String,
    pub authority: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildMember {
    pub id: i32,
    pub account: String,
    pub name: String,
    pub rank: i32,
    pub level: i32,
    pub race: i32,
    pub class: i32,
    pub gender: i32,
    /// World, guard and section of the last known place.
    pub place: [i32; 3],
    /// Unix time of the last logout.
    pub last_online: i64,
    /// What it did for the guild this week, and in all.
    pub contribution: i64,
    pub total_contribution: i64,
}

/// How a guild takes in players it did not invite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum JoinMethod {
    /// By an application that a member has to accept.
    Application = 1,
    /// At once.
    Open = 2,
    /// Not at all.
    Closed = 3,
}

impl JoinMethod {
    pub fn from_id(id: i32) -> Option<Self> {
        [Self::Application, Self::Open, Self::Closed]
            .into_iter()
            .find(|&method| method as i32 == id)
    }
}

/// What a guild tells players who look for one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recruiting {
    pub introduction: String,
    /// Bits: 1 for PvE, 2 for PvP, 4 for casual play.
    pub play_style: i32,
    pub min_level: i32,
    pub max_level: i32,
    pub join_method: JoinMethod,
}

/// A guild that never said anything takes applications from everybody.
impl Default for Recruiting {
    fn default() -> Self {
        Self {
            introduction: String::new(),
            play_style: 0,
            min_level: 1,
            max_level: tera_assets::max_level(),
            join_method: JoinMethod::Application,
        }
    }
}

/// What a player looks for in a guild.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuildSearch {
    /// Words of the name or the introduction, in any case.
    pub keywords: String,
    /// A level the guild takes in; 0 for any.
    pub level: i32,
    /// The least accounts, and those that are too many.
    pub accounts: Option<(i64, i64)>,
    pub join_method: Option<JoinMethod>,
    /// Bits the guild's play style has to have, all of them.
    pub play_style: i32,
}

/// A guild as a search shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundGuild {
    pub id: i32,
    pub name: String,
    pub accounts: i32,
    /// The name of the emblem, empty without one.
    pub emblem: String,
    pub recruiting: Recruiting,
}

/// A page of a search, counted from 1; no pages without a guild that fits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundGuilds {
    pub guilds: Vec<FoundGuild>,
    pub page: i32,
    pub pages: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guild {
    pub id: i32,
    pub name: String,
    pub leader: i32,
    pub level: i32,
    pub exp: i64,
    pub funds: i64,
    pub announcement: String,
    pub founded: i64,
    /// The name of the emblem, empty without one.
    pub emblem: String,
    pub recruiting: Recruiting,
    /// The skills it learned, and the points left for more.
    pub perks: Vec<i32>,
    pub points: i64,
    pub ranks: Vec<GuildRank>,
    /// Members by character ID.
    pub members: Vec<GuildMember>,
}

impl Guild {
    pub fn member(&self, character: i32) -> Option<&GuildMember> {
        self.members.iter().find(|member| member.id == character)
    }

    pub fn leader_name(&self) -> &str {
        self.member(self.leader)
            .map_or("", |member| member.name.as_str())
    }

    pub fn rank_name(&self, rank: i32) -> &str {
        self.ranks
            .iter()
            .find(|entry| entry.id == rank)
            .map_or("", |entry| entry.name.as_str())
    }

    /// Different accounts among the members.
    pub fn accounts(&self) -> usize {
        self.members
            .iter()
            .map(|member| member.account.as_str())
            .collect::<std::collections::HashSet<_>>()
            .len()
    }
}

/// A guild to found, and what it takes.
pub struct NewGuild<'a> {
    pub name: &'a str,
    pub leader_rank: &'a str,
    pub member_rank: &'a str,
    pub min_level: i32,
    pub cost: i64,
    /// How long founders wait after leaving another guild.
    pub rejoin_seconds: i64,
}

/// How many may join a guild, and how long a character waits after leaving one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuildLimits {
    pub accounts: u32,
    pub characters: u32,
    pub rejoin_seconds: i64,
}

/// A guild someone left, or that ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Departure {
    pub guild: i32,
    pub name: String,
    /// The guild is gone: nobody but its leader was left, or the leader ended it.
    pub disbanded: bool,
    /// Who was in the guild last, without the character that left.
    pub members: Vec<i32>,
}

/// A character's guild, whether it leads it, and the authority of its rank.
pub(crate) struct Seat {
    pub(crate) guild: i32,
    leader: bool,
    authority: i32,
}

impl Seat {
    pub(crate) fn may(&self, authority: i32) -> bool {
        self.leader || self.authority & authority != 0
    }
}

pub(crate) fn seat(db: &Connection, character: i32) -> Result<Option<Seat>> {
    db.prepare_cached(
        "SELECT m.guild_id, g.leader_id = m.character_id, r.authority
         FROM guild_members m
         JOIN guilds g ON g.id = m.guild_id
         JOIN guild_ranks r ON r.guild_id = m.guild_id AND r.id = m.rank_id
         WHERE m.character_id = ?1",
    )?
    .query_row([character], |row| {
        Ok(Seat {
            guild: row.get(0)?,
            leader: row.get(1)?,
            authority: row.get(2)?,
        })
    })
    .optional()
}

/// The guild `character` leads.
fn led_guild(db: &Connection, character: i32) -> Result<Option<i32>> {
    Ok(seat(db, character)?
        .filter(|seat| seat.leader)
        .map(|seat| seat.guild))
}

/// How long an invitation stays open (an emulator choice).
const INVITATION_SECONDS: i64 = 14 * 86_400;

/// The condition for an invitation `i` to be open, with the oldest time that counts as `?{oldest}`:
/// it is recent, and whoever sent it is still in the guild and may still invite.
fn open_invitation(oldest: u8) -> String {
    format!(
        "EXISTS (SELECT 1 FROM guild_invitation_times t
                 WHERE t.character_id = i.character_id AND t.guild_id = i.guild_id
                   AND t.invited > ?{oldest})
         AND EXISTS (SELECT 1 FROM guild_members m
                     JOIN guilds g ON g.id = m.guild_id
                     JOIN guild_ranks r ON r.guild_id = m.guild_id AND r.id = m.rank_id
                     WHERE m.character_id = i.inviter_id AND m.guild_id = i.guild_id
                       AND (g.leader_id = i.inviter_id OR r.authority & {AUTHORITY_INVITE}))"
    )
}

/// The condition that the reader `?{reader}` does not block the character `c`.
fn not_blocked(reader: u8) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM character_blocked_users b
                     WHERE b.character_id = ?{reader} AND b.blocked_name = c.name)"
    )
}

/// Guild names that differ only in case are the same name.
fn name_key(name: &str) -> String {
    name.to_lowercase()
}

/// When `character` may be in a guild again, if it left one too recently.
fn wait(db: &Connection, character: i32, rejoin_seconds: i64, now: i64) -> Result<Option<i64>> {
    let left: Option<i64> = db
        .query_row(
            "SELECT left_at FROM guild_departures WHERE character_id = ?1",
            [character],
            |row| row.get(0),
        )
        .optional()?;
    Ok(left
        .map(|left| left + rejoin_seconds)
        .filter(|&until| now < until))
}

/// The recruiting data in the five columns of `row` from `first` on, or what a guild without any
/// has.
fn recruiting_in(row: &Row<'_>, first: usize) -> Result<Recruiting> {
    let Some(introduction) = row.get(first)? else {
        return Ok(Recruiting::default());
    };
    let method = row.get(first + 4)?;
    Ok(Recruiting {
        introduction,
        play_style: row.get(first + 1)?,
        min_level: row.get(first + 2)?,
        max_level: row.get(first + 3)?,
        join_method: JoinMethod::from_id(method).unwrap_or(JoinMethod::Closed),
    })
}

/// What `guild` says about itself.
fn recruiting(db: &Connection, guild: i32) -> Result<Recruiting> {
    let said = db
        .prepare_cached(
            "SELECT introduction, play_style, min_level, max_level, join_method
             FROM guild_recruiting WHERE guild_id = ?1",
        )?
        .query_row([guild], |row| recruiting_in(row, 0))
        .optional()?;
    Ok(said.unwrap_or_default())
}

fn guild_name(db: &Connection, guild: i32) -> Result<Option<String>> {
    db.query_row("SELECT name FROM guilds WHERE id = ?1", [guild], |row| {
        row.get(0)
    })
    .optional()
}

fn member_ids(db: &Connection, guild: i32) -> Result<Vec<i32>> {
    db.prepare_cached(
        "SELECT character_id FROM guild_members WHERE guild_id = ?1 ORDER BY character_id",
    )?
    .query_map([guild], |row| row.get(0))?
    .collect()
}

fn enroll(db: &Connection, character: i32, guild: i32, rank: i32, now: i64) -> Result<()> {
    db.execute(
        "INSERT INTO guild_members(character_id, guild_id, rank_id) VALUES (?1, ?2, ?3)",
        params![character, guild, rank],
    )?;
    db.execute(
        "INSERT INTO guild_joined(character_id, joined) VALUES (?1, ?2)",
        params![character, now],
    )?;
    for ended in ["guild_invitations", "guild_applications", "guild_adverts"] {
        db.execute(
            &format!("DELETE FROM {ended} WHERE character_id = ?1"),
            [character],
        )?;
    }
    Ok(())
}

/// Makes `character` a member of `guild` when there is room and its wait is over.
fn admit(
    db: &Connection,
    character: i32,
    guild: i32,
    limits: GuildLimits,
    now: i64,
) -> Result<GuildAnswer<()>> {
    if seat(db, character)?.is_some() {
        return Ok(Err(GuildRefusal::InGuild));
    }
    // Another character of an account that is in counts against the characters only.
    let (characters, accounts, known): (u32, u32, bool) = db.query_row(
        "SELECT COUNT(*), COUNT(DISTINCT c.account_name),
                COALESCE(MAX(c.account_name =
                    (SELECT account_name FROM characters WHERE id = ?2)), 0)
         FROM guild_members m JOIN characters c ON c.id = m.character_id
         WHERE m.guild_id = ?1",
        [guild, character],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if characters >= limits.characters || (accounts >= limits.accounts && !known) {
        return Ok(Err(GuildRefusal::Full));
    }
    if let Some(until) = wait(db, character, limits.rejoin_seconds, now)? {
        return Ok(Err(GuildRefusal::TooSoon(until)));
    }
    enroll(db, character, guild, MEMBER_RANK, now)?;
    let name = log::name(db, character)?;
    note(db, guild, GuildEvent::Joined, 0, [&name, ""])?;
    Ok(Ok(()))
}

/// Ends a guild that has nobody but its leader. Returns who is left and whether it ended.
pub(crate) fn settle(db: &Connection, guild: i32) -> Result<(Vec<i32>, bool)> {
    let members = member_ids(db, guild)?;
    let disbanded = members.len() <= 1;
    if disbanded {
        db.execute("DELETE FROM guilds WHERE id = ?1", [guild])?;
    }
    Ok((members, disbanded))
}

/// Takes `character` and the invitations it sent out of `guild`, starts its wait and ends a
/// guild left with its leader. `how` it left is for the log.
fn depart(
    db: &Connection,
    character: i32,
    guild: i32,
    now: i64,
    how: GuildEvent,
) -> Result<Departure> {
    let name = guild_name(db, guild)?.unwrap_or_default();
    note(db, guild, how, 0, [&log::name(db, character)?, ""])?;
    db.execute(
        "DELETE FROM guild_members WHERE character_id = ?1 AND guild_id = ?2",
        params![character, guild],
    )?;
    db.execute(
        "DELETE FROM guild_invitations WHERE inviter_id = ?1",
        [character],
    )?;
    db.execute(
        "INSERT INTO guild_departures(character_id, left_at) VALUES (?1, ?2)
         ON CONFLICT(character_id) DO UPDATE SET left_at = excluded.left_at",
        params![character, now],
    )?;
    let (members, disbanded) = settle(db, guild)?;
    Ok(Departure {
        guild,
        name,
        disbanded,
        members,
    })
}

impl Store {
    /// The guild `character` belongs to.
    pub fn guild_of(&self, character: i32) -> Result<Option<i32>> {
        Ok(seat(&self.connection, character)?.map(|seat| seat.guild))
    }

    pub fn guild_tag(&self, character: i32) -> Result<Option<GuildTag>> {
        let tag = self
            .connection
            .prepare_cached(
                "SELECT g.id, g.name, r.id, r.name FROM guild_members m
                 JOIN guilds g ON g.id = m.guild_id
                 JOIN guild_ranks r ON r.guild_id = m.guild_id AND r.id = m.rank_id
                 WHERE m.character_id = ?1",
            )?
            .query_row([character], |row| {
                Ok(GuildTag {
                    guild: row.get(0)?,
                    name: row.get(1)?,
                    rank_id: row.get(2)?,
                    rank: row.get(3)?,
                    emblem: String::new(),
                })
            })
            .optional()?;
        match tag {
            Some(tag) => Ok(Some(GuildTag {
                emblem: emblems::emblem_name(&self.connection, tag.guild)?,
                ..tag
            })),
            None => Ok(None),
        }
    }

    /// Whether the rank of `character` may invite players.
    pub fn may_invite(&self, character: i32) -> Result<bool> {
        Ok(seat(&self.connection, character)?.is_some_and(|seat| seat.may(AUTHORITY_INVITE)))
    }

    /// When `character` may found or join a guild again, if it left one too recently.
    pub fn guild_wait(&self, character: i32, rejoin_seconds: i64, now: i64) -> Result<Option<i64>> {
        wait(&self.connection, character, rejoin_seconds, now)
    }

    pub fn guild_name(&self, guild: i32) -> Result<Option<String>> {
        guild_name(&self.connection, guild)
    }

    /// The guild called `name` in any case.
    pub fn guild_named(&self, name: &str) -> Result<Option<i32>> {
        self.connection
            .query_row(
                "SELECT id FROM guilds WHERE name_key = ?1",
                [name_key(name)],
                |row| row.get(0),
            )
            .optional()
    }

    /// A page of the guilds that fit `search`, without the one of `searcher`: those of the
    /// highest level first, then those with the most characters. Accounts take a look at every
    /// character, so only the guilds of the page are counted, and those whose size is in doubt.
    pub fn search_guilds(
        &self,
        searcher: i32,
        search: &GuildSearch,
        page: i32,
        per_page: usize,
    ) -> Result<FoundGuilds> {
        let nothing = Recruiting::default();
        let fitting: Vec<(FoundGuild, i64)> = self
            .connection
            .prepare_cached(
                "SELECT g.id, g.name,
                        (SELECT COUNT(*) FROM guild_members m WHERE m.guild_id = g.id) AS members,
                        r.introduction, r.play_style, r.min_level, r.max_level, r.join_method
                 FROM guilds g
                 LEFT JOIN guild_recruiting r ON r.guild_id = g.id
                 WHERE g.id IS NOT (SELECT guild_id FROM guild_members WHERE character_id = ?1)
                   AND (?2 = 0 OR ?2 BETWEEN COALESCE(r.min_level, ?3) AND COALESCE(r.max_level, ?4))
                   AND (?5 = 0 OR COALESCE(r.join_method, ?6) = ?5)
                   AND COALESCE(r.play_style, 0) & ?7 = ?7
                 ORDER BY g.level DESC, members DESC, g.id",
            )?
            .query_map(
                params![
                    searcher,
                    search.level,
                    nothing.min_level,
                    nothing.max_level,
                    search.join_method.map_or(0, |method| method as i32),
                    nothing.join_method as i32,
                    search.play_style,
                ],
                |row| {
                    let guild = FoundGuild {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        accounts: 0,
                        emblem: String::new(),
                        recruiting: recruiting_in(row, 3)?,
                    };
                    Ok((guild, row.get(2)?))
                },
            )?
            .collect::<Result<_>>()?;
        // SQLite folds the case of ASCII letters only.
        let keywords = search.keywords.to_lowercase();
        let mut found = Vec::new();
        for (guild, members) in fitting {
            let name = name_key(&guild.name);
            // The text is kept as the client draws it, with these two letters escaped.
            let introduction = guild.recruiting.introduction.replace("&lt;", "<");
            let introduction = introduction.replace("&gt;", ">").to_lowercase();
            let mut words = keywords.split_whitespace();
            if words.all(|word| name.contains(word) || introduction.contains(word))
                && self.has_size(guild.id, members, search.accounts)?
            {
                found.push(guild);
            }
        }
        let pages = found.len().div_ceil(per_page);
        let page = usize::try_from(page).unwrap_or(1).clamp(1, pages.max(1));
        let shown = found.into_iter().skip((page - 1) * per_page).take(per_page);
        let guilds = shown.map(|guild| {
            Ok(FoundGuild {
                accounts: self.guild_accounts(guild.id)?,
                emblem: emblems::emblem_name(&self.connection, guild.id)?,
                ..guild
            })
        });
        Ok(FoundGuilds {
            guilds: guilds.collect::<Result<_>>()?,
            page: page as i32,
            pages: pages as i32,
        })
    }

    /// Whether `guild` with `members` characters has at least the first and less than the second
    /// number of accounts. There are never more accounts than characters.
    fn has_size(&self, guild: i32, members: i64, size: Option<(i64, i64)>) -> Result<bool> {
        let Some((least, too_many)) = size else {
            return Ok(true);
        };
        if members < least {
            return Ok(false);
        }
        if least <= 1 && members < too_many {
            return Ok(true);
        }
        let accounts = i64::from(self.recent_accounts(guild, members)?);
        Ok((least..too_many).contains(&accounts))
    }

    /// The accounts of `guild`, counted anew when the number of its members changed or the last
    /// count is a minute old: a search may need those of every guild.
    fn recent_accounts(&self, guild: i32, members: i64) -> Result<i32> {
        const KEPT: std::time::Duration = std::time::Duration::from_secs(60);
        let known = self.guild_sizes.borrow().get(&guild).copied();
        if let Some((counted, for_members, accounts)) = known
            && for_members == members
            && counted.elapsed() < KEPT
        {
            return Ok(accounts);
        }
        let accounts = self.guild_accounts(guild)?;
        let counted = std::time::Instant::now();
        let mut sizes = self.guild_sizes.borrow_mut();
        sizes.insert(guild, (counted, members, accounts));
        Ok(accounts)
    }

    fn guild_accounts(&self, guild: i32) -> Result<i32> {
        self.connection
            .prepare_cached(
                "SELECT COUNT(DISTINCT c.account_name)
                 FROM guild_members m JOIN characters c ON c.id = m.character_id
                 WHERE m.guild_id = ?1",
            )?
            .query_row([guild], |row| row.get(0))
    }

    /// The guild with its ranks and members.
    pub fn guild(&self, id: i32) -> Result<Option<Guild>> {
        let Some(mut guild) = self
            .connection
            .prepare_cached(
                "SELECT id, name, leader_id, level, exp, funds, announcement, founded
                 FROM guilds WHERE id = ?1",
            )?
            .query_row([id], |row| {
                Ok(Guild {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    leader: row.get(2)?,
                    level: row.get(3)?,
                    exp: row.get(4)?,
                    funds: row.get(5)?,
                    announcement: row.get(6)?,
                    founded: row.get(7)?,
                    emblem: String::new(),
                    recruiting: Recruiting::default(),
                    perks: Vec::new(),
                    points: 0,
                    ranks: Vec::new(),
                    members: Vec::new(),
                })
            })
            .optional()?
        else {
            return Ok(None);
        };
        guild.recruiting = recruiting(&self.connection, id)?;
        guild.emblem = emblems::emblem_name(&self.connection, id)?;
        guild.perks = self.guild_perks(id)?;
        guild.points = self.guild_points(id, guild.level)?;
        guild.ranks = self
            .connection
            .prepare_cached(
                "SELECT id, name, authority FROM guild_ranks WHERE guild_id = ?1 ORDER BY id",
            )?
            .query_map([id], |row| {
                Ok(GuildRank {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    authority: row.get(2)?,
                })
            })?
            .collect::<Result<_>>()?;
        guild.members = self
            .connection
            .prepare_cached(
                "SELECT c.id, c.account_name, c.name, m.rank_id, c.level, c.race, c.class,
                        c.gender, c.world_id, c.guard_id, c.section_id,
                        COALESCE(NULLIF(c.last_logout_time, 0), c.created_at_unix),
                        IIF(w.week = ?2, w.weekly, 0), COALESCE(w.total, 0)
                 FROM guild_members m JOIN characters c ON c.id = m.character_id
                 LEFT JOIN guild_contributions w ON w.character_id = c.id
                 WHERE m.guild_id = ?1 ORDER BY c.id",
            )?
            .query_map(params![id, growth::week(self.clock().now())], |row| {
                Ok(GuildMember {
                    id: row.get(0)?,
                    account: row.get(1)?,
                    name: row.get(2)?,
                    rank: row.get(3)?,
                    level: row.get(4)?,
                    race: row.get(5)?,
                    class: row.get(6)?,
                    gender: row.get(7)?,
                    place: [row.get(8)?, row.get(9)?, row.get(10)?],
                    last_online: row.get(11)?,
                    contribution: row.get(12)?,
                    total_contribution: row.get(13)?,
                })
            })?
            .collect::<Result<_>>()?;
        Ok(Some(guild))
    }

    /// Founds a guild led by `founder` with `other` as its first member; the founder pays.
    pub fn found_guild(
        &mut self,
        founder: i32,
        other: i32,
        new: &NewGuild<'_>,
        now: i64,
    ) -> Result<GuildAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if seat(&tx, founder)?.is_some() {
            return Ok(Err(GuildRefusal::InGuild));
        }
        if founder == other || seat(&tx, other)?.is_some() {
            return Ok(Err(GuildRefusal::OtherInGuild));
        }
        let level: Option<i32> = tx
            .query_row(
                "SELECT level FROM characters WHERE id = ?1",
                [founder],
                |row| row.get(0),
            )
            .optional()?;
        if level.is_none_or(|level| level < new.min_level) {
            return Ok(Err(GuildRefusal::NotAllowed));
        }
        if let Some(until) = wait(&tx, founder, new.rejoin_seconds, now)? {
            return Ok(Err(GuildRefusal::TooSoon(until)));
        }
        if let Some(until) = wait(&tx, other, new.rejoin_seconds, now)? {
            return Ok(Err(GuildRefusal::OtherTooSoon(until)));
        }
        let guild: Option<i32> = tx
            .query_row(
                "INSERT INTO guilds(name, name_key, leader_id, founded) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(name_key) DO NOTHING RETURNING id",
                params![new.name, name_key(new.name), founder, now],
                |row| row.get(0),
            )
            .optional()?;
        let Some(guild) = guild else {
            return Ok(Err(GuildRefusal::NameTaken));
        };
        if change_balance(&tx, founder, -new.cost)?.is_none() {
            return Ok(Err(GuildRefusal::NotEnoughMoney));
        }
        for (rank, name) in [
            (LEADER_RANK, new.leader_rank),
            (MEMBER_RANK, new.member_rank),
        ] {
            tx.execute(
                "INSERT INTO guild_ranks(guild_id, id, name) VALUES (?1, ?2, ?3)",
                params![guild, rank, name],
            )?;
        }
        enroll(&tx, founder, guild, LEADER_RANK, now)?;
        enroll(&tx, other, guild, MEMBER_RANK, now)?;
        note(&tx, guild, GuildEvent::Founded, founder, ["", ""])?;
        let first = log::name(&tx, other)?;
        note(&tx, guild, GuildEvent::Joined, 0, [&first, ""])?;
        tx.commit()?;
        Ok(Ok(guild))
    }

    /// Makes `character` a member. `invited` asks for an invitation; the other founders of a
    /// new guild need none.
    pub fn join_guild(
        &mut self,
        character: i32,
        guild: i32,
        invited: bool,
        limits: GuildLimits,
        now: i64,
    ) -> Result<GuildAnswer<()>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if seat(&tx, character)?.is_some() {
            return Ok(Err(GuildRefusal::InGuild));
        }
        if guild_name(&tx, guild)?.is_none() {
            return Ok(Err(GuildRefusal::NoSuchGuild));
        }
        if invited
            && !tx.query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM guild_invitations i
                                   WHERE i.character_id = ?1 AND i.guild_id = ?2 AND {})",
                    open_invitation(3)
                ),
                params![character, guild, now - INVITATION_SECONDS],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Ok(Err(GuildRefusal::NotInvited));
        }
        if let Err(refusal) = admit(&tx, character, guild, limits, now)? {
            return Ok(Err(refusal));
        }
        tx.commit()?;
        Ok(Ok(()))
    }

    /// Leaves an invitation to `inviter`'s guild with `target`. Returns the guild's name.
    pub fn invite_to_guild(
        &mut self,
        inviter: i32,
        target: i32,
        now: i64,
    ) -> Result<GuildAnswer<String>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(seat) = seat(&tx, inviter)? else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        if !seat.may(AUTHORITY_INVITE) {
            return Ok(Err(GuildRefusal::NoAuthority));
        }
        if self::seat(&tx, target)?.is_some() {
            return Ok(Err(GuildRefusal::OtherInGuild));
        }
        // One that is over makes room.
        tx.execute(
            &format!(
                "DELETE FROM guild_invitations AS i
                 WHERE i.character_id = ?1 AND i.guild_id = ?2 AND NOT ({})",
                open_invitation(3)
            ),
            params![target, seat.guild, now - INVITATION_SECONDS],
        )?;
        let added = tx.execute(
            "INSERT INTO guild_invitations(character_id, guild_id, inviter_id)
             VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
            [target, seat.guild, inviter],
        )?;
        if added == 0 {
            return Ok(Err(GuildRefusal::AlreadyInvited));
        }
        tx.execute(
            "INSERT INTO guild_invitation_times(character_id, guild_id, invited)
             VALUES (?1, ?2, ?3)",
            params![target, seat.guild, now],
        )?;
        let name = guild_name(&tx, seat.guild)?.unwrap_or_default();
        tx.commit()?;
        Ok(Ok(name))
    }

    /// The guilds whose invitation is open for `character`, by ID.
    pub fn guild_invitations(&self, character: i32, now: i64) -> Result<Vec<i32>> {
        self.connection
            .prepare_cached(&format!(
                "SELECT i.guild_id FROM guild_invitations i
                 WHERE i.character_id = ?1 AND {} ORDER BY i.guild_id",
                open_invitation(2)
            ))?
            .query_map(params![character, now - INVITATION_SECONDS], |row| {
                row.get(0)
            })?
            .collect()
    }

    /// Turns down the invitation of `guild`; `false` when there was none.
    pub fn decline_guild(&self, character: i32, guild: i32) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM guild_invitations WHERE character_id = ?1 AND guild_id = ?2",
            [character, guild],
        )? != 0)
    }

    /// `character` leaves its guild. The leader cannot.
    pub fn leave_guild(&mut self, character: i32, now: i64) -> Result<GuildAnswer<Departure>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(seat) = seat(&tx, character)?.filter(|seat| !seat.leader) else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        let departure = depart(&tx, character, seat.guild, now, GuildEvent::Left)?;
        tx.commit()?;
        Ok(Ok(departure))
    }

    /// The leader removes `target`, another member.
    pub fn banish_guild_member(
        &mut self,
        leader: i32,
        target: i32,
        now: i64,
    ) -> Result<GuildAnswer<Departure>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        if !seat(&tx, target)?.is_some_and(|seat| seat.guild == guild && !seat.leader) {
            return Ok(Err(GuildRefusal::NotAllowed));
        }
        let departure = depart(&tx, target, guild, now, GuildEvent::Banished)?;
        tx.commit()?;
        Ok(Ok(departure))
    }

    /// The leader ends the guild, whoever is still in it.
    pub fn disband_guild(&mut self, leader: i32) -> Result<GuildAnswer<Departure>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        let departure = Departure {
            guild,
            name: guild_name(&tx, guild)?.unwrap_or_default(),
            disbanded: true,
            members: member_ids(&tx, guild)?,
        };
        tx.execute("DELETE FROM guilds WHERE id = ?1", [guild])?;
        tx.commit()?;
        Ok(Ok(departure))
    }

    /// The leader hands the guild to the member called `name` and becomes an ordinary member. A
    /// member that waits for its deletion cannot lead.
    /// Returns the guild and its new leader.
    pub fn change_guild_leader(
        &mut self,
        leader: i32,
        name: &str,
    ) -> Result<GuildAnswer<(i32, i32)>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        let target: Option<i32> = tx
            .query_row(
                "SELECT c.id FROM characters c JOIN guild_members m ON m.character_id = c.id
                 WHERE c.name = ?1 AND m.guild_id = ?2 AND c.id != ?3
                   AND c.id NOT IN (SELECT character_id FROM character_deletions)",
                params![name, guild, leader],
                |row| row.get(0),
            )
            .optional()?;
        let Some(target) = target else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        tx.execute(
            "UPDATE guilds SET leader_id = ?2 WHERE id = ?1",
            [guild, target],
        )?;
        for (character, rank) in [(leader, MEMBER_RANK), (target, LEADER_RANK)] {
            tx.execute(
                "UPDATE guild_members SET rank_id = ?2 WHERE character_id = ?1",
                [character, rank],
            )?;
        }
        let new = log::name(&tx, target)?;
        note(&tx, guild, GuildEvent::NewLeader, leader, [&new, ""])?;
        tx.commit()?;
        Ok(Ok((guild, target)))
    }

    /// The leader adds a rank without authority.
    pub fn add_guild_rank(
        &mut self,
        leader: i32,
        name: &str,
    ) -> Result<GuildAnswer<(i32, GuildRank)>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        let (count, id, taken): (u32, i32, bool) = tx.query_row(
            "SELECT COUNT(*), MAX(id) + 1, COALESCE(MAX(name = ?2), 0)
             FROM guild_ranks WHERE guild_id = ?1",
            params![guild, name],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        if count >= RANK_LIMIT || taken {
            return Ok(Err(GuildRefusal::NotAllowed));
        }
        tx.execute(
            "INSERT INTO guild_ranks(guild_id, id, name) VALUES (?1, ?2, ?3)",
            params![guild, id, name],
        )?;
        note(&tx, guild, GuildEvent::RankAdded, 0, [name, ""])?;
        tx.commit()?;
        let rank = GuildRank {
            id,
            name: name.into(),
            authority: 0,
        };
        Ok(Ok((guild, rank)))
    }

    /// The leader removes a rank; who had it becomes an ordinary member. The first two ranks
    /// stay.
    pub fn remove_guild_rank(&mut self, leader: i32, rank: i32) -> Result<GuildAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)?.filter(|_| rank > MEMBER_RANK) else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        let name = log::rank(&tx, guild, rank)?;
        tx.execute(
            "UPDATE guild_members SET rank_id = ?3 WHERE guild_id = ?1 AND rank_id = ?2",
            [guild, rank, MEMBER_RANK],
        )?;
        let removed = tx.execute(
            "DELETE FROM guild_ranks WHERE guild_id = ?1 AND id = ?2",
            [guild, rank],
        )?;
        if removed == 0 {
            return Ok(Err(GuildRefusal::NotAllowed));
        }
        note(&tx, guild, GuildEvent::RankRemoved, leader, [&name, ""])?;
        tx.commit()?;
        Ok(Ok(guild))
    }

    /// The leader renames a rank and sets its authority. The leader's own rank keeps its name.
    pub fn edit_guild_rank(&mut self, leader: i32, rank: &GuildRank) -> Result<GuildAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        let old: Option<String> = tx
            .query_row(
                "SELECT name FROM guild_ranks WHERE guild_id = ?1 AND id = ?2",
                [guild, rank.id],
                |row| row.get(0),
            )
            .optional()?;
        let taken: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM guild_ranks
                           WHERE guild_id = ?1 AND id != ?2 AND name = ?3)",
            params![guild, rank.id, rank.name],
            |row| row.get(0),
        )?;
        if taken || old.is_none_or(|old| rank.id == LEADER_RANK && old != rank.name) {
            return Ok(Err(GuildRefusal::NotAllowed));
        }
        tx.execute(
            "UPDATE guild_ranks SET name = ?3, authority = ?4 WHERE guild_id = ?1 AND id = ?2",
            params![guild, rank.id, rank.name, rank.authority],
        )?;
        tx.commit()?;
        Ok(Ok(guild))
    }

    /// The leader gives another member an existing rank other than the leader's.
    pub fn set_guild_member_rank(
        &mut self,
        leader: i32,
        target: i32,
        rank: i32,
    ) -> Result<GuildAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)?.filter(|_| target != leader) else {
            return Ok(Err(GuildRefusal::NotAllowed));
        };
        let changed = tx.execute(
            "UPDATE guild_members SET rank_id = ?3
             WHERE character_id = ?1 AND guild_id = ?2 AND ?3 != ?4
               AND EXISTS(SELECT 1 FROM guild_ranks WHERE guild_id = ?2 AND id = ?3)",
            [target, guild, rank, LEADER_RANK],
        )?;
        if changed == 0 {
            return Ok(Err(GuildRefusal::NotAllowed));
        }
        let about = [log::name(&tx, target)?, log::rank(&tx, guild, rank)?];
        note(
            &tx,
            guild,
            GuildEvent::RankGiven,
            leader,
            [&about[0], &about[1]],
        )?;
        tx.commit()?;
        Ok(Ok(guild))
    }

    /// Changes the announcement; the writer's rank needs the authority for it.
    pub fn set_guild_announcement(&mut self, writer: i32, text: &str) -> Result<GuildAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(seat) = seat(&tx, writer)?.filter(|seat| seat.may(AUTHORITY_ANNOUNCE)) else {
            return Ok(Err(GuildRefusal::NoAuthority));
        };
        tx.execute(
            "UPDATE guilds SET announcement = ?2 WHERE id = ?1",
            params![seat.guild, text],
        )?;
        let name = log::name(&tx, writer)?;
        note(
            &tx,
            seat.guild,
            GuildEvent::Announcement,
            writer,
            [&name, ""],
        )?;
        tx.commit()?;
        Ok(Ok(seat.guild))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::Path;

    use tera_protocol::packets::C_CREATE_USER;

    use super::*;

    pub(crate) const LIMITS: GuildLimits = GuildLimits {
        accounts: 3,
        characters: 4,
        rejoin_seconds: 100,
    };
    pub(crate) const NOW: i64 = 1_000;

    /// Characters 1 to 6 on accounts a, b, c, d, a, a: old and rich enough for a guild.
    pub(crate) fn store() -> Store {
        let db = Store::open(Path::new(":memory:")).unwrap();
        for (index, account) in ["a", "b", "c", "d", "a", "a"].into_iter().enumerate() {
            let request = C_CREATE_USER {
                Name: format!("Hero{}", index + 1),
                ..Default::default()
            };
            assert!(db.create(account, &request).unwrap());
        }
        db.connection
            .execute("UPDATE characters SET level = 8, money = 1500", [])
            .unwrap();
        db
    }

    pub(crate) fn new(name: &str) -> NewGuild<'_> {
        NewGuild {
            name,
            leader_rank: "Master",
            member_rank: "Recruit",
            min_level: 8,
            cost: 1_000,
            rejoin_seconds: LIMITS.rejoin_seconds,
        }
    }

    pub(crate) fn founded(db: &mut Store) -> i32 {
        db.found_guild(1, 2, &new("Wolves"), NOW).unwrap().unwrap()
    }

    pub(crate) fn members(db: &Store, guild: i32) -> Vec<(i32, i32)> {
        db.guild(guild)
            .unwrap()
            .unwrap()
            .members
            .iter()
            .map(|member| (member.id, member.rank))
            .collect()
    }

    #[test]
    fn founding_takes_the_money_once_and_only_with_a_free_name() {
        let mut db = store();
        let guild = founded(&mut db);
        assert_eq!(members(&db, guild), [(1, LEADER_RANK), (2, MEMBER_RANK)]);
        assert_eq!(db.money(1).unwrap(), 500);
        let saved = db.guild(guild).unwrap().unwrap();
        assert_eq!((saved.leader_name(), saved.accounts()), ("Hero1", 2));
        assert_eq!(db.guild_tag(2).unwrap().unwrap().rank, "Recruit");
        assert_eq!(db.list("b").unwrap()[0].Guild, "Wolves");

        // The second founder of the same name keeps the money.
        assert_eq!(
            db.found_guild(3, 4, &new("WOLVES"), NOW).unwrap(),
            Err(GuildRefusal::NameTaken)
        );
        assert_eq!(db.money(3).unwrap(), 1_500);
        assert_eq!(
            db.found_guild(1, 3, &new("Bears"), NOW).unwrap(),
            Err(GuildRefusal::InGuild)
        );
        assert_eq!(
            db.found_guild(3, 2, &new("Bears"), NOW).unwrap(),
            Err(GuildRefusal::OtherInGuild)
        );
        // Neither a poor nor a low-level founder leaves half a guild behind.
        for (change, refusal) in [
            ("money = 999", GuildRefusal::NotEnoughMoney),
            ("money = 1500, level = 7", GuildRefusal::NotAllowed),
        ] {
            db.connection
                .execute(&format!("UPDATE characters SET {change} WHERE id = 3"), [])
                .unwrap();
            assert_eq!(
                db.found_guild(3, 4, &new("Bears"), NOW).unwrap(),
                Err(refusal)
            );
            assert_eq!(db.guild_named("Bears").unwrap(), None);
        }
    }

    #[test]
    fn only_one_of_two_invitations_can_be_accepted() {
        let mut db = store();
        let wolves = founded(&mut db);
        let bears = db.found_guild(3, 4, &new("Bears"), NOW).unwrap().unwrap();
        assert_eq!(db.invite_to_guild(1, 5, NOW).unwrap(), Ok("Wolves".into()));
        assert_eq!(db.invite_to_guild(3, 5, NOW).unwrap(), Ok("Bears".into()));
        assert_eq!(
            db.invite_to_guild(1, 5, NOW).unwrap(),
            Err(GuildRefusal::AlreadyInvited)
        );
        assert_eq!(db.guild_invitations(5, NOW).unwrap(), [wolves, bears]);
        assert_eq!(db.join_guild(5, bears, true, LIMITS, NOW).unwrap(), Ok(()));
        assert_eq!(
            db.join_guild(5, wolves, true, LIMITS, NOW).unwrap(),
            Err(GuildRefusal::InGuild)
        );
        assert!(db.guild_invitations(5, NOW).unwrap().is_empty());
        assert_eq!(
            db.invite_to_guild(1, 5, NOW).unwrap(),
            Err(GuildRefusal::OtherInGuild)
        );
        // Nobody joins without an invitation. One ends with its sender's membership, so that
        // somebody else can invite again, and can be turned down.
        assert_eq!(
            db.join_guild(6, wolves, true, LIMITS, NOW).unwrap(),
            Err(GuildRefusal::NotInvited)
        );
        db.edit_guild_rank(
            3,
            &GuildRank {
                id: MEMBER_RANK,
                name: "Recruit".into(),
                authority: AUTHORITY_INVITE,
            },
        )
        .unwrap()
        .unwrap();
        db.invite_to_guild(4, 6, NOW).unwrap().unwrap();
        db.leave_guild(4, NOW).unwrap().unwrap();
        assert!(db.guild_invitations(6, NOW).unwrap().is_empty());
        assert_eq!(
            db.join_guild(6, bears, true, LIMITS, NOW).unwrap(),
            Err(GuildRefusal::NotInvited)
        );
        assert_eq!(db.invite_to_guild(3, 6, NOW).unwrap(), Ok("Bears".into()));
        assert!(db.decline_guild(6, bears).unwrap());
        assert!(!db.decline_guild(6, bears).unwrap());
    }

    #[test]
    fn an_invitation_ends_with_time_and_with_the_right_of_its_sender() {
        let mut db = store();
        let guild = founded(&mut db);
        db.connection
            .execute("UPDATE guild_ranks SET authority = 1 WHERE id = 2", [])
            .unwrap();
        assert!(db.invite_to_guild(2, 3, NOW).unwrap().is_ok());
        let end = NOW + INVITATION_SECONDS;
        assert_eq!(db.guild_invitations(3, end - 1).unwrap(), [guild]);
        assert!(db.guild_invitations(3, end).unwrap().is_empty());
        let late = db.join_guild(3, guild, true, LIMITS, end).unwrap();
        assert_eq!(late, Err(GuildRefusal::NotInvited));
        // A new one is possible then.
        assert!(db.invite_to_guild(2, 3, end).unwrap().is_ok());
        assert_eq!(db.guild_invitations(3, end).unwrap(), [guild]);

        db.connection
            .execute("UPDATE guild_ranks SET authority = 0 WHERE id = 2", [])
            .unwrap();
        assert!(db.guild_invitations(3, end).unwrap().is_empty());
        let without = db.join_guild(3, guild, true, LIMITS, end).unwrap();
        assert_eq!(without, Err(GuildRefusal::NotInvited));
        assert!(db.invite_to_guild(1, 3, end).unwrap().is_ok());
        let joined = db.join_guild(3, guild, true, LIMITS, end).unwrap();
        assert_eq!(joined, Ok(()));
    }

    #[test]
    fn a_guild_of_an_older_database_keeps_its_invitations() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("old.db");
        let added = [
            "guild_invitation_times",
            "guild_recruiting",
            "guild_applications",
            "guild_adverts",
        ];
        let mut db = Store::open(&path).unwrap();
        for (account, name) in [("a", "Alice"), ("b", "Boris"), ("c", "Clara")] {
            let character = tera_protocol::packets::C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(db.create(account, &character).unwrap());
        }
        db.connection
            .execute("UPDATE characters SET level = 10, money = 1000000", [])
            .unwrap();
        let guild = founded(&mut db);
        db.invite_to_guild(1, 3, NOW).unwrap().unwrap();
        for table in added {
            let drop = format!("DROP TABLE {table}");
            db.connection.execute_batch(&drop).unwrap();
        }
        drop(db);

        let mut db = Store::open(&path).unwrap();
        let kept = db.guild(guild).unwrap().unwrap();
        assert_eq!((&*kept.name, kept.members.len()), ("Wolves", 2));
        assert_eq!(kept.recruiting, Recruiting::default());
        // Its time begins with this start.
        let now: i64 = db
            .connection
            .query_row("SELECT CAST(strftime('%s','now') AS INTEGER)", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(db.guild_invitations(3, now).unwrap(), [guild]);
        assert_eq!(db.join_guild(3, guild, true, LIMITS, now).unwrap(), Ok(()));
    }

    #[test]
    fn joining_respects_the_limits_and_the_wait_after_leaving() {
        let mut db = store();
        let guild = founded(&mut db);
        db.join_guild(3, guild, false, LIMITS, NOW)
            .unwrap()
            .unwrap();
        // Three accounts are in: another account is one too many, a known one is not.
        assert_eq!(
            db.join_guild(4, guild, false, LIMITS, NOW).unwrap(),
            Err(GuildRefusal::Full)
        );
        db.join_guild(5, guild, false, LIMITS, NOW)
            .unwrap()
            .unwrap();
        assert_eq!(
            db.join_guild(6, guild, false, LIMITS, NOW).unwrap(),
            Err(GuildRefusal::Full)
        );
        assert!(!db.leave_guild(5, NOW).unwrap().unwrap().disbanded);
        assert_eq!(
            db.join_guild(5, guild, false, LIMITS, NOW + 99).unwrap(),
            Err(GuildRefusal::TooSoon(NOW + 100))
        );
        assert_eq!(
            db.join_guild(5, guild, false, LIMITS, NOW + 100).unwrap(),
            Ok(())
        );
        assert_eq!(
            db.join_guild(6, 99, false, LIMITS, NOW).unwrap(),
            Err(GuildRefusal::NoSuchGuild)
        );
    }

    #[test]
    fn founders_wait_after_leaving_a_guild() {
        let mut db = store();
        let guild = founded(&mut db);
        for member in [3, 5] {
            db.join_guild(member, guild, false, LIMITS, NOW)
                .unwrap()
                .unwrap();
        }
        db.leave_guild(3, NOW).unwrap().unwrap();
        assert_eq!(db.guild_wait(3, 100, NOW + 99).unwrap(), Some(NOW + 100));
        assert_eq!(db.guild_wait(3, 100, NOW + 100).unwrap(), None);
        assert_eq!(
            db.found_guild(3, 4, &new("Bears"), NOW + 99).unwrap(),
            Err(GuildRefusal::TooSoon(NOW + 100))
        );
        assert_eq!(
            db.found_guild(4, 3, &new("Bears"), NOW + 99).unwrap(),
            Err(GuildRefusal::OtherTooSoon(NOW + 100))
        );
        assert_eq!(db.money(3).unwrap() + db.money(4).unwrap(), 3_000);
        db.found_guild(3, 4, &new("Bears"), NOW + 100)
            .unwrap()
            .unwrap();
    }

    #[test]
    fn a_search_looks_at_words_size_level_way_in_and_style() {
        let mut db = store();
        // Two accounts, three characters of two accounts, and three accounts.
        let wolves = db.found_guild(1, 2, &new("Wolves"), NOW).unwrap().unwrap();
        let bears = db.found_guild(3, 4, &new("Bären"), NOW).unwrap().unwrap();
        for (character, guild) in [(5, wolves), (6, bears)] {
            let joined = db.join_guild(character, guild, false, LIMITS, NOW);
            assert_eq!(joined.unwrap(), Ok(()));
        }
        let found = |db: &Store, search: GuildSearch| -> Vec<i32> {
            let found = db.search_guilds(0, &search, 1, 10).unwrap();
            found.guilds.iter().map(|guild| guild.id).collect()
        };
        let any = GuildSearch::default;
        // As many characters, but not as many accounts.
        let all = db.search_guilds(0, &any(), 1, 10).unwrap();
        let sizes: Vec<_> = all.guilds.iter().map(|it| (it.id, it.accounts)).collect();
        assert_eq!(sizes, [(wolves, 2), (bears, 3)]);
        assert_eq!(all.guilds[0].recruiting, Recruiting::default());
        for (page, shown) in [(1, 1), (2, 2), (3, 2), (-1, 1)] {
            let one = db.search_guilds(0, &any(), page, 1).unwrap();
            assert_eq!((one.page, one.pages, one.guilds.len()), (shown, 2, 1));
        }
        db.connection
            .execute("UPDATE guilds SET level = 2 WHERE id = ?1", [bears])
            .unwrap();
        assert_eq!(found(&db, any()), [bears, wolves], "the higher level first");
        // Nobody finds the own guild.
        let others = db.search_guilds(5, &any(), 1, 10).unwrap();
        assert_eq!((others.guilds.len(), others.guilds[0].id), (1, bears));

        db.connection
            .execute(
                "INSERT INTO guild_recruiting VALUES (?1, 'Ruhige Jäger, late EVENINGS &lt;3', 5, 20, 40, 3, 0)",
                [wolves],
            )
            .unwrap();
        let words = |keywords: &str| GuildSearch {
            keywords: keywords.into(),
            ..any()
        };
        assert_eq!(found(&db, words("BÄR")), [bears]);
        assert_eq!(found(&db, words("evenings JÄGER")), [wolves]);
        assert_eq!(found(&db, words("wolves jäger")), [wolves], "name and text");
        // As a player reads the text, not as it is kept.
        assert_eq!(found(&db, words("<3")), [wolves]);
        assert!(found(&db, words("lt")).is_empty());
        assert!(found(&db, words("jäger bären")).is_empty());
        assert!(found(&db, words("%")).is_empty());
        for (level, guilds) in [
            (19, vec![bears]),
            (20, vec![bears, wolves]),
            (41, vec![bears]),
        ] {
            assert_eq!(
                found(&db, GuildSearch { level, ..any() }),
                guilds,
                "{level}"
            );
        }
        for (method, guilds) in [
            (JoinMethod::Application, vec![bears]),
            (JoinMethod::Open, vec![]),
            (JoinMethod::Closed, vec![wolves]),
        ] {
            let join_method = Some(method);
            assert_eq!(
                found(
                    &db,
                    GuildSearch {
                        join_method,
                        ..any()
                    }
                ),
                guilds
            );
        }
        for (play_style, guilds) in [
            (1, vec![wolves]),
            (5, vec![wolves]),
            (2, vec![]),
            (7, vec![]),
        ] {
            assert_eq!(
                found(
                    &db,
                    GuildSearch {
                        play_style,
                        ..any()
                    }
                ),
                guilds,
                "{play_style}"
            );
        }
        for (accounts, guilds) in [
            ((1, 3), vec![wolves]),
            ((3, 9), vec![bears]),
            ((4, 9), vec![]),
        ] {
            let accounts = Some(accounts);
            assert_eq!(found(&db, GuildSearch { accounts, ..any() }), guilds);
        }
        // What a guild said about itself goes with it.
        db.disband_guild(1).unwrap().unwrap();
        let left = "SELECT COUNT(*) FROM guild_recruiting";
        let left: i32 = db.connection.query_row(left, [], |row| row.get(0)).unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn names_that_differ_only_in_case_are_one_name() {
        let mut db = store();
        let guild = db.found_guild(1, 2, &new("Wölfe"), NOW).unwrap().unwrap();
        assert_eq!(db.guild_named("WÖLFE").unwrap(), Some(guild));
        assert_eq!(
            db.found_guild(3, 4, &new("WÖLFE"), NOW).unwrap(),
            Err(GuildRefusal::NameTaken)
        );
    }

    #[test]
    fn only_the_leader_manages_members_and_cannot_leave() {
        let mut db = store();
        let guild = founded(&mut db);
        db.join_guild(3, guild, false, LIMITS, NOW)
            .unwrap()
            .unwrap();
        for refused in [
            db.leave_guild(1, NOW).unwrap(),
            db.leave_guild(4, NOW).unwrap(),
            db.banish_guild_member(2, 3, NOW).unwrap(),
            db.banish_guild_member(1, 1, NOW).unwrap(),
            db.banish_guild_member(1, 4, NOW).unwrap(),
            db.disband_guild(2).unwrap(),
        ] {
            assert_eq!(refused, Err(GuildRefusal::NotAllowed));
        }
        assert_eq!(
            db.invite_to_guild(2, 4, NOW).unwrap(),
            Err(GuildRefusal::NoAuthority)
        );
        assert_eq!(
            db.change_guild_leader(2, "Hero3").unwrap(),
            Err(GuildRefusal::NotAllowed)
        );
        assert!(db.delete_later("c", 3, 60).unwrap());
        assert_eq!(
            db.change_guild_leader(1, "Hero3").unwrap(),
            Err(GuildRefusal::NotAllowed)
        );
        assert_eq!(db.keep_character("c", 3).unwrap(), Some(true));
        assert_eq!(db.change_guild_leader(1, "hero3").unwrap(), Ok((guild, 3)));
        assert_eq!(
            members(&db, guild),
            [(1, MEMBER_RANK), (2, MEMBER_RANK), (3, LEADER_RANK)]
        );
        let banished = db.banish_guild_member(3, 1, NOW).unwrap().unwrap();
        assert_eq!((banished.disbanded, banished.members), (false, vec![2, 3]));
        // The guild ends with the last ordinary member.
        let left = db.leave_guild(2, NOW).unwrap().unwrap();
        assert_eq!((left.disbanded, left.members), (true, vec![3]));
        assert!(db.guild(guild).unwrap().is_none());
        assert_eq!(db.guild_of(3).unwrap(), None);
    }

    #[test]
    fn a_guild_can_be_disbanded_with_members_and_frees_its_name() {
        let mut db = store();
        let guild = founded(&mut db);
        db.invite_to_guild(1, 4, NOW).unwrap().unwrap();
        let ended = db.disband_guild(1).unwrap().unwrap();
        assert_eq!((ended.guild, ended.members), (guild, vec![1, 2]));
        assert!(db.guild_invitations(4, NOW).unwrap().is_empty());
        db.found_guild(3, 2, &new("Wolves"), NOW).unwrap().unwrap();
    }

    #[test]
    fn ranks_and_the_announcement_follow_authority() {
        let mut db = store();
        let guild = founded(&mut db);
        let (_, mut rank) = db.add_guild_rank(1, "Officer").unwrap().unwrap();
        assert_eq!((rank.id, rank.authority), (3, 0));
        for refused in [
            db.add_guild_rank(1, "Officer").unwrap().map(|_| 0),
            db.add_guild_rank(2, "Other").unwrap().map(|_| 0),
            db.remove_guild_rank(1, MEMBER_RANK).unwrap(),
            db.remove_guild_rank(1, 9).unwrap(),
            db.set_guild_member_rank(1, 1, 3).unwrap(),
            db.set_guild_member_rank(1, 2, LEADER_RANK).unwrap(),
            db.set_guild_member_rank(1, 2, 9).unwrap(),
            db.set_guild_member_rank(2, 2, 3).unwrap(),
        ] {
            assert_eq!(refused, Err(GuildRefusal::NotAllowed));
        }
        assert_eq!(db.set_guild_member_rank(1, 2, 3).unwrap(), Ok(guild));
        assert_eq!(
            db.set_guild_announcement(2, "Hello").unwrap(),
            Err(GuildRefusal::NoAuthority)
        );
        rank.authority = AUTHORITY_ANNOUNCE;
        assert_eq!(db.edit_guild_rank(1, &rank).unwrap(), Ok(guild));
        assert_eq!(db.set_guild_announcement(2, "Hello").unwrap(), Ok(guild));
        assert_eq!(db.guild(guild).unwrap().unwrap().announcement, "Hello");
        rank.name = "Recruit".into();
        assert_eq!(
            db.edit_guild_rank(1, &rank).unwrap(),
            Err(GuildRefusal::NotAllowed)
        );
        rank = GuildRank {
            id: LEADER_RANK,
            name: "Chief".into(),
            authority: 0,
        };
        assert_eq!(
            db.edit_guild_rank(1, &rank).unwrap(),
            Err(GuildRefusal::NotAllowed)
        );
        // Members of a removed rank fall back to the ordinary one.
        assert_eq!(db.remove_guild_rank(1, 3).unwrap(), Ok(guild));
        assert_eq!(members(&db, guild), [(1, LEADER_RANK), (2, MEMBER_RANK)]);
        for index in 0..RANK_LIMIT - 2 {
            db.add_guild_rank(1, &format!("Rank{index}"))
                .unwrap()
                .unwrap();
        }
        assert!(db.add_guild_rank(1, "Last").unwrap().is_err());
    }

    #[test]
    fn deleting_a_character_keeps_its_guild_consistent() {
        let mut db = store();
        let guild = founded(&mut db);
        db.join_guild(3, guild, false, LIMITS, NOW)
            .unwrap()
            .unwrap();
        assert!(!db.delete("a", 1).unwrap(), "a guild keeps its leader");
        assert!(db.delete("c", 3).unwrap());
        assert_eq!(members(&db, guild).len(), 2);
        assert!(db.delete("b", 2).unwrap());
        assert!(db.guild(guild).unwrap().is_none());
        assert!(db.delete("a", 1).unwrap());
    }
}
