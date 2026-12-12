// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Result, Row, Transaction, TransactionBehavior, params};

use crate::{
    Container, Store,
    inventory::changes::{WriteScope, apply_delta, restore_missing},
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
}

pub struct QuestItemChange {
    pub item: u32,
    pub amount: i32,
    pub restore_missing: bool,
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
            && (self.next_step == 0 || self.next_step > step && !self.complete)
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

fn insert_quest(tx: &Transaction<'_>, owner: i32, start: QuestStart) -> Result<bool> {
    if start.id <= 0 || start.step <= 0 || start.target_count < 0 {
        return Ok(false);
    }
    Ok(tx.execute(
        "INSERT OR IGNORE INTO character_quests
         (character_id,quest_id,step,progress,target_count,completed)
         SELECT ?1,?2,?3,0,?4,0 WHERE EXISTS (SELECT 1 FROM characters WHERE id=?1)",
        params![owner, start.id, start.step, start.target_count],
    )? == 1)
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

fn apply_quest_items(
    tx: &impl WriteScope,
    owner: i32,
    changes: &[QuestItemChange],
) -> Result<bool> {
    for change in changes {
        let applied = if change.restore_missing {
            restore_missing(tx, owner, change.item, change.amount)?
        } else {
            apply_delta(tx, owner, change.item, change.amount)?
        };
        if !applied {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn apply_effects(
    tx: &impl WriteScope,
    owner: i32,
    effects: &QuestEffects,
) -> Result<bool> {
    if !apply_quest_items(tx, owner, &effects.items)? {
        return Ok(false);
    }
    if let Some(progression) = &effects.progression
        && (!(1..=70).contains(&progression.level)
            || progression.exp < 0
            || progression.hp < 0
            || progression.mp < 0
            || progression.money < 0
            || tx.execute(
                "UPDATE characters SET level=?2,exp=?3,hp=?4,mp=?5,money=?6 WHERE id=?1",
                params![
                    owner,
                    progression.level,
                    progression.exp,
                    progression.hp,
                    progression.mp,
                    progression.money
                ],
            )? != 1)
    {
        return Ok(false);
    }
    if let Some(travel) = &effects.travel
        && (travel.zone <= 0
            || !travel.xyz.iter().all(|value| value.abs() <= 1_000_000.0)
            || tx.execute(
                "UPDATE characters SET zone_id=?2,x=?3,y=?4,z=?5,heading=?6 WHERE id=?1",
                params![
                    owner,
                    travel.zone,
                    travel.xyz[0],
                    travel.xyz[1],
                    travel.xyz[2],
                    travel.heading
                ],
            )? != 1)
    {
        return Ok(false);
    }
    Ok(true)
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

    /// Recheck the journal inside the write transaction. An earlier world snapshot
    /// may refer to a task the character has already finished or abandoned.
    pub fn restore_quest_items(&mut self, owner: i32, requests: &[QuestRecovery]) -> Result<bool> {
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
            if active && !restore_missing(&tx, owner, request.item, request.amount)? {
                return Ok(false);
            }
        }
        let changed = tx.total_changes() != before;
        tx.commit()?;
        Ok(changed)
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
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "UPDATE character_quests SET step=0,completed=1
             WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0",
            params![owner, quest, step],
        )? != 1
            || !apply_effects(&tx, owner, effects)?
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
        if updated != 1 || !apply_effects(&tx, owner, effects)? {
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
}

impl QuestEvent<'_> {
    fn transition(&mut self) -> Result<rusqlite::Savepoint<'_>> {
        let tx = match &mut self.transaction {
            Some(tx) => tx,
            slot @ None => slot.insert(Transaction::new_unchecked(
                &self.store.connection,
                TransactionBehavior::Immediate,
            )?),
        };
        tx.savepoint()
    }

    pub fn commit(self) -> Result<()> {
        if let Some(tx) = self.transaction {
            tx.commit()?;
        }
        Ok(())
    }

    /// Validate possession and credit the quest event in the same transaction.
    pub fn record_objectives_with_item(
        &mut self,
        owner: i32,
        quest: i32,
        step: i32,
        credits: &[(i32, i32)],
        transition: &QuestTransition,
        item: Option<(u32, Option<i64>)>,
    ) -> Result<Option<SavedQuest>> {
        let mut indices = HashSet::new();
        if !transition.valid(step)
            || credits.is_empty()
            || credits
                .iter()
                .any(|&(index, required)| index < 0 || required <= 0 || !indices.insert(index))
        {
            return Ok(None);
        }
        let tx = self.transition()?;
        if let Some((template, instance)) = item {
            let owned: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM inventory_items
                 WHERE character_id=?1 AND item_id=?2 AND container=?3 AND amount>0
                 AND (?4 IS NULL OR db_id=?4))",
                params![owner, template, Container::Inventory as u32, instance],
                |row| row.get(0),
            )?;
            if !owned {
                return Ok(None);
            }
        }
        let target: Option<i32> = tx
            .query_row(
                "SELECT target_count FROM character_quests
                 WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0",
                params![owner, quest, step],
                |row| row.get(0),
            )
            .optional()?;
        let Some(target) = target.filter(|&target| target > 0) else {
            return Ok(None);
        };
        let mut changed = 0;
        for &(index, required) in credits {
            changed += tx.execute(
                "INSERT INTO quest_objective_progress
                 (character_id,quest_id,task_id,objective_index,progress)
                 VALUES (?1,?2,?3,?4,1)
                 ON CONFLICT(character_id,quest_id,task_id,objective_index)
                 DO UPDATE SET progress=progress+1 WHERE progress<?5",
                params![owner, quest, step, index, required],
            )?;
        }
        if changed == 0 {
            return Ok(None);
        }
        let total: i32 = tx.query_row(
            "SELECT COALESCE(SUM(progress),0) FROM quest_objective_progress
             WHERE character_id=?1 AND quest_id=?2 AND task_id=?3",
            params![owner, quest, step],
            |row| row.get(0),
        )?;
        let advanced = total >= target;
        if advanced && !apply_effects(&tx, owner, &transition.effects)? {
            return Ok(None);
        }
        let (next, progress, goal) = if advanced && transition.next_step != 0 {
            (transition.next_step, 0, transition.next_target_count)
        } else if advanced {
            (0, total, target)
        } else {
            (step, total, target)
        };
        let completed = advanced && transition.complete;
        let mut updated = tx.query_row(
            "UPDATE character_quests SET step=?3,progress=?4,target_count=?5,completed=?6
             WHERE character_id=?1 AND quest_id=?2
             RETURNING quest_id,step,progress,target_count,completed",
            params![owner, quest, next, progress, goal, completed],
            read_quest,
        )?;
        if completed {
            stamp_completion(&tx, owner, quest)?;
        } else if next == 0 {
            remember_terminal_task(&tx, owner, quest, step)?;
            updated.terminal_task = Some(step);
        }
        tx.commit()?;
        Ok(Some(updated))
    }

    /// Advance a validated movie, travel, or other non-counter quest event.
    pub fn advance_quest(
        &mut self,
        owner: i32,
        quest: i32,
        step: i32,
        transition: &QuestTransition,
    ) -> Result<Option<SavedQuest>> {
        if !transition.valid(step) {
            return Ok(None);
        }
        let tx = self.transition()?;
        let goal = if transition.next_step == 0 {
            0
        } else {
            transition.next_target_count
        };
        let mut result = tx
            .query_row(
                "UPDATE character_quests SET step=?4,progress=0,target_count=?5,completed=?6
                 WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0
                 RETURNING quest_id,step,progress,target_count,completed",
                params![
                    owner,
                    quest,
                    step,
                    transition.next_step,
                    goal,
                    transition.complete
                ],
                read_quest,
            )
            .optional()?;
        if result.is_none() || !apply_effects(&tx, owner, &transition.effects)? {
            return Ok(None);
        }
        if transition.complete {
            stamp_completion(&tx, owner, quest)?;
        } else if transition.next_step == 0 {
            remember_terminal_task(&tx, owner, quest, step)?;
            if let Some(saved) = &mut result {
                saved.terminal_task = Some(step);
            }
        }
        tx.commit()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use tera_protocol::packets::C_CREATE_USER;

    fn start(id: i32, step: i32, target_count: i32) -> QuestStart {
        QuestStart {
            id,
            step,
            target_count,
        }
    }

    fn item(id: u32, amount: i32) -> QuestItemChange {
        QuestItemChange {
            item: id,
            amount,
            restore_missing: false,
        }
    }

    #[test]
    fn recovery_checks_active_step_owner_and_missing_quantity() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        db.create(
            "first",
            &C_CREATE_USER {
                Name: "Alice".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let recovery = [QuestRecovery {
            quest: 100,
            step: 1,
            item: 12,
            amount: 2,
        }];
        assert!(!db.restore_quest_items(1, &recovery).unwrap());
        db.accept_quest(1, start(100, 1, 1)).unwrap();
        assert!(!db.restore_quest_items(2, &recovery).unwrap());
        db.exchange(1, &[(12, 1)], 0).unwrap().unwrap();
        assert!(db.restore_quest_items(1, &recovery).unwrap());
        assert!(!db.restore_quest_items(1, &recovery).unwrap());
        assert_eq!(db.items(1, Container::Inventory).unwrap()[0].amount, 2);
        db.exchange(1, &[(12, -2)], 0).unwrap().unwrap();
        db.advance_quest(
            1,
            100,
            1,
            &QuestTransition {
                next_step: 2,
                next_target_count: 1,
                complete: false,
                effects: QuestEffects::default(),
            },
        )
        .unwrap()
        .unwrap();
        assert!(!db.restore_quest_items(1, &recovery).unwrap());
        assert!(db.items(1, Container::Inventory).unwrap().is_empty());
    }

    #[test]
    fn repeat_turn_in_restarts_progress_and_enforces_the_saved_limit() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        assert!(
            db.create(
                "first",
                &C_CREATE_USER {
                    Name: "Alice".into(),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        let restart = start(100, 1, 1);
        assert!(db.accept_quest(1, restart).unwrap());
        let effects = QuestEffects {
            items: vec![item(20, 1)],
            ..Default::default()
        };
        for last in [false, true] {
            assert!(
                !db.repeat_quest_at_step(1, 100, 0, &effects, restart, 2)
                    .unwrap()
            );
            let ready = db
                .record_objectives(1, 100, 1, &[(0, 1)], &QuestTransition::default())
                .unwrap()
                .unwrap();
            assert_eq!(ready.step, 0);
            assert!(
                db.repeat_quest_at_step(1, 100, 0, &effects, restart, 2)
                    .unwrap()
            );
            let saved = &db.quest_journal(1).unwrap()[0];
            assert_eq!((saved.step, saved.completed), (i32::from(!last), last));
        }
        assert!(
            !db.repeat_quest_at_step(1, 100, 0, &effects, restart, 2)
                .unwrap()
        );
    }

    #[test]
    fn progression_rewards_and_follow_ups_are_transactional() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        assert!(
            db.create(
                "first",
                &C_CREATE_USER {
                    Name: "Alice".into(),
                    ..Default::default()
                },
            )
            .unwrap()
        );
        assert!(db.accept_quest(1, start(100, 1, 2)).unwrap());
        assert!(!db.accept_quest(1, start(100, 1, 2)).unwrap());
        assert!(!db.accept_quest(2, start(100, 1, 2)).unwrap());
        let mut transition = QuestTransition {
            next_step: 2,
            next_target_count: 0,
            complete: false,
            effects: QuestEffects {
                items: vec![item(10, -1), item(20, 1)],
                ..Default::default()
            },
        };
        let progress = db
            .record_objectives(1, 100, 1, &[(0, 2)], &transition)
            .unwrap()
            .unwrap();
        assert_eq!((progress.step, progress.progress), (1, 1));
        assert!(
            db.record_objectives(2, 100, 1, &[(0, 2)], &transition)
                .unwrap()
                .is_none()
        );
        assert!(
            db.record_objectives(1, 100, 1, &[(0, 2)], &transition)
                .unwrap()
                .is_none()
        );
        let mut counts = [0];
        db.quest_objectives(1, 100, 1, &mut counts).unwrap();
        assert_eq!(counts, [1]);
        assert!(db.exchange(1, &[(10, 1)], 0).unwrap().is_some());
        let advanced = db
            .record_objectives(1, 100, 1, &[(0, 2)], &transition)
            .unwrap()
            .unwrap();
        assert_eq!((advanced.step, advanced.progress), (2, 0));
        assert!(
            db.record_objectives(1, 100, 1, &[(0, 2)], &transition)
                .unwrap()
                .is_none()
        );
        transition = QuestTransition::default();
        assert_eq!(
            db.advance_quest(1, 100, 2, &transition)
                .unwrap()
                .unwrap()
                .step,
            0
        );
        let mut effects = QuestEffects {
            items: vec![item(30, -1)],
            progression: Some(CharacterProgression {
                level: 2,
                exp: 500,
                hp: 3000,
                mp: 1000,
                money: 100500,
            }),
            ..Default::default()
        };
        assert!(
            !db.complete_quest(1, 100, &effects, &[start(101, 1, 1)])
                .unwrap()
        );
        assert_eq!(db.money(1).unwrap(), 100000);
        assert!(db.quest_completion_times(1).unwrap().is_empty());
        effects.items = vec![item(30, 2)];
        assert!(
            db.complete_quest(1, 100, &effects, &[start(101, 1, 1)])
                .unwrap()
        );
        assert!(!db.complete_quest(1, 100, &effects, &[]).unwrap());
        assert_eq!(db.money(1).unwrap(), 100500);
        let journal = db.quest_journal(1).unwrap();
        assert!(journal[0].completed);
        assert_eq!((journal[1].id, journal[1].step), (101, 1));
        assert_eq!(db.quest_completion_times(1).unwrap().len(), 1);
    }

    #[test]
    fn terminal_delivery_requires_every_item_and_the_current_step() {
        let mut db = Store::open(Path::new(":memory:")).unwrap();
        assert!(
            db.create(
                "first",
                &C_CREATE_USER {
                    Name: "Alice".into(),
                    ..Default::default()
                }
            )
            .unwrap()
        );
        assert!(db.accept_quest(1, start(100, 6, 3)).unwrap());
        assert!(db.exchange(1, &[(10, 2)], 0).unwrap().is_some());
        let effects = QuestEffects {
            items: vec![item(10, -2), item(20, -1), item(30, 1)],
            ..Default::default()
        };
        assert!(!db.complete_quest_at_step(1, 100, 6, &effects, &[]).unwrap());
        assert_eq!(db.quest_journal(1).unwrap()[0].step, 6);
        let items = db.items(1, crate::Container::Inventory).unwrap();
        assert_eq!(
            items
                .iter()
                .map(|item| (item.template, item.amount))
                .collect::<Vec<_>>(),
            [(10, 2)]
        );
        assert!(db.exchange(1, &[(20, 1)], 0).unwrap().is_some());
        assert!(!db.complete_quest_at_step(1, 100, 5, &effects, &[]).unwrap());
        assert!(db.complete_quest_at_step(1, 100, 6, &effects, &[]).unwrap());
        assert!(!db.complete_quest_at_step(1, 100, 6, &effects, &[]).unwrap());
        let items = db.items(1, crate::Container::Inventory).unwrap();
        assert_eq!(
            items
                .iter()
                .map(|item| (item.template, item.amount))
                .collect::<Vec<_>>(),
            [(30, 1)]
        );
        assert!(db.quest_journal(1).unwrap()[0].completed);
        assert_eq!(db.quest_completion_times(1).unwrap().len(), 1);
    }
}
