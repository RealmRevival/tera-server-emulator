// SPDX-License-Identifier: AGPL-3.0-only

use rusqlite::{OptionalExtension, Result, params};

use crate::Store;

pub struct Contact {
    pub id: u32,
    pub name: String,
}

impl Store {
    /// The players `owner` blocks.
    pub fn blocked_users(&self, owner: i32) -> Result<Vec<Contact>> {
        self.connection
            .prepare_cached(
                "SELECT id, blocked_name FROM character_blocked_users
                 WHERE character_id = ?1 ORDER BY id",
            )?
            .query_map([owner], |row| {
                Ok(Contact {
                    id: row.get(0)?,
                    name: row.get(1)?,
                })
            })?
            .collect()
    }

    pub fn unblock_user(&self, owner: i32, id: u32) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM character_blocked_users WHERE character_id = ?1 AND id = ?2",
            params![owner, id],
        )? != 0)
    }

    /// The friend groups of `owner`: id and name.
    pub fn friend_groups(&self, owner: i32) -> Result<Vec<(u32, String)>> {
        self.connection
            .prepare_cached(
                "SELECT id, name FROM character_friend_groups WHERE character_id = ?1 ORDER BY id",
            )?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Which group each grouped friend is in: friend id and group id.
    pub fn friend_group_members(&self, owner: i32) -> Result<Vec<(u32, u32)>> {
        self.connection
            .prepare_cached(
                "SELECT friend_id, group_id FROM character_friend_group_members
                 WHERE character_id = ?1",
            )?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Creates a friend group holding `friends`; `None` when `owner` has `most` groups.
    pub fn add_friend_group(
        &mut self,
        owner: i32,
        name: &str,
        friends: &[u32],
        most: u32,
    ) -> Result<Option<u32>> {
        let transaction = self.connection.transaction()?;
        let (count, id): (u32, u32) = transaction.query_row(
            "SELECT COUNT(*), COALESCE(MAX(id), 0) + 1 FROM character_friend_groups
             WHERE character_id = ?1",
            [owner],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if count >= most {
            return Ok(None);
        }
        transaction.execute(
            "INSERT INTO character_friend_groups(character_id, id, name) VALUES (?1, ?2, ?3)",
            params![owner, id, name],
        )?;
        for &friend in friends {
            move_friend(&transaction, owner, friend, id)?;
        }
        transaction.commit()?;
        Ok(Some(id))
    }

    /// Renames a friend group and moves friends (friend id and group id; 0 leaves groups).
    pub fn edit_friend_group(
        &mut self,
        owner: i32,
        id: u32,
        name: &str,
        moves: &[(u32, u32)],
    ) -> Result<()> {
        let transaction = self.connection.transaction()?;
        if !name.is_empty() {
            transaction.execute(
                "UPDATE character_friend_groups SET name = ?3 WHERE character_id = ?1 AND id = ?2",
                params![owner, id, name],
            )?;
        }
        for &(friend, group) in moves {
            move_friend(&transaction, owner, friend, group)?;
        }
        transaction.commit()
    }

    /// Deletes a friend group; its friends stay, without a group.
    pub fn delete_friend_group(&self, owner: i32, id: u32) -> Result<bool> {
        Ok(self.connection.execute(
            "DELETE FROM character_friend_groups WHERE character_id = ?1 AND id = ?2",
            params![owner, id],
        )? != 0)
    }

    /// The text a character shows its friends.
    pub fn description(&self, owner: i32) -> Result<String> {
        Ok(self
            .connection
            .query_row(
                "SELECT text FROM character_descriptions WHERE character_id = ?1",
                [owner],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    pub fn set_description(&self, owner: i32, text: &str) -> Result<()> {
        self.connection.execute(
            "INSERT INTO character_descriptions(character_id, text) VALUES (?1, ?2)
             ON CONFLICT(character_id) DO UPDATE SET text = excluded.text",
            params![owner, text],
        )?;
        Ok(())
    }

    pub fn blocks(&self, owner: i32, sender: &str) -> Result<bool> {
        self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM character_blocked_users
                           WHERE character_id = ?1 AND blocked_name = ?2)",
            params![owner, sender.trim()],
            |row| row.get(0),
        )
    }
}

/// Puts a friend of `owner` in one of their groups, or in none (`group` 0).
fn move_friend(
    transaction: &rusqlite::Transaction<'_>,
    owner: i32,
    friend: u32,
    group: u32,
) -> Result<()> {
    transaction.execute(
        "DELETE FROM character_friend_group_members WHERE friend_id = ?1 AND character_id = ?2",
        params![friend, owner],
    )?;
    transaction.execute(
        "INSERT INTO character_friend_group_members(friend_id, character_id, group_id)
         SELECT f.id, g.character_id, g.id FROM character_friends f
         JOIN character_friend_groups g ON g.character_id = f.character_id
         WHERE f.id = ?1 AND f.character_id = ?2 AND g.id = ?3",
        params![friend, owner, group],
    )?;
    Ok(())
}
