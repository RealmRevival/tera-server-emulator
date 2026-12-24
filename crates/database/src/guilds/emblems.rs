// SPDX-License-Identifier: AGPL-3.0-only
//! The emblems of guilds. Clients keep a picture under its name for as long as they run, so
//! every new picture gets a new name.

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use super::{GuildAnswer, GuildRefusal, led_guild};
use crate::Store;

/// The time between two emblems of a guild (an emulator choice).
const EMBLEM_PAUSE_SECONDS: i64 = 600;
/// The client takes pictures with this name for guild emblems.
const NAME: &str = "guildlogo_";

/// The number of the picture `guild` has now, the time of its upload: no two pictures of a guild
/// have the same one.
fn emblem_number(db: &Connection, guild: i32) -> Result<Option<i64>> {
    db.prepare_cached(
        "SELECT uploaded FROM guild_emblems WHERE guild_id = ?1 AND picture IS NOT NULL",
    )?
    .query_row([guild], |row| row.get(0))
    .optional()
}

/// The name of the guild's emblem, empty without one.
pub(super) fn emblem_name(db: &Connection, guild: i32) -> Result<String> {
    let number = emblem_number(db, guild)?;
    Ok(number.map_or_else(String::new, |number| format!("{NAME}{guild}_{number}")))
}

/// Takes the emblem of `guild` away; `false` when it had none. The time of the upload stays, and
/// with it the wait for the next one.
fn remove(db: &Connection, guild: i32) -> Result<bool> {
    let removed = db.execute(
        "UPDATE guild_emblems SET picture = NULL WHERE guild_id = ?1 AND picture IS NOT NULL",
        [guild],
    )?;
    Ok(removed != 0)
}

impl Store {
    /// Gives the guild `leader` leads a new emblem. Returns the guild.
    pub fn set_guild_emblem(
        &mut self,
        leader: i32,
        picture: &[u8],
        now: i64,
    ) -> Result<GuildAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildRefusal::NoAuthority));
        };
        let changed = tx.execute(
            "INSERT INTO guild_emblems(guild_id, picture, uploaded) VALUES (?1, ?2, ?3)
             ON CONFLICT DO UPDATE SET picture = excluded.picture, uploaded = excluded.uploaded
                 WHERE uploaded <= ?4",
            params![guild, picture, now, now - EMBLEM_PAUSE_SECONDS],
        )?;
        if changed == 0 {
            return Ok(Err(GuildRefusal::TooSoon(now)));
        }
        tx.commit()?;
        Ok(Ok(guild))
    }

    /// Takes the emblem of the guild `leader` leads away. Returns the guild, or `None` when it
    /// had no emblem.
    pub fn remove_own_guild_emblem(&mut self, leader: i32) -> Result<GuildAnswer<Option<i32>>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildRefusal::NoAuthority));
        };
        let removed = remove(&tx, guild)?;
        tx.commit()?;
        Ok(Ok(removed.then_some(guild)))
    }

    /// Takes the emblem of `guild` away; `false` when it had none.
    pub fn remove_guild_emblem(&mut self, guild: i32) -> Result<bool> {
        remove(&self.connection, guild)
    }

    /// The picture called `name`, if it is the emblem some guild has now.
    pub fn guild_emblem(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let numbers = name
            .strip_prefix(NAME)
            .and_then(|rest| rest.split_once('_'));
        let Some((Ok(guild), Ok(number))) =
            numbers.map(|(guild, number)| (guild.parse::<i32>(), number.parse::<i64>()))
        else {
            return Ok(None);
        };
        self.connection
            .prepare_cached(
                "SELECT picture FROM guild_emblems
                 WHERE guild_id = ?1 AND uploaded = ?2 AND picture IS NOT NULL",
            )?
            .query_row(params![guild, number], |row| row.get(0))
            .optional()
    }

    /// The number the character list gives the client for the emblem of `character`'s guild; 0
    /// without one. The client asks for each number once in its run.
    pub fn lobby_emblem(&self, character: i32) -> Result<i32> {
        let Some(guild) = self.guild_of(character)? else {
            return Ok(0);
        };
        let number = emblem_number(&self.connection, guild)?;
        Ok(number
            .and_then(|number| i32::try_from(number).ok())
            .unwrap_or(0))
    }

    /// The picture for the entry of `character` in the list of `account`, while its emblem still
    /// has this number.
    pub fn lobby_emblem_picture(
        &self,
        account: &str,
        character: i32,
        number: i32,
    ) -> Result<Option<Vec<u8>>> {
        self.connection
            .prepare_cached(
                "SELECT e.picture FROM characters c
                 JOIN guild_members m ON m.character_id = c.id
                 JOIN guild_emblems e ON e.guild_id = m.guild_id
                 WHERE c.id = ?1 AND c.account_name = ?2 AND e.uploaded = ?3
                   AND e.picture IS NOT NULL",
            )?
            .query_row(params![character, account, number], |row| row.get(0))
            .optional()
    }
}

#[cfg(test)]
mod tests {
    use super::super::GuildSearch;
    use super::super::tests::{NOW, founded, store};
    use super::*;

    #[test]
    fn every_emblem_has_a_name_of_its_own_and_the_leader_alone_changes_it() {
        let mut db = store();
        let guild = founded(&mut db);
        let shown = |db: &Store| {
            let name = db.guild(guild).unwrap().unwrap().emblem;
            // The same name wherever a client meets the guild.
            assert_eq!(db.guild_tag(2).unwrap().unwrap().emblem, name);
            let found = db.search_guilds(0, &GuildSearch::default(), 1, 6).unwrap();
            assert_eq!(found.guilds[0].emblem, name);
            name
        };
        assert_eq!(shown(&db), "");
        for stranger in [2, 3] {
            let set = db.set_guild_emblem(stranger, b"x", NOW).unwrap();
            assert_eq!(set, Err(GuildRefusal::NoAuthority));
            let removed = db.remove_own_guild_emblem(stranger).unwrap();
            assert_eq!(removed, Err(GuildRefusal::NoAuthority));
        }
        assert_eq!(db.set_guild_emblem(1, b"first", NOW).unwrap(), Ok(guild));
        let first = shown(&db);
        assert_eq!(first, format!("guildlogo_{guild}_{NOW}"));
        assert_eq!(db.guild_emblem(&first).unwrap().unwrap(), b"first");

        let soon = NOW + EMBLEM_PAUSE_SECONDS - 1;
        let again = db.set_guild_emblem(1, b"second", soon).unwrap();
        assert!(matches!(again, Err(GuildRefusal::TooSoon(_))));
        // Taking it away shortens no wait and frees no name.
        assert_eq!(db.remove_own_guild_emblem(1).unwrap(), Ok(Some(guild)));
        assert_eq!(db.remove_own_guild_emblem(1).unwrap(), Ok(None));
        assert_eq!(shown(&db), "");
        assert_eq!(db.guild_emblem(&first).unwrap(), None);
        assert!(!db.remove_guild_emblem(guild).unwrap());
        let again = db.set_guild_emblem(1, b"second", soon).unwrap();
        assert!(matches!(again, Err(GuildRefusal::TooSoon(_))));
        let later = NOW + EMBLEM_PAUSE_SECONDS;
        assert_eq!(db.set_guild_emblem(1, b"second", later).unwrap(), Ok(guild));
        let second = shown(&db);
        assert_eq!(second, format!("guildlogo_{guild}_{later}"));
        assert_eq!(db.guild_emblem(&first).unwrap(), None);
        for unknown in [
            "",
            "guildlogo_",
            "guildlogo_1",
            "guildlogo_x_2",
            "guildflag_1_2",
        ] {
            assert_eq!(db.guild_emblem(unknown).unwrap(), None, "{unknown}");
        }
        // The character list has a number of its own, and only the account's own characters.
        let number = db.lobby_emblem(2).unwrap();
        assert_eq!((number, db.lobby_emblem(3).unwrap()), (later as i32, 0));
        let listed = |account: &str, character, number| {
            let picture = db.lobby_emblem_picture(account, character, number);
            picture.unwrap().is_some()
        };
        assert!(listed("b", 2, number));
        assert!(!listed("a", 2, number) && !listed("b", 2, NOW as i32) && !listed("c", 3, number));
        db.disband_guild(1).unwrap().unwrap();
        assert_eq!(db.guild_emblem(&second).unwrap(), None);
    }
}
