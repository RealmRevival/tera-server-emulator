// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::{HashMap, HashSet};

use rusqlite::{Result, TransactionBehavior, params};

use crate::{QuestStart, Store};

pub struct SavedQuest {
    pub id: i32,
    pub step: i32,
    pub progress: i32,
    pub target_count: i32,
    pub completed: bool,
    pub terminal_task: Option<i32>,
}

/// When a quest was given up: at which level and on which day, as the caller counts days.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GivenUp {
    pub level: i32,
    pub day: i64,
}

impl Store {
    /// The quests the character gave up.
    pub fn abandoned_quests(&self, owner: i32) -> Result<HashMap<i32, GivenUp>> {
        let mut query = self.connection.prepare_cached(
            "SELECT quest_id, level, day FROM character_abandoned_quests WHERE character_id=?1",
        )?;
        query
            .query_map([owner], |row| {
                let given_up = GivenUp {
                    level: row.get(1)?,
                    day: row.get(2)?,
                };
                Ok((row.get(0)?, given_up))
            })?
            .collect()
    }

    pub fn hidden_tracked_quests(&self, owner: i32) -> Result<HashSet<i32>> {
        let mut query = self.connection.prepare_cached(
            "SELECT h.quest_id FROM character_hidden_quests h
             JOIN character_quests q ON q.character_id = h.character_id
                 AND q.quest_id = h.quest_id
             WHERE h.character_id=?1 AND q.completed=0",
        )?;
        query.query_map([owner], |row| row.get(0))?.collect()
    }

    pub fn set_quest_tracker_visibility(
        &mut self,
        owner: i32,
        quests: &[i32],
        show: bool,
    ) -> Result<Vec<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut changed = Vec::new();
        for &quest in quests {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM character_quests
                 WHERE character_id=?1 AND quest_id=?2 AND completed=0)",
                params![owner, quest],
                |row| row.get(0),
            )?;
            if !exists || changed.contains(&quest) {
                continue;
            }
            if show {
                tx.execute(
                    "DELETE FROM character_hidden_quests
                     WHERE character_id=?1 AND quest_id=?2",
                    params![owner, quest],
                )?;
            } else {
                tx.execute(
                    "INSERT OR IGNORE INTO character_hidden_quests (character_id, quest_id)
                     VALUES (?1, ?2)",
                    params![owner, quest],
                )?;
            }
            changed.push(quest);
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn quest_journal(&self, owner: i32) -> Result<Vec<SavedQuest>> {
        let mut query = self.connection.prepare_cached(
            "SELECT q.quest_id, q.step, q.progress, q.target_count, q.completed, t.task_id
             FROM character_quests q LEFT JOIN quest_terminal_tasks t
               ON t.character_id=q.character_id AND t.quest_id=q.quest_id AND q.step=0
             WHERE q.character_id=?1 ORDER BY q.quest_id",
        )?;
        query
            .query_map([owner], |row| {
                Ok(SavedQuest {
                    id: row.get(0)?,
                    step: row.get(1)?,
                    progress: row.get(2)?,
                    target_count: row.get(3)?,
                    completed: row.get(4)?,
                    terminal_task: row.get(5)?,
                })
            })?
            .collect()
    }

    pub fn quest_objectives(
        &self,
        owner: i32,
        quest: i32,
        step: i32,
        counts: &mut [i32],
    ) -> Result<()> {
        let mut query = self.connection.prepare_cached(
            "SELECT objective_index, progress FROM quest_objective_progress
             WHERE character_id=?1 AND quest_id=?2 AND task_id=?3",
        )?;
        let mut rows = query.query(params![owner, quest, step])?;
        while let Some(row) = rows.next()? {
            if let Some(count) = counts.get_mut(row.get::<_, i32>(0)? as usize) {
                *count = row.get(1)?;
            }
        }
        Ok(())
    }

    /// Clears the progress of an active task. False when the quest has moved on.
    pub fn restart_quest_task(&mut self, owner: i32, quest: i32, step: i32) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let restarted = tx.execute(
            "UPDATE character_quests SET progress=0
             WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0",
            params![owner, quest, step],
        )? != 0;
        if restarted {
            tx.execute(
                "DELETE FROM quest_objective_progress
                 WHERE character_id=?1 AND quest_id=?2 AND task_id=?3",
                params![owner, quest, step],
            )?;
        }
        tx.commit()?;
        Ok(restarted)
    }

    /// Sends an active quest from the task `from` back to `start`, whose progress begins anew.
    /// False when the quest has moved on.
    pub fn send_quest_back(&mut self, owner: i32, from: i32, start: QuestStart) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sent = tx.execute(
            "UPDATE character_quests SET step=?4, progress=0, target_count=?5
             WHERE character_id=?1 AND quest_id=?2 AND step=?3 AND completed=0",
            params![owner, start.id, from, start.step, start.target_count],
        )? != 0;
        if sent {
            tx.execute(
                "DELETE FROM quest_objective_progress WHERE character_id=?1 AND quest_id=?2",
                params![owner, start.id],
            )?;
        }
        tx.commit()?;
        Ok(sent)
    }

    /// Whether the character got `item` from `quest` as a present, which comes once.
    pub fn has_quest_gift(&self, owner: i32, quest: i32, item: u32) -> Result<bool> {
        self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM quest_gifts WHERE owner=?1 AND quest_id=?2 AND item_id=?3)",
            params![owner, quest, item],
            |row| row.get(0),
        )
    }

    /// Takes running quests out of the journal and remembers `when` that was. Returns those that
    /// were there.
    pub fn abandon_quests(
        &mut self,
        owner: i32,
        quests: &[i32],
        when: GivenUp,
    ) -> Result<Vec<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut abandoned = Vec::new();
        for &quest in quests {
            if tx.execute(
                "DELETE FROM character_quests WHERE character_id=?1 AND quest_id=?2 AND completed=0",
                params![owner, quest],
            )? != 0 {
                tx.execute(
                    "DELETE FROM quest_objective_progress WHERE character_id=?1 AND quest_id=?2",
                    params![owner, quest],
                )?;
                tx.execute(
                    "DELETE FROM character_hidden_quests WHERE character_id=?1 AND quest_id=?2",
                    params![owner, quest],
                )?;
                tx.execute(
                    "INSERT OR REPLACE INTO character_abandoned_quests
                     (character_id, quest_id, level, day) VALUES (?1, ?2, ?3, ?4)",
                    params![owner, quest, when.level, when.day],
                )?;
                abandoned.push(quest);
            }
        }
        tx.commit()?;
        Ok(abandoned)
    }

    pub fn learned_skills(&self, owner: i32) -> Result<Vec<u64>> {
        let mut query = self.connection.prepare_cached(
            "SELECT skill_id FROM character_learned_skills WHERE character_id=?1 ORDER BY skill_id",
        )?;
        query.query_map([owner], |row| row.get(0))?.collect()
    }

    pub fn learn_skill(&self, owner: i32, skill_id: u64) -> Result<bool> {
        let inserted = self.connection.execute(
            "INSERT OR IGNORE INTO character_learned_skills (character_id, skill_id) VALUES (?1, ?2)",
            params![owner, skill_id as i64],
        )?;
        Ok(inserted > 0)
    }

    pub fn learn_skill_with_cost(&mut self, owner: i32, skill_id: u64, cost: i64) -> Result<bool> {
        let tx = self.connection.transaction()?;
        let already: i64 = tx.query_row(
            "SELECT COUNT(*) FROM character_learned_skills WHERE character_id=?1 AND skill_id=?2",
            params![owner, skill_id as i64],
            |row| row.get(0),
        )?;
        if already > 0 {
            return Ok(false);
        }
        if cost > 0 {
            let deducted = tx.execute(
                "UPDATE characters SET money = money - ?1 WHERE id = ?2 AND money >= ?1",
                params![cost, owner],
            )?;
            if deducted == 0 {
                return Ok(false);
            }
        }
        tx.execute(
            "INSERT INTO character_learned_skills (character_id, skill_id) VALUES (?1, ?2)",
            params![owner, skill_id as i64],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quest_counts_as_given_up_until_it_is_taken_again_or_the_character_goes() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let request = tera_protocol::packets::C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(store.create("first", &request).unwrap());
        let owner = store.list("first").unwrap()[0].Id;
        let start = QuestStart {
            id: 7,
            step: 1,
            target_count: 1,
        };
        let when = GivenUp { level: 5, day: 9 };
        assert!(store.accept_quest(owner, start).unwrap());
        // Only what was in the journal counts.
        let gone = store.abandon_quests(owner, &[7, 8], when).unwrap();
        assert_eq!(gone, [7]);
        assert_eq!(store.abandoned_quests(owner).unwrap(), [(7, when)].into());
        assert!(store.accept_quest(owner, start).unwrap());
        assert!(store.abandoned_quests(owner).unwrap().is_empty());
        store.abandon_quests(owner, &[7], when).unwrap();
        assert!(store.delete("first", owner).unwrap());
        assert!(store.abandoned_quests(owner).unwrap().is_empty());
    }
}
