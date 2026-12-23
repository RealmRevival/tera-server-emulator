// SPDX-License-Identifier: AGPL-3.0-only
//! Adventure coins, and the dungeon runs they pay for. A character without a row has all the
//! coins its level holds.
//!
//! Coins grow by the clock of the store, also while the server is off: it believes a pause of up
//! to three days at once and a longer one when a later start confirms it. A clock that ran ahead
//! gives at most a full purse. When it is set back, nothing is taken, and growth goes on from
//! there ([`Store::clock_set_back`]).

use rusqlite::{Connection, OptionalExtension, Result, Transaction, params};
use rusqlite::{TransactionBehavior, functions::FunctionFlags};

use crate::{Store, inventory::changes::consume_inventory_item};

/// What a character of some level holds without a gift, and what grows every `every_s` seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoinRules {
    pub most: i32,
    pub growth: i32,
    pub every_s: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coins {
    pub amount: i32,
    pub most: i32,
    /// Seconds until more grow; `None` when no more do.
    pub grows_in: Option<i64>,
}

/// What came of an item with coins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoinItem {
    NotHeld,
    /// Nothing more fits; the item is not used up.
    Full,
    Used(Coins),
}

/// A run in a dungeon, and what it takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunTerms {
    pub continent: i32,
    /// Which copy of the dungeon: 0 for the one everybody shares.
    pub copy: u64,
    /// Days since 1970, and the entries of a day; 0 for no limit.
    pub day: i64,
    pub daily_limit: u32,
    pub coins: i32,
    /// Whether the run is paid on entry instead of when its first fight begins.
    pub on_entry: bool,
    /// How many seconds a character may stay outside before its run ends.
    pub keep_s: i64,
    /// How many seconds after its payment a run ends in any case.
    pub most_s: i64,
}

/// A kill of an NPC that counts only so often in a run: the one that clears the dungeon, or one
/// that something is paid for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunKill {
    pub hunting_zone: u16,
    pub template: u32,
    pub most: u32,
}

/// Why a run cannot begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunBar {
    NoEntries,
    LacksCoins,
}

/// A run a character is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Run {
    /// It is paid, and ends in so many seconds; `None` before that.
    pub ends_in: Option<i64>,
    pub cleared: bool,
}

impl Run {
    pub fn paid(&self) -> bool {
        self.ends_in.is_some()
    }
}

/// A run after a payment or a kill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunStep {
    pub run: Run,
    /// The coins left when it was paid just now.
    pub paid: Option<Coins>,
    /// How often the NPC of the [`RunKill`] has died in this run.
    pub kills: u32,
}

/// The coins of a character as they lie in the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Purse {
    amount: i32,
    /// The time from which on the next ones grow.
    since: i64,
    rules: CoinRules,
    now: i64,
}

impl Purse {
    /// Adds what has grown. At the maximum, and above it after a gift, nothing does, and the
    /// time for the next ones begins when some are spent.
    fn grown(self) -> Self {
        let CoinRules {
            most,
            growth,
            every_s,
        } = self.rules;
        if self.amount >= most || every_s <= 0 || growth <= 0 {
            return Self {
                since: self.now,
                ..self
            };
        }
        // The clock has been set back since.
        let since = self.since.min(self.now);
        let times = (self.now - since) / every_s;
        let amount = i64::from(self.amount) + times * i64::from(growth);
        if amount >= i64::from(most) {
            Self {
                amount: most,
                since: self.now,
                ..self
            }
        } else {
            Self {
                amount: amount as i32,
                since: since + times * every_s,
                ..self
            }
        }
    }

    /// This one with `change` more; never below nothing.
    fn with(self, change: i32) -> Self {
        Self {
            amount: self.amount.saturating_add(change).max(0),
            ..self
        }
    }

    fn coins(self) -> Coins {
        let grows = self.amount < self.rules.most && self.rules.every_s > 0;
        Coins {
            amount: self.amount,
            most: self.rules.most,
            grows_in: grows.then(|| self.since + self.rules.every_s - self.now),
        }
    }
}

/// The purse of `owner` with all that has grown; `None` for nobody.
fn purse(db: &Connection, owner: i32) -> Result<Option<Purse>> {
    db.prepare_cached(
        "SELECT p.coins,p.since,coin_rule(c.level,0),coin_rule(c.level,1),coin_rule(c.level,2),
                server_time(),p.most
         FROM characters c LEFT JOIN character_coins p ON p.character_id=c.id WHERE c.id=?1",
    )?
    .query_row([owner], |row| {
        let rules = CoinRules {
            most: row.get(2)?,
            growth: row.get(3)?,
            every_s: row.get(4)?,
        };
        let now = row.get(5)?;
        // A maximum that has grown came with a level, which fills the purse.
        let filled = match row.get::<_, Option<i32>>(6)? {
            Some(before) if before < rules.most => rules.most,
            _ => 0,
        };
        let purse = Purse {
            amount: row
                .get::<_, Option<i32>>(0)?
                .map_or(rules.most, |held| held.max(filled)),
            since: row.get::<_, Option<i64>>(1)?.unwrap_or(now),
            rules,
            now,
        };
        Ok(purse.grown())
    })
    .optional()
}

fn save(tx: &Transaction<'_>, owner: i32, purse: Purse) -> Result<Coins> {
    // `most` tells the trigger of a level up whether there is something to fill.
    tx.prepare_cached(
        "INSERT INTO character_coins (character_id,coins,since,most) VALUES (?1,?2,?3,?4)
         ON CONFLICT(character_id) DO UPDATE
         SET coins=excluded.coins,since=excluded.since,most=excluded.most",
    )?
    .execute(params![owner, purse.amount, purse.since, purse.rules.most])?;
    Ok(purse.coins())
}

struct RunRow {
    run: Run,
    /// The character left it so many seconds ago; `None` while it is inside.
    outside_s: Option<i64>,
}

/// The row of `owner` for the copy of `terms`. A run that is over by its age is not paid.
fn run_row(tx: &Transaction<'_>, owner: i32, terms: &RunTerms) -> Result<Option<RunRow>> {
    tx.prepare_cached(
        "SELECT paid_at+?4-server_ran(),cleared,server_ran()-left_at FROM character_dungeon_runs
         WHERE character_id=?1 AND continent_id=?2 AND copy=?3",
    )?
    .query_row(
        params![owner, terms.continent, terms.copy as i64, terms.most_s],
        |row| {
            Ok(RunRow {
                run: Run {
                    ends_in: row.get::<_, Option<i64>>(0)?.filter(|&left| left > 0),
                    cleared: row.get(1)?,
                },
                outside_s: row.get(2)?,
            })
        },
    )
    .optional()
}

/// The run `owner` goes back into when it enters the dungeon of `terms`. See
/// [`Store::enter_run`].
fn current_run(
    tx: &Transaction<'_>,
    owner: i32,
    terms: &RunTerms,
    again: Option<bool>,
) -> Result<Option<Run>> {
    let same = run_row(tx, owner, terms)?.filter(|row| {
        let goes_on = match row.outside_s {
            None => true,
            Some(outside) => !row.run.cleared && outside <= terms.keep_s,
        };
        again.unwrap_or(goes_on)
    });
    Ok(same.map(|row| row.run))
}

/// Begins a run that is not paid, without the kills of the last one.
fn begin_run(tx: &Transaction<'_>, owner: i32, terms: &RunTerms) -> Result<()> {
    let key = params![owner, terms.continent, terms.copy as i64];
    tx.prepare_cached(
        "DELETE FROM character_dungeon_runs WHERE character_id=?1 AND continent_id=?2 AND copy=?3",
    )?
    .execute(key)?;
    tx.prepare_cached(
        "INSERT INTO character_dungeon_runs (character_id,continent_id,copy,cleared)
         VALUES (?1,?2,?3,0)",
    )?
    .execute(key)?;
    Ok(())
}

/// The entries of `owner` into the dungeon on the day of `terms`.
fn entries(tx: &Transaction<'_>, owner: i32, terms: &RunTerms) -> Result<u32> {
    let used = tx
        .prepare_cached(
            "SELECT entries FROM character_dungeon_entries
             WHERE character_id=?1 AND continent_id=?2 AND day=?3",
        )?
        .query_row(params![owner, terms.continent, terms.day], |row| row.get(0))
        .optional()?;
    Ok(used.unwrap_or(0))
}

fn bar(tx: &Transaction<'_>, owner: i32, terms: &RunTerms) -> Result<Option<RunBar>> {
    if terms.daily_limit > 0 && entries(tx, owner, terms)? >= terms.daily_limit {
        return Ok(Some(RunBar::NoEntries));
    }
    let held = purse(tx, owner)?.map_or(0, |purse| purse.amount);
    Ok((held < terms.coins).then_some(RunBar::LacksCoins))
}

/// Takes the price, counts the entry and begins a run. Only after [`bar`] had nothing against it.
fn pay(tx: &Transaction<'_>, owner: i32, terms: &RunTerms) -> Result<(Run, Coins)> {
    let used = entries(tx, owner, terms)?;
    tx.prepare_cached(
        "INSERT INTO character_dungeon_entries (character_id,continent_id,day,entries)
         VALUES (?1,?2,?3,?4)
         ON CONFLICT(character_id,continent_id) DO UPDATE SET day=?3,entries=?4",
    )?
    .execute(params![owner, terms.continent, terms.day, used + 1])?;
    begin_run(tx, owner, terms)?;
    tx.prepare_cached(
        "UPDATE character_dungeon_runs SET paid_at=server_ran()
         WHERE character_id=?1 AND continent_id=?2 AND copy=?3",
    )?
    .execute(params![owner, terms.continent, terms.copy as i64])?;
    let run = Run {
        ends_in: Some(terms.most_s),
        cleared: false,
    };
    let coins = match purse(tx, owner)? {
        Some(purse) if terms.coins > 0 => save(tx, owner, purse.with(-terms.coins))?,
        purse => purse.map(Purse::coins).unwrap_or_default(),
    };
    Ok((run, coins))
}

impl Store {
    /// Sets how many coins a character of a level holds and how they grow; in a new store nobody
    /// has any. An SQL function like [`Self::limit_stacks`].
    pub fn grow_coins(&self, rules: impl Fn(i32) -> CoinRules + Send + 'static) -> Result<()> {
        self.connection.create_scalar_function(
            "coin_rule",
            2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
            move |context| {
                let rules = rules(context.get(0)?);
                Ok(match context.get::<i32>(1)? {
                    0 => i64::from(rules.most.max(0)),
                    1 => i64::from(rules.growth.max(0)),
                    _ => rules.every_s,
                })
            },
        )
    }

    pub fn coins(&self, owner: i32) -> Result<Coins> {
        let purse = purse(&self.connection, owner)?;
        Ok(purse.map(Purse::coins).unwrap_or_default())
    }

    /// The clock has been set back, to `now`. What was to begin later begins now, or a character
    /// would gain nothing, and keep its entries of a day, until the wrong time comes.
    pub(crate) fn clock_set_back(tx: &Transaction<'_>, now: i64) -> Result<()> {
        tx.execute("UPDATE character_coins SET since=?1 WHERE since>?1", [now])?;
        tx.execute(
            "UPDATE character_dungeon_entries SET day=?1 WHERE day>?1",
            [now.div_euclid(86_400)],
        )?;
        Ok(())
    }

    /// Adds coins, also above the maximum, or takes some, for GM commands.
    pub fn add_coins(&mut self, owner: i32, change: i32) -> Result<Coins> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(purse) = purse(&tx, owner)? else {
            return Ok(Coins::default());
        };
        let coins = save(&tx, owner, purse.with(change))?;
        tx.commit()?;
        Ok(coins)
    }

    /// Uses up one item for its `coins`. They may go above the maximum, but not when it is
    /// reached already.
    pub fn use_coin_item(
        &mut self,
        owner: i32,
        item: u32,
        db_id: Option<i64>,
        coins: i32,
    ) -> Result<CoinItem> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(purse) = purse(&tx, owner)? else {
            return Ok(CoinItem::NotHeld);
        };
        if coins > 0 && purse.amount >= purse.rules.most {
            return Ok(CoinItem::Full);
        }
        if !consume_inventory_item(&tx, owner, item, db_id)? {
            return Ok(CoinItem::NotHeld);
        }
        let coins = save(&tx, owner, purse.with(coins))?;
        tx.commit()?;
        Ok(CoinItem::Used(coins))
    }

    /// What keeps `owner` from a run now; nothing keeps it from going back into its paid one.
    /// `again` as for [`Self::enter_run`].
    pub fn run_bar(
        &mut self,
        owner: i32,
        terms: &RunTerms,
        again: Option<bool>,
    ) -> Result<Option<RunBar>> {
        let tx = self.connection.transaction()?;
        match current_run(&tx, owner, terms, again)? {
            Some(run) if run.paid() => Ok(None),
            _ => bar(&tx, owner, terms),
        }
    }

    /// Brings `owner` into a dungeon: back into its run, or into a new one, which is paid now
    /// or with [`Self::pay_run`].
    ///
    /// Without `again` a run goes on while the character stays inside, also through a relog, and
    /// for a while after it has left, but not once it is cleared. A party with a copy of its own
    /// says it instead: `Some(true)` goes on with the run in that copy, if the character has one,
    /// and `Some(false)` begins one.
    pub fn enter_run(
        &mut self,
        owner: i32,
        terms: &RunTerms,
        again: Option<bool>,
    ) -> Result<std::result::Result<RunStep, RunBar>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Those nobody can go back into.
        tx.prepare_cached(
            "DELETE FROM character_dungeon_runs WHERE character_id=?1 AND left_at<=server_ran()-?2",
        )?
        .execute(params![owner, terms.most_s])?;
        let current = current_run(&tx, owner, terms, again)?;
        let mut step = RunStep {
            run: current.unwrap_or_default(),
            ..Default::default()
        };
        if !step.run.paid() {
            if let Some(bar) = bar(&tx, owner, terms)? {
                return Ok(Err(bar));
            }
            if terms.on_entry {
                let (run, coins) = pay(&tx, owner, terms)?;
                (step.run, step.paid) = (run, Some(coins));
            } else {
                begin_run(&tx, owner, terms)?;
                step.run = Run::default();
            }
        }
        tx.prepare_cached(
            "UPDATE character_dungeon_runs SET left_at=NULL
             WHERE character_id=?1 AND continent_id=?2 AND copy=?3",
        )?
        .execute(params![owner, terms.continent, terms.copy as i64])?;
        tx.commit()?;
        Ok(Ok(step))
    }

    /// Pays the run `owner` is on, once: the coins and the entry of the day, both or neither.
    /// Also counts `kill`: when its NPC has died as often as it may in this run, the kill belongs
    /// to the next one, which is paid at once. Nothing counts in a run that cannot be paid.
    pub fn pay_run(
        &mut self,
        owner: i32,
        terms: &RunTerms,
        kill: Option<RunKill>,
    ) -> Result<std::result::Result<RunStep, RunBar>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut step = RunStep {
            run: run_row(&tx, owner, terms)?.map_or(Run::default(), |row| row.run),
            ..Default::default()
        };
        if let Some(kill) = kill {
            step.kills = tx
                .prepare_cached(
                    "SELECT kills FROM character_dungeon_run_kills WHERE character_id=?1
                     AND continent_id=?2 AND copy=?3 AND hunting_zone_id=?4 AND template_id=?5",
                )?
                .query_row(
                    params![
                        owner,
                        terms.continent,
                        terms.copy as i64,
                        kill.hunting_zone,
                        kill.template
                    ],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);
        }
        if !step.run.paid() || kill.is_some_and(|kill| step.kills >= kill.most.max(1)) {
            if let Some(bar) = bar(&tx, owner, terms)? {
                return Ok(Err(bar));
            }
            let (run, coins) = pay(&tx, owner, terms)?;
            step = RunStep {
                run,
                paid: Some(coins),
                kills: 0,
            };
        }
        if let Some(kill) = kill {
            step.kills += 1;
            tx.prepare_cached(
                "INSERT INTO character_dungeon_run_kills
                 (character_id,continent_id,copy,hunting_zone_id,template_id,kills)
                 VALUES (?1,?2,?3,?4,?5,1)
                 ON CONFLICT DO UPDATE SET kills=kills+1",
            )?
            .execute(params![
                owner,
                terms.continent,
                terms.copy as i64,
                kill.hunting_zone,
                kill.template
            ])?;
        }
        tx.commit()?;
        Ok(Ok(step))
    }

    /// `owner` is no longer in the dungeon of its run.
    pub fn leave_run(&self, owner: i32) -> Result<()> {
        self.connection
            .prepare_cached(
                "UPDATE character_dungeon_runs SET left_at=server_ran()
                 WHERE character_id=?1 AND left_at IS NULL",
            )?
            .execute([owner])?;
        Ok(())
    }

    /// Ends the runs of `owner`, for GM commands.
    pub fn forget_runs(&self, owner: i32) -> Result<()> {
        self.connection.execute(
            "DELETE FROM character_dungeon_runs WHERE character_id=?1",
            [owner],
        )?;
        Ok(())
    }
}

impl Store {
    /// The coins of every character of `account`, for the lobby.
    pub fn account_coins(&self, account: &str) -> Result<Vec<(i32, Coins)>> {
        let mut query = self
            .connection
            .prepare_cached("SELECT id FROM characters WHERE account_name=?1 ORDER BY id")?;
        let ids: Vec<i32> = query
            .query_map([account], |row| row.get(0))?
            .collect::<Result<_>>()?;
        ids.into_iter()
            .map(|id| Ok((id, self.coins(id)?)))
            .collect()
    }
}

#[cfg(test)]
mod tests;
