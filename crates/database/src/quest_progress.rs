// SPDX-License-Identifier: AGPL-3.0-only

mod effects;
mod event;

#[cfg(test)]
mod tests;

pub(crate) use effects::apply_effects;
use effects::apply_quest_items;

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Result, Row, Transaction, TransactionBehavior, params};

use crate::{
    Store,
    inventory::{
        IN_BAG,
        changes::{WriteScope, apply_delta, discard_owned, restore_missing},
    },
    journal::SavedQuest,
};

#[derive(Clone, Copy)]
pub struct QuestStart {
    pub id: i32,
    pub step: i32,
    pub target_count: i32,
}

pub struct QuestRecovery {
    pub quest: i32,
    pub step: i32,
    pub item: u32,
    pub amount: i32,
    /// Bind the copies to the character, so that they cannot be sent away and asked for again.
    pub bound: bool,
}

/// What [`Store::restore_quest_items`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestRestore {
    Restored,
    /// The character owns every item, or the tasks are not active.
    NothingMissing,
    /// The missing items do not fit the bag; none was added.
    BagFull,
}

pub struct QuestItemChange {
    pub item: u32,
    pub amount: i32,
    pub mode: QuestItemMode,
}

/// How a quest item change applies to the inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestItemMode {
    /// Adds or removes exactly `amount`; a missing item fails the transition.
    Exact,
    /// Fills the deficit up to `amount`, counting stored and equipped copies. `bound` binds the
    /// new copies, so that they cannot be sent away and asked for again.
    RestoreMissing { bound: bool },
    /// Adds `amount` the first time this character gets the item from `quest`, and never again.
    Gift { quest: i32 },
    /// Removes up to `amount` from the bag. An item the
    /// player no longer holds is skipped instead of failing the task.
    DiscardOwned,
}

#[derive(Clone, Copy)]
pub struct CharacterProgression {
    pub level: i32,
    pub exp: i64,
    pub hp: i64,
    pub mp: i32,
    pub money: i64,
}

pub struct QuestTravel {
    pub zone: i32,
    pub xyz: [f32; 3],
    pub heading: i16,
}

#[derive(Default)]
pub struct QuestEffects {
    pub items: Vec<QuestItemChange>,
    pub progression: Option<CharacterProgression>,
    pub travel: Option<QuestTravel>,
    /// Skill polishing experience.
    pub polishing_exp: i64,
    /// The enhancement points after it.
    pub ep: Option<crate::EpState>,
}

#[derive(Default)]
pub struct QuestTransition {
    pub next_step: i32,
    pub next_target_count: i32,
    pub complete: bool,
    pub effects: QuestEffects,
}

impl QuestTransition {
    fn valid(&self, step: i32) -> bool {
        step > 0
            && (self.next_step == 0
                || self.next_step > 0 && self.next_step != step && !self.complete)
            && self.next_target_count >= 0
    }
}

fn read_quest(row: &Row<'_>) -> Result<SavedQuest> {
    Ok(SavedQuest {
        id: row.get(0)?,
        step: row.get(1)?,
        progress: row.get(2)?,
        target_count: row.get(3)?,
        completed: row.get(4)?,
        terminal_task: None,
    })
}

fn remember_terminal_task(
    tx: &rusqlite::Connection,
    owner: i32,
    quest: i32,
    step: i32,
) -> Result<()> {
    tx.execute(
        "INSERT INTO quest_terminal_tasks (character_id,quest_id,task_id) VALUES (?1,?2,?3)
         ON CONFLICT(character_id,quest_id) DO UPDATE SET task_id=excluded.task_id",
        params![owner, quest, step],
    )?;
    Ok(())
}

pub(crate) fn insert_quest(tx: &Transaction<'_>, owner: i32, start: QuestStart) -> Result<bool> {
    if start.id <= 0 || start.step <= 0 || start.target_count < 0 {
        return Ok(false);
    }
    let taken = tx.execute(
        "INSERT OR IGNORE INTO character_quests
         (character_id,quest_id,step,progress,target_count,completed)
         SELECT ?1,?2,?3,0,?4,0 WHERE EXISTS (SELECT 1 FROM characters WHERE id=?1)",
        params![owner, start.id, start.step, start.target_count],
    )? == 1;
    if taken {
        tx.execute(
            "DELETE FROM character_abandoned_quests WHERE character_id=?1 AND quest_id=?2",
            params![owner, start.id],
        )?;
    }
    Ok(taken)
}

fn stamp_completion(tx: &rusqlite::Connection, owner: i32, quest: i32) -> Result<()> {
    tx.execute(
        "INSERT INTO quest_completion_times (character_id,quest_id,completion_time)
         VALUES (?1,?2,unixepoch())",
        params![owner, quest],
    )?;
    tx.execute(
        "DELETE FROM character_hidden_quests WHERE character_id=?1 AND quest_id=?2",
        params![owner, quest],
    )?;
    Ok(())
}

impl Store {
    pub fn accept_quest(&mut self, owner: i32, start: QuestStart) -> Result<bool> {
        self.accept_quest_with_items(owner, start, &[])
    }

    pub fn accept_quest_with_items(
        &mut self,
        owner: i32,
        start: QuestStart,
        items: &[QuestItemChange],
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !insert_quest(&tx, owner, start)? || !apply_quest_items(&tx, owner, items)? {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// Moves items without a step of a quest, all or none; `false` when one is missing or the bag
    /// is full.
    pub fn change_items(&mut self, owner: i32, changes: &[QuestItemChange]) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !apply_quest_items(&tx, owner, changes)? {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// Adds what the character lacks of the requested items, wherever it keeps the others.
    /// Recheck the journal inside the write transaction. An earlier world snapshot
    /// may refer to a task the character has already finished or abandoned.
    pub fn restore_quest_items(
        &mut self,
        owner: i32,
        requests: &[QuestRecovery],
    ) -> Result<QuestRestore> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = tx.total_changes();
        for request in requests {
            if request.step <= 0 || request.amount <= 0 || request.item == 0 {
                continue;
            }
            let active: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM character_quests
                 WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0)",
                params![owner, request.quest, request.step],
                |r| r.get(0),
            )?;
            let QuestRecovery {
                item,
                amount,
                bound,
                ..
            } = *request;
            if active && !restore_missing(&tx, owner, item, amount, bound)? {
                return Ok(QuestRestore::BagFull);
            }
        }
        let changed = tx.total_changes() != before;
        tx.commit()?;
        Ok(if changed {
            QuestRestore::Restored
        } else {
            QuestRestore::NothingMissing
        })
    }

    /// Credit authoritative objective events, advancing and applying effects only at the goal.
    pub fn record_objectives(
        &mut self,
        owner: i32,
        quest: i32,
        step: i32,
        credits: &[(i32, i32)],
        transition: &QuestTransition,
    ) -> Result<Option<SavedQuest>> {
        let mut event = self.quest_event();
        let result =
            event.record_objectives_with_item(owner, quest, step, credits, transition, None)?;
        event.commit()?;
        Ok(result)
    }

    /// One event can credit several quests. Only start writing on the first match.
    pub fn quest_event(&self) -> QuestEvent<'_> {
        QuestEvent {
            store: self,
            transaction: None,
            amount: 1,
        }
    }

    pub fn advance_quest(
        &mut self,
        owner: i32,
        quest: i32,
        step: i32,
        transition: &QuestTransition,
    ) -> Result<Option<SavedQuest>> {
        let mut event = self.quest_event();
        let result = event.advance_quest(owner, quest, step, transition)?;
        event.commit()?;
        Ok(result)
    }

    /// Complete a turn-in once, persisting rewards, follow-ups and the completion time together.
    pub fn complete_quest(
        &mut self,
        owner: i32,
        quest: i32,
        effects: &QuestEffects,
        follow_ups: &[QuestStart],
    ) -> Result<bool> {
        self.complete_quest_at_step(owner, quest, 0, effects, follow_ups)
    }

    pub fn complete_quest_at_step(
        &mut self,
        owner: i32,
        quest: i32,
        step: i32,
        effects: &QuestEffects,
        follow_ups: &[QuestStart],
    ) -> Result<bool> {
        if step < 0 {
            return Ok(false);
        }
        let now = self.clock().now();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "UPDATE character_quests SET step=0,completed=1
             WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0",
            params![owner, quest, step],
        )? != 1
            || !apply_effects(&tx, owner, effects, now)?
        {
            return Ok(false);
        }
        stamp_completion(&tx, owner, quest)?;
        for &start in follow_ups {
            if start.id <= 0 || start.step <= 0 || start.target_count < 0 {
                return Ok(false);
            }
            insert_quest(&tx, owner, start)?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Pays one turn-in of a repeatable quest at `step` and restarts it at `restart`. A
    /// `limit` above zero caps the turn-ins; the last allowed one completes the quest.
    pub fn repeat_quest_at_step(
        &mut self,
        owner: i32,
        quest: i32,
        step: i32,
        effects: &QuestEffects,
        restart: QuestStart,
        limit: u32,
    ) -> Result<bool> {
        if step < 0 || restart.step <= 0 || restart.target_count < 0 || restart.id != quest {
            return Ok(false);
        }
        let now = self.clock().now();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let repeats: u32 = tx
            .query_row(
                "SELECT repeats FROM quest_repeat_counts WHERE character_id=?1 AND quest_id=?2",
                params![owner, quest],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0);
        if limit > 0 && repeats >= limit {
            return Ok(false);
        }
        let last = limit > 0 && repeats + 1 >= limit;
        let updated = if last {
            tx.execute(
                "UPDATE character_quests SET step=0,completed=1
                 WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0",
                params![owner, quest, step],
            )?
        } else {
            tx.execute(
                "UPDATE character_quests SET step=?4,progress=0,target_count=?5
                 WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0",
                params![owner, quest, step, restart.step, restart.target_count],
            )?
        };
        if updated != 1 || !apply_effects(&tx, owner, effects, now)? {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM quest_objective_progress WHERE character_id=?1 AND quest_id=?2",
            params![owner, quest],
        )?;
        tx.execute(
            "INSERT INTO quest_repeat_counts (character_id,quest_id,repeats) VALUES (?1,?2,1)
             ON CONFLICT(character_id,quest_id) DO UPDATE SET repeats=repeats+1",
            params![owner, quest],
        )?;
        tx.execute(
            "INSERT INTO quest_completion_times (character_id,quest_id,completion_time)
             VALUES (?1,?2,unixepoch())
             ON CONFLICT(character_id,quest_id) DO UPDATE SET completion_time=unixepoch()",
            params![owner, quest],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn quest_completion_times(&self, owner: i32) -> Result<Vec<(i32, i64)>> {
        let mut query = self.connection.prepare_cached(
            "SELECT quest_id,completion_time FROM quest_completion_times
             WHERE character_id=?1 ORDER BY quest_id",
        )?;
        query
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }
}

/// A rejected transition rolls back to its savepoint. Dropping the event on a
/// database or serialization error rolls back all previously accepted transitions.
pub struct QuestEvent<'a> {
    store: &'a Store,
    transaction: Option<Transaction<'a>>,
    amount: i32,
}
