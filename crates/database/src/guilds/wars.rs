// SPDX-License-Identifier: AGPL-3.0-only
//! Wars between guilds. A war begins with one declaration, and the other guild may answer it with
//! its own. Each side that declared pays from the funds of the guild when it declares and every
//! hour after that. The war lasts until nobody stands by a declaration any more or one side
//! surrenders, which pays the other a share of what it spent. Kills decide nothing.

use rusqlite::{
    Connection, OptionalExtension, Result, Row, Transaction, TransactionBehavior, params,
};
use tera_assets::{GuildWarTerms, constant, guild_war_terms};

use super::{GuildEvent, emblems::emblem_name, guild_name, name_key, note, quests::accounts, seat};
use crate::Store;

/// Rank authority to declare wars and to end them.
pub const AUTHORITY_WAR: i32 = 0x10;
const WEEK_SECONDS: i64 = 7 * 86_400;
/// The declarations of a week begin anew on Thursday at seven, and Unix time began on a Thursday.
const RESET_SECONDS: i64 = 7 * 3_600;

/// Why a request about a war changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarRefusal {
    /// In no guild, or its rank lacks the authority.
    NoAuthority,
    NoSuchGuild,
    OwnGuild,
    AlreadyAtWar,
    /// No such war, or not in a state for this.
    NotAtWar,
    /// The guild cannot declare on this one for so many seconds.
    Resting(i64),
    TooManyDeclared,
    /// The other guild has as many enemies as it can have.
    TooManyReceived,
    NotEnoughFunds,
    /// Nobody can surrender for so many seconds.
    TooEarly(i64),
}

pub type WarAnswer<T> = std::result::Result<T, WarRefusal>;

/// One guild in a war.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WarSide {
    pub guild: i32,
    pub name: String,
    pub emblem: String,
    /// It stands by its declaration.
    pub declared: bool,
    pub kills: i32,
    pub spent: i64,
    /// What it pays every hour.
    pub upkeep: i64,
    /// It declared beyond its count of the week: that costs more, and nobody compensates it.
    pub over: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct War {
    id: i64,
    pub started: i64,
    /// The guild that began the war is the first.
    pub sides: [WarSide; 2],
}

impl War {
    fn index(&self, guild: i32) -> usize {
        usize::from(self.sides[1].guild == guild)
    }

    /// The sides of `guild` and of its enemy.
    pub fn seen_by(&self, guild: i32) -> [&WarSide; 2] {
        let own = self.index(guild);
        [&self.sides[own], &self.sides[1 - own]]
    }
}

/// What a declaration would cost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarQuote {
    pub other: i32,
    pub cost: i64,
    /// The declarations of the guild this week, and how many have the usual price.
    pub this_week: i32,
    pub a_week: i32,
    /// The emblems of the own and of the other guild.
    pub emblems: [String; 2],
}

/// The entries of the history, with the numbers of the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarDeed {
    Declared = 0,
    Withdrew = 1,
    Surrendered = 2,
    Answered = 3,
}

impl WarDeed {
    fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Withdrew,
            2 => Self::Surrendered,
            3 => Self::Answered,
            _ => Self::Declared,
        }
    }
}

/// An entry of the history: `names[0]` did it to `names[1]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarLine {
    pub deed: WarDeed,
    pub at: i64,
    pub names: [String; 2],
    pub emblems: [String; 2],
}

/// What a guild did, or what became of its war.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WarChange {
    /// Who did it, and the other guild.
    pub guilds: [i32; 2],
    pub names: [String; 2],
    pub emblems: [String; 2],
    /// The guilds are not at war any more.
    pub ended: bool,
    /// The funds that changed.
    pub funds: Vec<(i32, i64)>,
}

/// The beginning of the week `now` is in.
fn week_start(now: i64) -> i64 {
    now - (now - RESET_SECONDS).rem_euclid(WEEK_SECONDS)
}

/// How often `guild` declared a war or answered one this week.
fn declared_this_week(db: &Connection, guild: i32, now: i64) -> Result<i32> {
    db.prepare_cached(
        "SELECT COUNT(*) FROM guild_war_log WHERE guild_id = ?1 AND at >= ?2 AND kind IN (0, 3)",
    )?
    .query_row(params![guild, week_start(now)], |row| row.get(0))
}

fn minutes(key: &str) -> i64 {
    constant(key) as i64 * 60
}

fn name(db: &Connection, guild: i32) -> Result<String> {
    Ok(guild_name(db, guild)?.unwrap_or_default())
}

fn upkeep(terms: &GuildWarTerms, over: bool) -> i64 {
    if over {
        terms.upkeep_over
    } else {
        terms.upkeep
    }
}

type Sizes<'a> = &'a dyn Fn(usize) -> i32;

fn terms(db: &Connection, guild: i32, size_of: Sizes<'_>) -> Result<&'static GuildWarTerms> {
    Ok(guild_war_terms(size_of(accounts(db, guild)?)))
}

const COLUMNS: &str = "id, started, declarer_id, declared, kills, spent, over,
                       target_id, answered, target_kills, target_spent, target_over";

fn war_in(row: &Row<'_>) -> Result<War> {
    let side = |first: usize| -> Result<WarSide> {
        Ok(WarSide {
            guild: row.get(first)?,
            declared: row.get(first + 1)?,
            kills: row.get(first + 2)?,
            spent: row.get(first + 3)?,
            over: row.get(first + 4)?,
            ..Default::default()
        })
    };
    Ok(War {
        id: row.get(0)?,
        started: row.get(1)?,
        sides: [side(2)?, side(7)?],
    })
}

/// The wars of `guild`, the oldest first, without names and prices.
fn wars(db: &Connection, guild: i32) -> Result<Vec<War>> {
    db.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM guild_wars WHERE declarer_id = ?1 OR target_id = ?1 ORDER BY id"
    ))?
    .query_map([guild], war_in)?
    .collect()
}

fn war_between(db: &Connection, guild: i32, other: i32) -> Result<Option<War>> {
    let mut wars = wars(db, guild)?.into_iter();
    Ok(wars.find(|war| war.seen_by(guild)[1].guild == other))
}

/// The guild of `character`, if its rank may deal with wars.
fn commander(db: &Connection, character: i32) -> Result<WarAnswer<i32>> {
    let seat = seat(db, character)?.filter(|seat| seat.may(AUTHORITY_WAR));
    Ok(seat.map(|seat| seat.guild).ok_or(WarRefusal::NoAuthority))
}

fn funds(db: &Connection, guild: i32) -> Result<i64> {
    db.query_row("SELECT funds FROM guilds WHERE id = ?1", [guild], |row| {
        row.get(0)
    })
}

fn add_funds(db: &Connection, guild: i32, amount: i64) -> Result<i64> {
    db.query_row(
        "UPDATE guilds SET funds = funds + ?2 WHERE id = ?1 RETURNING funds",
        params![guild, amount],
        |row| row.get(0),
    )
}

fn write(db: &Connection, guild: i32, other: i32, deed: WarDeed, now: i64) -> Result<()> {
    db.execute(
        "INSERT INTO guild_war_log(guild_id, other_id, kind, at) VALUES (?1, ?2, ?3, ?4)",
        params![guild, other, deed as i32, now],
    )?;
    Ok(())
}

fn change(
    db: &Connection,
    guilds: [i32; 2],
    ended: bool,
    funds: Vec<(i32, i64)>,
) -> Result<WarChange> {
    Ok(WarChange {
        guilds,
        names: [name(db, guilds[0])?, name(db, guilds[1])?],
        emblems: [emblem_name(db, guilds[0])?, emblem_name(db, guilds[1])?],
        ended,
        funds,
    })
}

/// Keeps `guild` from declaring on `other` for a while.
fn rest(db: &Connection, guild: i32, other: i32, now: i64) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO guild_war_rests(guild_id, other_id, until) VALUES (?1, ?2, ?3)",
        params![guild, other, now + minutes("guild_war_rest_min")],
    )?;
    Ok(())
}

/// Whether `guild` can declare on `other`, whether it answers a war with that, and the price.
fn quote(
    db: &Connection,
    guild: i32,
    other: i32,
    size_of: Sizes<'_>,
    now: i64,
) -> Result<WarAnswer<(Option<War>, WarQuote)>> {
    if guild == other {
        return Ok(Err(WarRefusal::OwnGuild));
    }
    let war = war_between(db, guild, other)?;
    if war
        .as_ref()
        .is_some_and(|war| war.seen_by(guild)[0].declared)
    {
        return Ok(Err(WarRefusal::AlreadyAtWar));
    }
    // Whoever is attacked may always answer.
    let until: Option<i64> = db
        .prepare_cached("SELECT until FROM guild_war_rests WHERE guild_id = ?1 AND other_id = ?2")?
        .query_row([guild, other], |row| row.get(0))
        .optional()?;
    if let Some(until) = until.filter(|&until| war.is_none() && until > now) {
        return Ok(Err(WarRefusal::Resting(until - now)));
    }
    let declared = |guild: i32| -> Result<usize> {
        let wars = wars(db, guild)?;
        Ok(wars
            .iter()
            .filter(|war| war.seen_by(guild)[0].declared)
            .count())
    };
    if declared(guild)? >= constant("guild_wars_declared") as usize {
        return Ok(Err(WarRefusal::TooManyDeclared));
    }
    let received = wars(db, other)?;
    let received = received.iter().filter(|war| war.seen_by(other)[1].declared);
    if received.count() >= constant("guild_wars_received") as usize {
        return Ok(Err(WarRefusal::TooManyReceived));
    }
    let terms = terms(db, guild, size_of)?;
    let this_week = declared_this_week(db, guild, now)?;
    let over = this_week >= terms.a_week;
    let cost = if over {
        terms.declare_over
    } else {
        terms.declare
    };
    if funds(db, guild)? < cost {
        return Ok(Err(WarRefusal::NotEnoughFunds));
    }
    let quote = WarQuote {
        other,
        cost,
        this_week,
        a_week: terms.a_week,
        emblems: [emblem_name(db, guild)?, emblem_name(db, other)?],
    };
    Ok(Ok((war, quote)))
}

/// Takes back the declaration of `guild`, which ends the war if the other has none.
fn withdraw(db: &Connection, war: &War, guild: i32, now: i64) -> Result<WarChange> {
    let [_, other] = war.seen_by(guild);
    let ended = !other.declared;
    if ended {
        db.execute("DELETE FROM guild_wars WHERE id = ?1", [war.id])?;
    } else {
        let gone = match war.index(guild) {
            0 => "declared = 0, spent = 0, over = 0",
            _ => "answered = 0, target_spent = 0, target_over = 0",
        };
        db.execute(
            &format!("UPDATE guild_wars SET {gone} WHERE id = ?1"),
            [war.id],
        )?;
    }
    rest(db, guild, other.guild, now)?;
    write(db, guild, other.guild, WarDeed::Withdrew, now)?;
    change(db, [guild, other.guild], ended, Vec::new())
}

/// What `guild` pays for surrendering.
fn penalty(db: &Connection, war: &War, guild: i32, size_of: Sizes<'_>) -> Result<i64> {
    let [_, winner] = war.seen_by(guild);
    if winner.over {
        return Ok(0);
    }
    let shares = terms(db, winner.guild, size_of)?.compensation;
    let share = shares[terms(db, guild, size_of)?.size as usize];
    Ok((winner.spent as f64 * share).round() as i64)
}

impl Store {
    fn war_change(&mut self) -> Result<Transaction<'_>> {
        self.connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
    }

    /// The guilds that are at war with each other.
    pub fn guilds_at_war(&self) -> Result<Vec<[i32; 2]>> {
        self.connection
            .prepare("SELECT declarer_id, target_id FROM guild_wars")?
            .query_map([], |row| Ok([row.get(0)?, row.get(1)?]))?
            .collect()
    }

    /// The wars of `guild`, the oldest first. `size_of` tells the size of a guild from its
    /// accounts.
    pub fn guild_wars(&self, guild: i32, size_of: impl Fn(usize) -> i32) -> Result<Vec<War>> {
        let db = &self.connection;
        let mut wars = wars(db, guild)?;
        for side in wars.iter_mut().flat_map(|war| &mut war.sides) {
            side.name = name(db, side.guild)?;
            side.emblem = emblem_name(db, side.guild)?;
            side.upkeep = upkeep(terms(db, side.guild, &size_of)?, side.over);
        }
        Ok(wars)
    }

    /// The declarations of `guild` this week, and how many have the usual price.
    pub fn guild_war_count(
        &self,
        guild: i32,
        size_of: impl Fn(usize) -> i32,
        now: i64,
    ) -> Result<(i32, i32)> {
        let db = &self.connection;
        let most = terms(db, guild, &size_of)?.a_week;
        Ok((declared_this_week(db, guild, now)?, most))
    }

    /// The guild called `name`, on which `character` wants to declare war.
    pub fn guild_to_fight(&self, character: i32, name: &str) -> Result<WarAnswer<i32>> {
        if let Err(refusal) = commander(&self.connection, character)? {
            return Ok(Err(refusal));
        }
        let guild = self
            .connection
            .query_row(
                "SELECT id FROM guilds WHERE name_key = ?1",
                [name_key(name)],
                |row| row.get(0),
            )
            .optional()?;
        Ok(guild.ok_or(WarRefusal::NoSuchGuild))
    }

    /// What it costs `character`'s guild to declare war on `other`, or to answer its declaration.
    pub fn quote_war(
        &self,
        character: i32,
        other: i32,
        size_of: impl Fn(usize) -> i32,
        now: i64,
    ) -> Result<WarAnswer<WarQuote>> {
        let guild = match commander(&self.connection, character)? {
            Ok(guild) => guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let quote = quote(&self.connection, guild, other, &size_of, now)?;
        Ok(quote.map(|(_, quote)| quote))
    }

    /// `character` declares war on `other` for its guild, or answers its declaration. With
    /// `answer`, the war has to exist.
    pub fn declare_war(
        &mut self,
        character: i32,
        other: i32,
        answer: bool,
        size_of: impl Fn(usize) -> i32,
        now: i64,
    ) -> Result<WarAnswer<WarChange>> {
        let tx = self.war_change()?;
        let guild = match commander(&tx, character)? {
            Ok(guild) => guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if guild_name(&tx, other)?.is_none() {
            return Ok(Err(WarRefusal::NoSuchGuild));
        }
        let (war, terms) = match quote(&tx, guild, other, &size_of, now)? {
            Ok(quote) => quote,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if answer && war.is_none() {
            return Ok(Err(WarRefusal::NotAtWar));
        }
        let over = terms.this_week >= terms.a_week;
        let deed = if let Some(war) = war {
            let own = match war.index(guild) {
                0 => "declared = 1, spent = ?2, over = ?3",
                _ => "answered = 1, target_spent = ?2, target_over = ?3",
            };
            tx.execute(
                &format!("UPDATE guild_wars SET {own} WHERE id = ?1"),
                params![war.id, terms.cost, over],
            )?;
            WarDeed::Answered
        } else {
            tx.execute(
                "INSERT INTO guild_wars(declarer_id, target_id, started, upkeep_at, spent, over)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    guild,
                    other,
                    now,
                    now + minutes("guild_war_upkeep_min"),
                    terms.cost,
                    over
                ],
            )?;
            WarDeed::Declared
        };
        write(&tx, guild, other, deed, now)?;
        let left = add_funds(&tx, guild, -terms.cost)?;
        let about = [&*name(&tx, other)?, &terms.cost.to_string()];
        note(&tx, guild, GuildEvent::WarDeclared, character, about)?;
        let change = change(&tx, [guild, other], false, vec![(guild, left)])?;
        tx.commit()?;
        Ok(Ok(change))
    }

    /// `character` takes back the declaration of its guild on `other`.
    pub fn withdraw_war(
        &mut self,
        character: i32,
        other: i32,
        now: i64,
    ) -> Result<WarAnswer<WarChange>> {
        let tx = self.war_change()?;
        let guild = match commander(&tx, character)? {
            Ok(guild) => guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let war = war_between(&tx, guild, other)?.filter(|war| war.seen_by(guild)[0].declared);
        let Some(war) = war else {
            return Ok(Err(WarRefusal::NotAtWar));
        };
        let change = withdraw(&tx, &war, guild, now)?;
        let who = super::log::name(&tx, character)?;
        let about = [&*change.names[1], &who];
        note(&tx, guild, GuildEvent::WarWithdrawn, character, about)?;
        tx.commit()?;
        Ok(Ok(change))
    }

    /// What `character`'s guild would pay `other` for surrendering.
    pub fn war_penalty(
        &self,
        character: i32,
        other: i32,
        size_of: impl Fn(usize) -> i32,
        now: i64,
    ) -> Result<WarAnswer<i64>> {
        let guild = match commander(&self.connection, character)? {
            Ok(guild) => guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let Some(war) = war_between(&self.connection, guild, other)? else {
            return Ok(Err(WarRefusal::NotAtWar));
        };
        let from = war.started + minutes("guild_war_surrender_min");
        if now < from {
            return Ok(Err(WarRefusal::TooEarly(from - now)));
        }
        penalty(&self.connection, &war, guild, &size_of).map(Ok)
    }

    /// `character` surrenders to `other` for its guild.
    pub fn surrender_war(
        &mut self,
        character: i32,
        other: i32,
        size_of: impl Fn(usize) -> i32,
        now: i64,
    ) -> Result<WarAnswer<WarChange>> {
        let amount = match self.war_penalty(character, other, size_of, now)? {
            Ok(amount) => amount,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let tx = self.war_change()?;
        let guild = match commander(&tx, character)? {
            Ok(guild) => guild,
            Err(refusal) => return Ok(Err(refusal)),
        };
        if funds(&tx, guild)? < amount {
            return Ok(Err(WarRefusal::NotEnoughFunds));
        }
        let ended = tx.execute(
            "DELETE FROM guild_wars WHERE (declarer_id = ?1 AND target_id = ?2)
                                       OR (declarer_id = ?2 AND target_id = ?1)",
            [guild, other],
        )?;
        if ended == 0 {
            return Ok(Err(WarRefusal::NotAtWar));
        }
        let funds = vec![
            (guild, add_funds(&tx, guild, -amount)?),
            (other, add_funds(&tx, other, amount)?),
        ];
        rest(&tx, guild, other, now)?;
        rest(&tx, other, guild, now)?;
        write(&tx, guild, other, WarDeed::Surrendered, now)?;
        let change = change(&tx, [guild, other], true, funds)?;
        let about = [&*change.names[1], &amount.to_string()];
        note(&tx, guild, GuildEvent::WarSurrendered, character, about)?;
        tx.commit()?;
        Ok(Ok(change))
    }

    /// A member of `guild` killed one of `other`. Returns the war with the new score.
    pub fn war_kill(&mut self, guild: i32, other: i32) -> Result<Option<War>> {
        let Some(war) = war_between(&self.connection, guild, other)? else {
            return Ok(None);
        };
        let kills = match war.index(guild) {
            0 => "kills",
            _ => "target_kills",
        };
        self.connection.execute(
            &format!("UPDATE guild_wars SET {kills} = {kills} + 1 WHERE id = ?1"),
            [war.id],
        )?;
        let mut war = war_between(&self.connection, guild, other)?;
        for side in war.iter_mut().flat_map(|war| &mut war.sides) {
            side.name = name(&self.connection, side.guild)?;
        }
        Ok(war)
    }

    /// Lets the guilds pay for the wars whose hour is over. Whoever cannot pay withdraws.
    pub fn charge_wars(
        &mut self,
        size_of: impl Fn(usize) -> i32,
        now: i64,
    ) -> Result<(Vec<WarChange>, Vec<WarChange>)> {
        let due: Vec<War> = self
            .connection
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM guild_wars WHERE upkeep_at <= ?1 ORDER BY id"
            ))?
            .query_map([now], war_in)?
            .collect::<Result<_>>()?;
        if due.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let tx = self.war_change()?;
        let (mut paid, mut withdrawn) = (Vec::new(), Vec::new());
        for war in due {
            // The hours in which the server was off cost nothing.
            let hour = minutes("guild_war_upkeep_min");
            tx.execute(
                "UPDATE guild_wars SET upkeep_at = MAX(upkeep_at + ?2, ?3) WHERE id = ?1",
                params![war.id, hour, now + 1],
            )?;
            let guilds = war.sides.each_ref().map(|side| side.guild);
            for (own, guild) in guilds.into_iter().enumerate() {
                let Some(war) = war_between(&tx, guilds[0], guilds[1])? else {
                    break;
                };
                if !war.sides[own].declared {
                    continue;
                }
                let cost = upkeep(terms(&tx, guild, &size_of)?, war.sides[own].over);
                if funds(&tx, guild)? < cost {
                    let change = withdraw(&tx, &war, guild, now)?;
                    let about = [&*change.names[1], &*change.names[0]];
                    note(&tx, guild, GuildEvent::WarWithdrawn, 0, about)?;
                    withdrawn.push(change);
                    continue;
                }
                let spent = ["spent", "target_spent"][own];
                tx.execute(
                    &format!("UPDATE guild_wars SET {spent} = {spent} + ?2 WHERE id = ?1"),
                    params![war.id, cost],
                )?;
                let left = add_funds(&tx, guild, -cost)?;
                let sides = [guild, guilds[1 - own]];
                paid.push(change(&tx, sides, false, vec![(guild, left)])?);
            }
        }
        tx.commit()?;
        Ok((paid, withdrawn))
    }

    /// A page of the wars of `guild`, the newest entry first, its number and that of all pages.
    pub fn guild_war_log(
        &self,
        guild: i32,
        page: i32,
        per_page: usize,
    ) -> Result<(Vec<WarLine>, usize, usize)> {
        let db = &self.connection;
        let entries: usize = db.query_row(
            "SELECT COUNT(*) FROM guild_war_log WHERE guild_id = ?1 OR other_id = ?1",
            [guild],
            |row| row.get(0),
        )?;
        let pages = entries.div_ceil(per_page).max(1);
        let page = usize::try_from(page).unwrap_or(1).clamp(1, pages);
        let lines: Vec<(i32, i64, [i32; 2])> = db
            .prepare_cached(
                "SELECT kind, at, guild_id, other_id FROM guild_war_log
                 WHERE guild_id = ?1 OR other_id = ?1 ORDER BY id DESC LIMIT ?2 OFFSET ?3",
            )?
            .query_map(params![guild, per_page, (page - 1) * per_page], |row| {
                Ok((row.get(0)?, row.get(1)?, [row.get(2)?, row.get(3)?]))
            })?
            .collect::<Result<_>>()?;
        let lines = lines.into_iter().map(|(kind, at, [by, to])| {
            Ok(WarLine {
                deed: WarDeed::from_id(kind),
                at,
                names: [name(db, by)?, name(db, to)?],
                emblems: [emblem_name(db, by)?, emblem_name(db, to)?],
            })
        });
        Ok((lines.collect::<Result<_>>()?, page, pages))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{NOW, founded, new, store};
    use super::*;

    const HOUR: i64 = 3_600;

    fn small(_: usize) -> i32 {
        0
    }

    /// Wolves of heroes 1 and 2, Bears of 3 and 4, with 10,000 funds each.
    fn foes() -> (Store, i32, i32) {
        let mut db = store();
        let wolves = founded(&mut db);
        let bears = db.found_guild(3, 4, &new("Bears"), NOW).unwrap().unwrap();
        db.connection
            .execute("UPDATE guilds SET funds = 10000", [])
            .unwrap();
        (db, wolves, bears)
    }

    #[test]
    fn a_war_lasts_while_somebody_stands_by_it_and_costs_every_hour() {
        let (mut db, wolves, bears) = foes();
        let refused = |answer: WarAnswer<WarChange>| answer.unwrap_err();
        // Ordinary members have no say.
        assert_eq!(
            refused(db.declare_war(2, bears, false, small, NOW).unwrap()),
            WarRefusal::NoAuthority
        );
        assert_eq!(
            refused(db.declare_war(1, wolves, false, small, NOW).unwrap()),
            WarRefusal::OwnGuild
        );
        assert_eq!(db.guild_to_fight(1, "bears").unwrap(), Ok(bears));
        let begun = db
            .declare_war(1, bears, false, small, NOW)
            .unwrap()
            .unwrap();
        assert_eq!(begun.funds, [(wolves, 8_500)]);
        assert_eq!(db.guilds_at_war().unwrap(), [[wolves, bears]]);
        assert_eq!(
            refused(db.declare_war(1, bears, false, small, NOW).unwrap()),
            WarRefusal::AlreadyAtWar
        );
        db.declare_war(3, wolves, true, small, NOW)
            .unwrap()
            .unwrap();
        assert_eq!(db.charge_wars(small, NOW + HOUR - 1).unwrap().0, []);
        let (paid, _) = db.charge_wars(small, NOW + HOUR).unwrap();
        assert_eq!(paid.len(), 2);
        assert_eq!(db.charge_wars(small, NOW + HOUR).unwrap().0, []);
        db.war_kill(bears, wolves).unwrap().unwrap();
        let war = &db.guild_wars(bears, small).unwrap()[0];
        let [own, enemy] = war.seen_by(bears);
        assert_eq!((own.kills, own.spent, own.upkeep), (1, 1_750, 250));
        assert_eq!((enemy.kills, &*enemy.name), (0, "Wolves"));

        // The war goes on for the Bears alone until they cannot pay any more.
        let half = db.withdraw_war(1, bears, NOW + HOUR).unwrap().unwrap();
        assert!(!half.ended);
        db.connection
            .execute("UPDATE guilds SET funds = 100 WHERE id = ?1", [bears])
            .unwrap();
        let (_, withdrawn) = db.charge_wars(small, NOW + 2 * HOUR).unwrap();
        assert!(withdrawn[0].ended && withdrawn[0].guilds == [bears, wolves]);
        assert!(db.guilds_at_war().unwrap().is_empty());
        let days = 3 * 86_400;
        assert_eq!(
            refused(
                db.declare_war(1, bears, false, small, NOW + 2 * HOUR)
                    .unwrap()
            ),
            WarRefusal::Resting(days - HOUR)
        );
        db.declare_war(1, bears, false, small, NOW + HOUR + days)
            .unwrap()
            .unwrap();
        let (lines, _, pages) = db.guild_war_log(wolves, 1, 3).unwrap();
        let deeds: Vec<_> = lines.iter().map(|line| line.deed).collect();
        assert_eq!(pages, 2);
        assert_eq!(
            deeds,
            [WarDeed::Declared, WarDeed::Withdrew, WarDeed::Withdrew]
        );
    }

    #[test]
    fn whoever_surrenders_pays_a_share_of_what_the_other_spent() {
        let (mut db, wolves, bears) = foes();
        db.declare_war(1, bears, false, small, NOW)
            .unwrap()
            .unwrap();
        assert_eq!(
            db.surrender_war(3, wolves, small, NOW + 600).unwrap(),
            Err(WarRefusal::TooEarly(1_200))
        );
        let later = NOW + 1_800;
        assert_eq!(db.war_penalty(3, wolves, small, later).unwrap(), Ok(750));
        let over = db.surrender_war(3, wolves, small, later).unwrap().unwrap();
        assert_eq!(over.funds, [(bears, 9_250), (wolves, 9_250)]);
        // Neither guild attacks the other again so soon.
        for (leader, other) in [(1, bears), (3, wolves)] {
            assert!(matches!(
                db.declare_war(leader, other, false, small, later).unwrap(),
                Err(WarRefusal::Resting(_))
            ));
        }
    }

    #[test]
    fn declarations_beyond_those_of_the_week_cost_more_and_bring_nothing_back() {
        let (mut db, wolves, bears) = foes();
        for _ in 0..10 {
            write(&db.connection, wolves, bears, WarDeed::Declared, NOW).unwrap();
        }
        assert_eq!(
            db.declare_war(1, bears, false, small, NOW).unwrap(),
            Err(WarRefusal::NotEnoughFunds)
        );
        db.connection
            .execute("UPDATE guilds SET funds = 15000", [])
            .unwrap();
        db.declare_war(1, bears, false, small, NOW)
            .unwrap()
            .unwrap();
        let war = &db.guild_wars(wolves, small).unwrap()[0];
        assert_eq!((war.sides[0].over, war.sides[0].upkeep), (true, 2_500));
        assert_eq!(db.war_penalty(3, wolves, small, NOW + HOUR).unwrap(), Ok(0));
        // Thursday at seven begins another week.
        assert_eq!(week_start(NOW + WEEK_SECONDS), RESET_SECONDS);
        let next = db.guild_war_count(wolves, small, NOW + WEEK_SECONDS);
        assert_eq!(next.unwrap(), (0, 10));
    }
}
