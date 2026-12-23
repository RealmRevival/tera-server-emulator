// SPDX-License-Identifier: AGPL-3.0-only
//! Abnormalities and cooldowns a character carries over a logout.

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

    /// Replaces the passivities of character `id` that rest, each with the milliseconds left.
    pub fn save_passivity_cooldowns(&mut self, id: i32, resting: &[(i32, i64)]) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "DELETE FROM character_passivity_cooldowns WHERE character_id = ?1",
            [id],
        )?;
        for (passivity, remaining_ms) in resting {
            tx.execute(
                "INSERT INTO character_passivity_cooldowns VALUES (?1, ?2, ?3)",
                params![id, passivity, remaining_ms],
            )?;
        }
        tx.commit()
    }

    /// The passivities that rested when character `id` left the game. That time stands still
    /// while it is away.
    pub fn passivity_cooldowns(&self, id: i32) -> Result<Vec<(i32, i64)>> {
        self.connection
            .prepare_cached(
                "SELECT passivity_id, remaining_ms FROM character_passivity_cooldowns
                 WHERE character_id = ?1 ORDER BY passivity_id",
            )?
            .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Replaces the cooldowns of character `id`: each skill with the milliseconds left, once for
    /// every charge it used.
    pub fn save_skill_cooldowns(&mut self, id: i32, cooldowns: &[(u32, i64)]) -> Result<()> {
        let tx = self.connection.transaction()?;
        tx.execute(
            "DELETE FROM character_skill_cooldowns WHERE character_id = ?1",
            [id],
        )?;
        for (charge, (skill, remaining_ms)) in cooldowns.iter().enumerate() {
            tx.execute(
                "INSERT INTO character_skill_cooldowns VALUES (?1, ?2, ?3, ?4, unixepoch())",
                params![id, skill, charge as i64, remaining_ms],
            )?;
        }
        tx.commit()
    }

    /// The cooldowns that still run for character `id`, the shortest first. Their time went on
    /// while it was away (an emulator choice).
    pub fn skill_cooldowns(&self, id: i32) -> Result<Vec<(u32, i64)>> {
        self.connection
            .prepare_cached(
                "SELECT skill_id, remaining_ms - MAX(unixepoch() - saved_at, 0) * 1000 AS left
                 FROM character_skill_cooldowns WHERE character_id = ?1 AND left > 0
                 ORDER BY left, skill_id",
            )?
            .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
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
