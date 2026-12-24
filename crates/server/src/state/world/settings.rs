// SPDX-License-Identifier: AGPL-3.0-only
//! Client settings and visited sections.

use super::*;

impl Visit {
    pub async fn load_settings(&self, account: String) -> io::Result<Vec<Vec<u8>>> {
        let character = &self.state.character;
        let id = character.Id;
        self.show_section();
        let current = VisitedSectionEntry {
            MapId: character.WorldId as u32,
            GuardId: character.GuardId as u32,
            SectionId: character.SectionId as u32,
        };
        with_database(self.db.clone(), move |db| {
            db.visit_section(id, &current).map_err(io::Error::other)?;
            let sections = db.visited_sections(id).map_err(io::Error::other)?;
            let mut replies = vec![S_VISITED_SECTION_LIST { Sections: sections }.encode()?];
            if let Some(data) = db
                .client_settings(SettingsOwner::Account(&account))
                .map_err(io::Error::other)?
                .filter(|data| !data.is_empty())
            {
                replies.push(S_LOAD_CLIENT_ACCOUNT_SETTING { Data: data }.encode()?);
            }
            let user_settings = db
                .client_settings(SettingsOwner::Character(id))
                .map_err(io::Error::other)?
                .unwrap_or_default();
            // Always send `S_LOAD_CLIENT_USER_SETTING` (even empty on first login): the client
            // waits for it before marking the shortcut bar ready and auto-placing learned skills.
            replies.push(
                S_LOAD_CLIENT_USER_SETTING {
                    Data: user_settings,
                }
                .encode()?,
            );
            Ok(replies)
        })
        .await
    }

    pub async fn save_settings(&self, packet: &[u8]) -> io::Result<()> {
        let id = self.state.character.Id;
        let req = C_SAVE_CLIENT_USER_SETTING::decode(packet)?;
        if req.Data.is_empty() {
            return Ok(());
        }
        with_database(self.db.clone(), move |db| {
            db.save_client_settings(SettingsOwner::Character(id), &req.Data)
                .map_err(io::Error::other)
        })
        .await
    }

    /// Lets friends see where the character is.
    fn show_section(&self) {
        let character = &self.state.character;
        let section = [character.WorldId, character.GuardId, character.SectionId];
        let mut online = self.online.lock();
        online.presence.entry(character.Id).or_default().section = section;
    }

    pub async fn visit_section(&mut self, packet: &[u8]) -> io::Result<Vec<u8>> {
        let req = C_VISIT_NEW_SECTION::decode(packet)?;
        let character = &mut self.state.character;
        let id = character.Id;
        character.WorldId = req.MapId as i32;
        character.GuardId = req.GuardId as i32;
        character.SectionId = req.SectionId as i32;
        self.show_section();
        with_database(self.db.clone(), move |db| {
            let section = VisitedSectionEntry {
                MapId: req.MapId,
                GuardId: req.GuardId,
                SectionId: req.SectionId,
            };
            let first = db.visit_section(id, &section).map_err(io::Error::other)?;
            S_VISIT_NEW_SECTION {
                IsFirstVisit: first,
                MapId: req.MapId,
                GuardId: req.GuardId,
                SectionId: req.SectionId,
            }
            .encode()
        })
        .await
    }
}
