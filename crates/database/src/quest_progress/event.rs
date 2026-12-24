// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

impl QuestEvent<'_> {
    /// Lets the event count as `amount` of what an objective asks for, instead of as one.
    pub fn counting(mut self, amount: i32) -> Self {
        self.amount = amount.max(1);
        self
    }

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
        let now = self.store.clock().now();
        let amount = self.amount;
        let tx = self.transition()?;
        if let Some((template, instance)) = item {
            let owned: bool = tx.query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM inventory_items
                     WHERE character_id=?1 AND item_id=?2 AND {IN_BAG} AND amount>0
                     AND (?3 IS NULL OR db_id=?3))"
                ),
                params![owner, template, instance],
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
                 VALUES (?1,?2,?3,?4,MIN(?6,?5))
                 ON CONFLICT(character_id,quest_id,task_id,objective_index)
                 DO UPDATE SET progress=MIN(progress+?6,?5) WHERE progress<?5",
                params![owner, quest, step, index, required, amount],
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
        if advanced && !apply_effects(&tx, owner, &transition.effects, now)? {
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
        let now = self.store.clock().now();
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
        if result.is_none() || !apply_effects(&tx, owner, &transition.effects, now)? {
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
