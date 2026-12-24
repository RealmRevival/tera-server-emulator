// SPDX-License-Identifier: AGPL-3.0-only

//! Direct state edits for GM commands. They skip gameplay validation on purpose but keep every
//! table consistent with what the regular quest and skill paths would have written.

use rusqlite::{Result, Transaction, TransactionBehavior, params};

use crate::{
    Store,
    quest_progress::{QuestEffects, apply_effects},
};

fn clear_quest_rows(tx: &Transaction<'_>, owner: i32, quest: i32) -> Result<usize> {
    let mut removed = 0;
    for table in [
        "quest_objective_progress",
        "quest_terminal_tasks",
        "quest_repeat_counts",
        "quest_completion_times",
        "character_hidden_quests",
        "character_abandoned_quests",
        "character_quests",
    ] {
        removed += tx.execute(
            &format!("DELETE FROM {table} WHERE character_id=?1 AND quest_id=?2"),
            params![owner, quest],
        )?;
    }
    Ok(removed)
}

impl Store {
    /// Puts `quest` at `step` with a fresh objective count, accepting it when absent and
    /// reopening it when completed.
    pub fn gm_set_quest_step(
        &mut self,
        owner: i32,
        quest: i32,
        step: i32,
        target_count: i32,
    ) -> Result<bool> {
        if quest <= 0 || step <= 0 || target_count < 0 {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for table in [
            "quest_objective_progress",
            "quest_terminal_tasks",
            "quest_completion_times",
        ] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE character_id=?1 AND quest_id=?2"),
                params![owner, quest],
            )?;
        }
        let updated = tx.execute(
            "INSERT INTO character_quests (character_id,quest_id,step,progress,target_count,completed)
             SELECT ?1,?2,?3,0,?4,0 WHERE EXISTS (SELECT 1 FROM characters WHERE id=?1)
             ON CONFLICT(character_id,quest_id)
             DO UPDATE SET step=excluded.step,progress=0,target_count=excluded.target_count,completed=0",
            params![owner, quest, step, target_count],
        )?;
        tx.commit()?;
        Ok(updated == 1)
    }

    /// Marks `quest` completed whatever its state and applies `effects` in the same transaction.
    pub fn gm_complete_quest(
        &mut self,
        owner: i32,
        quest: i32,
        effects: &QuestEffects,
    ) -> Result<bool> {
        if quest <= 0 {
            return Ok(false);
        }
        let now = self.clock().now();
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let updated = tx.execute(
            "INSERT INTO character_quests (character_id,quest_id,step,progress,target_count,completed)
             SELECT ?1,?2,0,0,0,1 WHERE EXISTS (SELECT 1 FROM characters WHERE id=?1)
             ON CONFLICT(character_id,quest_id) DO UPDATE SET step=0,progress=0,completed=1",
            params![owner, quest],
        )?;
        if updated != 1 || !apply_effects(&tx, owner, effects, now)? {
            return Ok(false);
        }
        tx.execute(
            "DELETE FROM quest_objective_progress WHERE character_id=?1 AND quest_id=?2",
            params![owner, quest],
        )?;
        tx.execute(
            "INSERT INTO quest_completion_times (character_id,quest_id,completion_time)
             VALUES (?1,?2,unixepoch())
             ON CONFLICT(character_id,quest_id) DO UPDATE SET completion_time=unixepoch()",
            params![owner, quest],
        )?;
        tx.execute(
            "DELETE FROM character_hidden_quests WHERE character_id=?1 AND quest_id=?2",
            params![owner, quest],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Forgets every trace of `quest`, so it can be offered again.
    pub fn gm_clear_quest(&mut self, owner: i32, quest: i32) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = clear_quest_rows(&tx, owner, quest)?;
        tx.commit()?;
        Ok(removed > 0)
    }

    /// Forgets every quest of the character.
    pub fn gm_clear_all_quests(&mut self, owner: i32) -> Result<usize> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let quests: Vec<i32> = {
            let mut statement =
                tx.prepare("SELECT quest_id FROM character_quests WHERE character_id=?1")?;
            statement
                .query_map([owner], |row| row.get(0))?
                .collect::<Result<_>>()?
        };
        for &quest in &quests {
            clear_quest_rows(&tx, owner, quest)?;
        }
        tx.commit()?;
        Ok(quests.len())
    }

    /// Saves the zone and position a teleport moved the character to.
    pub fn gm_forget_skill(&self, owner: i32, skill_id: u64) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM character_learned_skills WHERE character_id=?1 AND skill_id=?2",
            params![owner, skill_id as i64],
        )? > 0)
    }

    pub fn gm_forget_all_skills(&self, owner: i32) -> Result<usize> {
        self.connection.execute(
            "DELETE FROM character_learned_skills WHERE character_id=?1",
            [owner],
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::{QuestEffects, QuestStart, Store};

    fn store() -> (Store, i32) {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let id = store
            .create_with_id(
                "acct",
                &tera_protocol::packets::C_CREATE_USER {
                    Name: "Gamer".into(),
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap();
        (store, id)
    }

    #[test]
    fn sets_completes_and_clears_quests() {
        let (mut store, owner) = store();
        assert!(store.gm_set_quest_step(owner, 59901, 3, 1).unwrap());
        let row = store.quest_journal(owner).unwrap();
        assert_eq!(
            (row[0].id, row[0].step, row[0].completed),
            (59901, 3, false)
        );

        assert!(
            store
                .gm_complete_quest(owner, 59901, &QuestEffects::default())
                .unwrap()
        );
        assert!(store.quest_journal(owner).unwrap()[0].completed);
        // A completed quest can be reopened at any task.
        assert!(store.gm_set_quest_step(owner, 59901, 2, 1).unwrap());
        assert!(!store.quest_journal(owner).unwrap()[0].completed);

        assert!(store.gm_clear_quest(owner, 59901).unwrap());
        assert!(store.quest_journal(owner).unwrap().is_empty());
        assert!(!store.gm_clear_quest(owner, 59901).unwrap());

        for id in [1, 2] {
            store
                .accept_quest(
                    owner,
                    QuestStart {
                        id,
                        step: 1,
                        target_count: 1,
                    },
                )
                .unwrap();
        }
        assert_eq!(store.gm_clear_all_quests(owner).unwrap(), 2);
    }

    #[test]
    fn forgets_skills() {
        let (store, owner) = store();
        store.learn_skill(owner, 10100).unwrap();
        store.learn_skill(owner, 10200).unwrap();
        assert!(store.gm_forget_skill(owner, 10100).unwrap());
        assert!(!store.gm_forget_skill(owner, 10100).unwrap());
        assert_eq!(store.gm_forget_all_skills(owner).unwrap(), 1);
    }
}
