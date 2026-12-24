// SPDX-License-Identifier: AGPL-3.0-only
//! Vanguard requests and reputation of a character. A request the character holds is a row of the
//! quest journal like any other quest, so kills count for it there. This adds what was reported
//! today and this week, which requests the tracker shows, and the pay.

use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use std::collections::HashSet;

use crate::{
    NewParcel, QuestEffects, QuestStart, ShopPurchase, Store,
    inventory::changes::add_item,
    parcels::mail_copies,
    quest_progress::{apply_effects, insert_quest},
};

/// Numbers of the current day and week. Each starts at its reset, and they go up unless the
/// operator sets the clock back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RequestPeriod {
    pub day: i64,
    pub week: i64,
}

/// The daily limit a report counts toward, besides the total.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestCount {
    Dungeon,
    Battleground,
    Field,
}

/// What a character reported in the current period.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestState {
    /// Counted reports of today, by limit.
    pub dungeons: i32,
    pub battlegrounds: i32,
    pub fields: i32,
    /// Counted reports of this week.
    pub week: i32,
    /// The bonus of this week is paid.
    pub bonus_paid: bool,
    /// Quests of every request reported today, counted or not.
    pub reported: HashSet<i32>,
    /// Quests of the requests the tracker shows.
    pub tracked: HashSet<i32>,
    /// The requests were last handed out on an earlier day, or never.
    pub new_day: bool,
    /// The day or the week lies ahead of the clock, which was set back since.
    pub ahead: bool,
}

impl RequestState {
    pub fn today(&self) -> i32 {
        self.dungeons + self.battlegrounds + self.fields
    }
}

/// Items as `(item, amount)`, by where they went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaidItems {
    pub bag: Vec<(u32, u32)>,
    /// Those the bag had no room for.
    pub mailed: Vec<(u32, u32)>,
}

/// Points for a reputation, which never go above `most`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReputationPay {
    pub reputation: i32,
    pub points: i32,
    pub most: i32,
}

/// A reputation after a payment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReputationPaid {
    pub reputation: i32,
    pub gained: i32,
    /// Those above the maximum, which nobody gets.
    pub lost: i32,
    pub points: i32,
}

/// A request that is reported, and what it pays.
pub struct RequestReport<'a> {
    pub quest: i32,
    /// The quest task that is the report. The quest has to be there.
    pub step: i32,
    /// `None` for a report beyond the day's limit.
    pub count: Option<RequestCount>,
    /// Level, experience, money and skill polishing experience.
    pub effects: QuestEffects,
    pub items: &'a [(u32, u32)],
    pub reputation: &'a [ReputationPay],
    /// The mail for items that find no room.
    pub letter: NewParcel<'a>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestPaid {
    pub items: PaidItems,
    pub reputation: Vec<ReputationPaid>,
}

/// Brings the counts of `owner` to `period`. When the clock had run ahead, the day and the week
/// come back to it and keep their counts, so that they end like any others.
fn start_period(tx: &Transaction<'_>, owner: i32, period: RequestPeriod) -> Result<()> {
    tx.execute(
        "INSERT INTO character_requests (character_id,day,week) VALUES (?1,?2,?3)
         ON CONFLICT(character_id) DO UPDATE SET
             dungeons=IIF(day<?2,0,dungeons),
             battlegrounds=IIF(day<?2,0,battlegrounds),
             fields=IIF(day<?2,0,fields),
             week_reports=IIF(week<?3,0,week_reports),
             bonus_paid=IIF(week<?3,0,bonus_paid),
             day=?2,
             week=?3",
        params![owner, period.day, period.week],
    )?;
    tx.execute(
        "DELETE FROM character_request_reports WHERE character_id=?1 AND day<?2",
        params![owner, period.day],
    )?;
    tx.execute(
        "UPDATE character_request_reports SET day=?2 WHERE character_id=?1 AND day>?2",
        params![owner, period.day],
    )?;
    Ok(())
}

fn forget_request(tx: &Transaction<'_>, owner: i32, quest: i32) -> Result<()> {
    for table in [
        "character_quests",
        "quest_objective_progress",
        "quest_completion_times",
        "character_hidden_quests",
        "character_tracked_requests",
    ] {
        tx.prepare_cached(&format!(
            "DELETE FROM {table} WHERE character_id=?1 AND quest_id=?2"
        ))?
        .execute(params![owner, quest])?;
    }
    Ok(())
}

/// Each item goes into the bag as a whole, or by mail as a whole. `None` when neither takes one.
pub(crate) fn pay_items(
    tx: &Transaction<'_>,
    owner: i32,
    items: &[(u32, u32)],
    letter: &NewParcel<'_>,
) -> Result<Option<PaidItems>> {
    let mut paid = PaidItems::default();
    for &(item, amount) in items {
        if add_item(tx, owner, item, amount)? {
            paid.bag.push((item, amount));
        } else {
            paid.mailed.push((item, amount));
        }
    }
    Ok(mail_copies(tx, owner, letter, &paid.mailed)?.then_some(paid))
}

impl Store {
    /// What `owner` reported, as of `period`.
    pub fn request_state(&self, owner: i32, period: RequestPeriod) -> Result<RequestState> {
        let mut state = self
            .connection
            .query_row(
                "SELECT day>=?2,dungeons,battlegrounds,fields,week>=?3,week_reports,bonus_paid,
                        day>?2 OR week>?3
                 FROM character_requests WHERE character_id=?1",
                params![owner, period.day, period.week],
                |row| {
                    let (today, this_week): (bool, bool) = (row.get(0)?, row.get(4)?);
                    let mut state = RequestState {
                        new_day: !today,
                        ahead: row.get(7)?,
                        ..Default::default()
                    };
                    if today {
                        state.dungeons = row.get(1)?;
                        state.battlegrounds = row.get(2)?;
                        state.fields = row.get(3)?;
                    }
                    if this_week {
                        state.week = row.get(5)?;
                        state.bonus_paid = row.get(6)?;
                    }
                    Ok(state)
                },
            )
            .optional()?
            .unwrap_or(RequestState {
                new_day: true,
                ..Default::default()
            });
        state.reported = self
            .connection
            .prepare_cached(
                "SELECT quest_id FROM character_request_reports
                 WHERE character_id=?1 AND day>=?2",
            )?
            .query_map(params![owner, period.day], |row| row.get(0))?
            .collect::<Result<_>>()?;
        state.tracked = self
            .connection
            .prepare_cached(
                "SELECT quest_id FROM character_tracked_requests WHERE character_id=?1",
            )?
            .query_map([owner], |row| row.get(0))?
            .collect::<Result<_>>()?;
        Ok(state)
    }

    /// Takes the requests with the quests `dropped` from `owner` and hands out `started`.
    pub fn assign_requests(
        &mut self,
        owner: i32,
        period: RequestPeriod,
        dropped: &[i32],
        started: &[QuestStart],
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        start_period(&tx, owner, period)?;
        for &quest in dropped {
            forget_request(&tx, owner, quest)?;
        }
        for &start in started {
            // A GM command may have left it as a completed quest.
            forget_request(&tx, owner, start.id)?;
            if !insert_quest(&tx, owner, start)? {
                return Ok(false);
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// Pays a request that is ready, counts it and takes it away, all of it or nothing. `None`
    /// when `owner` does not hold it, or not at its report.
    pub fn report_request(
        &mut self,
        owner: i32,
        period: RequestPeriod,
        report: &RequestReport<'_>,
    ) -> Result<Option<RequestPaid>> {
        let now = self.clock().now();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Whoever takes the row away gets the pay, and that happens once.
        let taken = tx.execute(
            "DELETE FROM character_quests
             WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0",
            params![owner, report.quest, report.step],
        )?;
        if taken != 1 {
            return Ok(None);
        }
        forget_request(&tx, owner, report.quest)?;
        start_period(&tx, owner, period)?;
        tx.execute(
            "INSERT INTO character_request_reports (character_id,quest_id,day)
             SELECT ?1,?2,day FROM character_requests WHERE character_id=?1
             ON CONFLICT(character_id,quest_id) DO UPDATE SET day=excluded.day",
            params![owner, report.quest],
        )?;
        if let Some(count) = report.count {
            let column = match count {
                RequestCount::Dungeon => "dungeons",
                RequestCount::Battleground => "battlegrounds",
                RequestCount::Field => "fields",
            };
            tx.execute(
                &format!(
                    "UPDATE character_requests
                     SET {column}={column}+1,week_reports=week_reports+1 WHERE character_id=?1"
                ),
                [owner],
            )?;
        }
        if !apply_effects(&tx, owner, &report.effects, now)? {
            return Ok(None);
        }
        let Some(items) = pay_items(&tx, owner, report.items, &report.letter)? else {
            return Ok(None);
        };
        let mut paid = RequestPaid {
            items,
            reputation: Vec::new(),
        };
        for pay in report.reputation {
            paid.reputation.push(add_reputation(&tx, owner, *pay)?);
        }
        tx.commit()?;
        Ok(Some(paid))
    }

    /// Pays the bonus of the week once `goal` reports count for it. `None` before that, and when
    /// it is paid already.
    pub fn pay_weekly_bonus(
        &mut self,
        owner: i32,
        period: RequestPeriod,
        goal: i32,
        items: &[(u32, u32)],
        letter: &NewParcel<'_>,
    ) -> Result<Option<PaidItems>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        start_period(&tx, owner, period)?;
        if tx.execute(
            "UPDATE character_requests SET bonus_paid=1
             WHERE character_id=?1 AND bonus_paid=0 AND week_reports>=?2",
            params![owner, goal],
        )? != 1
        {
            return Ok(None);
        }
        let paid = pay_items(&tx, owner, items, letter)?;
        if paid.is_some() {
            tx.commit()?;
        }
        Ok(paid)
    }

    pub fn track_request(&self, owner: i32, quest: i32, show: bool) -> Result<()> {
        let query = if show {
            "INSERT OR IGNORE INTO character_tracked_requests (character_id,quest_id)
             SELECT character_id,quest_id FROM character_quests
             WHERE character_id=?1 AND quest_id=?2 AND completed=0"
        } else {
            "DELETE FROM character_tracked_requests WHERE character_id=?1 AND quest_id=?2"
        };
        self.connection
            .prepare_cached(query)?
            .execute(params![owner, quest])?;
        Ok(())
    }

    /// `(reputation, points)` of `owner`, for all that ever had any.
    pub fn reputations(&self, owner: i32) -> Result<Vec<(i32, i32)>> {
        self.connection
            .prepare_cached(
                "SELECT reputation_id,points FROM character_reputations
                 WHERE character_id=?1 ORDER BY reputation_id",
            )?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Pays `cost` points of a reputation for `goods` (items with their amounts), all or nothing.
    pub fn buy_with_points(
        &mut self,
        owner: i32,
        reputation: i32,
        cost: u32,
        goods: &[(u32, u32)],
    ) -> Result<ShopPurchase> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let paid = tx.execute(
            "UPDATE character_reputations SET points=points-?3
             WHERE character_id=?1 AND reputation_id=?2 AND points>=?3",
            params![owner, reputation, cost],
        )?;
        if cost == 0 || paid == 0 {
            return Ok(ShopPurchase::TooLittle);
        }
        for &(item, amount) in goods {
            if !add_item(&tx, owner, item, amount)? {
                return Ok(ShopPurchase::BagFull);
            }
        }
        tx.commit()?;
        Ok(ShopPurchase::Bought)
    }

    /// Sets the points of a reputation, for GM commands.
    pub fn set_reputation(&self, owner: i32, reputation: i32, points: i32) -> Result<()> {
        self.connection.execute(
            "INSERT INTO character_reputations (character_id,reputation_id,points)
             VALUES (?1,?2,?3) ON CONFLICT(character_id,reputation_id) DO UPDATE SET points=?3",
            params![owner, reputation, points.max(0)],
        )?;
        Ok(())
    }

    /// Forgets what `owner` reported today, so that the next look hands the requests out anew.
    pub fn reset_requests(&self, owner: i32) -> Result<()> {
        self.connection.execute(
            "DELETE FROM character_request_reports WHERE character_id=?1",
            [owner],
        )?;
        self.connection.execute(
            "UPDATE character_requests SET day=-1,dungeons=0,battlegrounds=0,fields=0
             WHERE character_id=?1",
            [owner],
        )?;
        Ok(())
    }
}

pub(crate) fn add_reputation(
    tx: &Transaction<'_>,
    owner: i32,
    pay: ReputationPay,
) -> Result<ReputationPaid> {
    let before: i32 = tx
        .query_row(
            "SELECT points FROM character_reputations WHERE character_id=?1 AND reputation_id=?2",
            params![owner, pay.reputation],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0);
    // A balance above the cap, set by hand, does not shrink.
    let points = before
        .saturating_add(pay.points.max(0))
        .min(pay.most.max(before));
    tx.execute(
        "INSERT INTO character_reputations (character_id,reputation_id,points)
         VALUES (?1,?2,?3) ON CONFLICT(character_id,reputation_id) DO UPDATE SET points=?3",
        params![owner, pay.reputation, points],
    )?;
    Ok(ReputationPaid {
        reputation: pay.reputation,
        gained: points - before,
        lost: pay.points.max(0) - (points - before),
        points,
    })
}

#[cfg(test)]
mod tests;
