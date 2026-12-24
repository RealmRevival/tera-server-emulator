// SPDX-License-Identifier: AGPL-3.0-only
use crate::Store;
use rusqlite::{OptionalExtension, Result, params};
use tera_protocol::packets::VisitedSectionEntry;

pub enum SettingsOwner<'a> {
    Account(&'a str),
    Character(i32),
}

impl Store {
    pub fn client_settings(&self, owner: SettingsOwner<'_>) -> Result<Option<Vec<u8>>> {
        let value = match owner {
            SettingsOwner::Account(name) => self.connection.query_row(
                "SELECT settings_blob FROM account_client_settings WHERE account_name=?1",
                [name],
                |row| row.get(0),
            ),
            SettingsOwner::Character(id) => self.connection.query_row(
                "SELECT settings_blob FROM character_client_settings WHERE character_id=?1",
                [id],
                |row| row.get(0),
            ),
        };
        value.optional()
    }

    pub fn save_client_settings(&self, owner: SettingsOwner<'_>, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        match owner {
            SettingsOwner::Account(name) => self.connection.execute(
                "INSERT INTO account_client_settings(account_name,settings_blob) VALUES (?1,?2)
                 ON CONFLICT(account_name) DO UPDATE SET settings_blob=excluded.settings_blob",
                params![name, data],
            )?,
            SettingsOwner::Character(id) => self.connection.execute(
                "INSERT INTO character_client_settings(character_id,settings_blob) VALUES (?1,?2)
                 ON CONFLICT(character_id) DO UPDATE SET settings_blob=excluded.settings_blob",
                params![id, data],
            )?,
        };
        Ok(())
    }

    /// One of the settings that the client keeps on the server, as the answer to it.
    pub fn client_option(&self, owner: &SettingsOwner<'_>, kind: u32) -> Result<Option<Vec<u8>>> {
        let value = match owner {
            SettingsOwner::Account(name) => self.connection.query_row(
                "SELECT data FROM account_client_options WHERE account_name=?1 AND kind=?2",
                params![name, kind],
                |row| row.get(0),
            ),
            SettingsOwner::Character(id) => self.connection.query_row(
                "SELECT data FROM character_client_options WHERE character_id=?1 AND kind=?2",
                params![id, kind],
                |row| row.get(0),
            ),
        };
        value.optional()
    }

    /// Nothing is stored for a character that has just been deleted.
    pub fn save_client_option(
        &self,
        owner: &SettingsOwner<'_>,
        kind: u32,
        data: &[u8],
    ) -> Result<()> {
        match owner {
            SettingsOwner::Account(name) => self.connection.execute(
                "INSERT INTO account_client_options(account_name,kind,data) VALUES (?1,?2,?3)
                 ON CONFLICT(account_name,kind) DO UPDATE SET data=excluded.data",
                params![name, kind, data],
            )?,
            SettingsOwner::Character(id) => self.connection.execute(
                "INSERT INTO character_client_options(character_id,kind,data)
                 SELECT ?1,?2,?3 WHERE EXISTS (SELECT 1 FROM characters WHERE id=?1)
                 ON CONFLICT(character_id,kind) DO UPDATE SET data=excluded.data",
                params![id, kind, data],
            )?,
        };
        Ok(())
    }

    /// Stops showing tutorial tip `tip` to character `id`.
    pub fn hide_tip(&self, id: i32, tip: u32) -> Result<()> {
        self.connection.execute(
            "INSERT INTO character_hidden_tips(character_id,tip_id) VALUES (?1,?2)
             ON CONFLICT(character_id,tip_id) DO NOTHING",
            params![id, tip],
        )?;
        Ok(())
    }

    pub fn tip_hidden(&self, id: i32, tip: u32) -> Result<bool> {
        self.connection
            .query_row(
                "SELECT 1 FROM character_hidden_tips WHERE character_id=?1 AND tip_id=?2",
                params![id, tip],
                |_| Ok(()),
            )
            .optional()
            .map(|row| row.is_some())
    }

    /// Records the section a character is in now; `true` on its first visit.
    pub fn visit_section(&self, id: i32, section: &VisitedSectionEntry) -> Result<bool> {
        self.connection.execute(
            "UPDATE characters SET world_id=?2, guard_id=?3, section_id=?4 WHERE id=?1",
            params![
                id,
                section.MapId as i32,
                section.GuardId as i32,
                section.SectionId as i32
            ],
        )?;
        let changed = self.connection.execute(
            "INSERT INTO character_visited_sections(character_id,map_id,guard_id,section_id)
             VALUES (?1,?2,?3,?4) ON CONFLICT(character_id,map_id,guard_id,section_id) DO NOTHING",
            params![id, section.MapId, section.GuardId, section.SectionId],
        )?;
        Ok(changed != 0)
    }

    pub fn visited_sections(&self, id: i32) -> Result<Vec<VisitedSectionEntry>> {
        let mut stmt = self.connection.prepare(
            "SELECT map_id,guard_id,section_id FROM character_visited_sections
             WHERE character_id=?1 ORDER BY map_id,guard_id,section_id",
        )?;
        stmt.query_map([id], |row| {
            Ok(VisitedSectionEntry {
                MapId: row.get(0)?,
                GuardId: row.get(1)?,
                SectionId: row.get(2)?,
            })
        })?
        .collect()
    }
}
