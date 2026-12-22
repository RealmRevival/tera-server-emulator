// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormalities a character carries over a logout.

use crate::Store;
use rusqlite::{Result, params};

/// An abnormality as it was when its character left the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedAbnormality {
    pub id: u32,
    pub remaining_ms: i64,
    pub stacks: u32,
}

impl Store {
    /// Replaces what character `id` carried at its last logout.
    pub fn save_abnormalities(
        &mut self,
        id: i32,
        abnormalities: &[SavedAbnormality],
    ) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "DELETE FROM character_abnormalities WHERE character_id = ?1",
            [id],
        )?;
        for saved in abnormalities {
            tx.execute(
                "INSERT INTO character_abnormalities
                     (character_id, abnormality_id, remaining_ms, stacks, saved_at)
                 VALUES (?1, ?2, ?3, ?4, unixepoch())",
                params![id, saved.id, saved.remaining_ms, saved.stacks],
            )?;
        }
        tx.commit()
    }

    /// What character `id` carried at its last logout, each with the milliseconds since then.
    pub fn abnormalities(&self, id: i32) -> Result<Vec<(SavedAbnormality, i64)>> {
        self.connection
            .prepare_cached(
                "SELECT abnormality_id, remaining_ms, stacks, MAX(unixepoch() - saved_at, 0) * 1000
                 FROM character_abnormalities WHERE character_id = ?1 ORDER BY abnormality_id",
            )?
            .query_map([id], |row| {
                Ok((
                    SavedAbnormality {
                        id: row.get(0)?,
                        remaining_ms: row.get(1)?,
                        stacks: row.get(2)?,
                    },
                    row.get(3)?,
                ))
            })?
            .collect()
    }
}
