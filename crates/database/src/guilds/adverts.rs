// SPDX-License-Identifier: AGPL-3.0-only
//! What the two sides of the guild finder say about themselves: the text and conditions of a
//! guild, and the adverts of players who look for one.

use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

use super::{
    AUTHORITY_INVITE, GuildAnswer, GuildEvent, GuildRefusal, INVITATION_SECONDS, Recruiting,
    led_guild, log, not_blocked, note, open_invitation, seat,
};
use crate::Store;

/// How long an advert is shown (an emulator choice).
const ADVERT_SECONDS: i64 = 14 * 86_400;
/// How long a player waits before the next advert (an emulator choice).
const ADVERT_PAUSE_SECONDS: i64 = 600;
/// The time between two changes of what a guild says (an emulator choice).
const RECRUITING_PAUSE_SECONDS: i64 = 10;

/// What a player looks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wish {
    pub message: String,
    /// 0 for any, otherwise one more than the size of [`super::GuildSearch`].
    pub size: i32,
    /// Bits as in [`Recruiting::play_style`].
    pub play_style: i32,
}

/// A player who looks for a guild.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Advert {
    pub character: i32,
    pub name: String,
    pub level: i32,
    pub class: i32,
    pub wish: Wish,
    pub registered: i64,
    /// Whether the guild of the reader has invited the player already.
    pub invited: bool,
}

/// A page of the adverts, the newest first, and what its reader may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Adverts {
    pub shown: Vec<Advert>,
    pub page: i32,
    pub pages: i32,
    pub may_invite: bool,
    pub in_guild: bool,
    /// Seconds until the reader can register an advert again.
    pub pause: i64,
}

impl Store {
    /// Changes the text and conditions of the guild `leader` leads. Returns the guild.
    pub fn set_recruiting(
        &mut self,
        leader: i32,
        recruiting: &Recruiting,
        now: i64,
    ) -> Result<GuildAnswer<i32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(guild) = led_guild(&tx, leader)? else {
            return Ok(Err(GuildRefusal::NoAuthority));
        };
        let changed = tx.execute(
            "INSERT INTO guild_recruiting
                 (guild_id, introduction, play_style, min_level, max_level, join_method, changed)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT DO UPDATE SET introduction = excluded.introduction,
                     play_style = excluded.play_style, min_level = excluded.min_level,
                     max_level = excluded.max_level, join_method = excluded.join_method,
                     changed = excluded.changed
                 WHERE changed <= ?8",
            params![
                guild,
                recruiting.introduction,
                recruiting.play_style,
                recruiting.min_level,
                recruiting.max_level,
                recruiting.join_method as i32,
                now,
                now - RECRUITING_PAUSE_SECONDS,
            ],
        )?;
        if changed == 0 {
            return Ok(Err(GuildRefusal::TooSoon(now)));
        }
        let name = log::name(&tx, leader)?;
        note(&tx, guild, GuildEvent::Recruiting, leader, [&name, ""])?;
        tx.commit()?;
        Ok(Ok(guild))
    }

    /// Shows guilds that `character`, who is in none, looks for one. The new advert replaces an
    /// old one.
    pub fn advertise(&mut self, character: i32, wish: &Wish, now: i64) -> Result<GuildAnswer<()>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if seat(&tx, character)?.is_some() {
            return Ok(Err(GuildRefusal::InGuild));
        }
        tx.execute(
            "DELETE FROM guild_adverts WHERE registered <= ?1",
            [now - ADVERT_SECONDS],
        )?;
        let added = tx.execute(
            "INSERT INTO guild_adverts(character_id, message, size, play_style, registered)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT DO UPDATE SET message = excluded.message, size = excluded.size,
                     play_style = excluded.play_style, registered = excluded.registered
                 WHERE registered <= ?6",
            params![
                character,
                wish.message,
                wish.size,
                wish.play_style,
                now,
                now - ADVERT_PAUSE_SECONDS
            ],
        )?;
        if added == 0 {
            return Ok(Err(GuildRefusal::TooSoon(now)));
        }
        tx.commit()?;
        Ok(Ok(()))
    }

    /// Whether `character` looks for a guild.
    pub fn has_advert(&self, character: i32, now: i64) -> Result<bool> {
        self.connection
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM guild_adverts
                               WHERE character_id = ?1 AND registered > ?2)",
            )?
            .query_row(params![character, now - ADVERT_SECONDS], |row| row.get(0))
    }

    /// A page of the adverts, without those of players `reader` blocks.
    pub fn guild_adverts(
        &self,
        reader: i32,
        page: i32,
        per_page: usize,
        now: i64,
    ) -> Result<Adverts> {
        let oldest = now - ADVERT_SECONDS;
        let count: i64 = self
            .connection
            .prepare_cached(&format!(
                "SELECT COUNT(*) FROM guild_adverts a JOIN characters c ON c.id = a.character_id
                 WHERE a.registered > ?1 AND {}",
                not_blocked(2)
            ))?
            .query_row(params![oldest, reader], |row| row.get(0))?;
        let pages = (count as usize).div_ceil(per_page);
        let page = usize::try_from(page).unwrap_or(1).clamp(1, pages.max(1));
        let seat = seat(&self.connection, reader)?;
        let own: Option<i64> = self
            .connection
            .prepare_cached("SELECT registered FROM guild_adverts WHERE character_id = ?1")?
            .query_row([reader], |row| row.get(0))
            .optional()?;
        let shown = self
            .connection
            .prepare_cached(&format!(
                "SELECT c.id, c.name, c.level, c.class, a.message, a.size, a.play_style,
                        a.registered,
                        EXISTS(SELECT 1 FROM guild_invitations i
                               WHERE i.character_id = c.id AND i.guild_id = ?2 AND {})
                 FROM guild_adverts a JOIN characters c ON c.id = a.character_id
                 WHERE a.registered > ?1 AND {}
                 ORDER BY a.registered DESC, c.id LIMIT ?3 OFFSET ?4",
                open_invitation(5),
                not_blocked(6)
            ))?
            .query_map(
                params![
                    oldest,
                    seat.as_ref().map(|seat| seat.guild),
                    per_page as i64,
                    ((page - 1) * per_page) as i64,
                    now - INVITATION_SECONDS,
                    reader
                ],
                |row| {
                    Ok(Advert {
                        character: row.get(0)?,
                        name: row.get(1)?,
                        level: row.get(2)?,
                        class: row.get(3)?,
                        wish: Wish {
                            message: row.get(4)?,
                            size: row.get(5)?,
                            play_style: row.get(6)?,
                        },
                        registered: row.get(7)?,
                        invited: row.get(8)?,
                    })
                },
            )?
            .collect::<Result<_>>()?;
        Ok(Adverts {
            shown,
            page: page as i32,
            pages: pages as i32,
            may_invite: seat.as_ref().is_some_and(|seat| seat.may(AUTHORITY_INVITE)),
            in_guild: seat.is_some(),
            pause: own.map_or(0, |own| (own + ADVERT_PAUSE_SECONDS - now).max(0)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::JoinMethod;
    use super::super::tests::{LIMITS, NOW, founded, store};
    use super::*;

    fn wish(message: &str) -> Wish {
        Wish {
            message: message.into(),
            size: 2,
            play_style: 5,
        }
    }

    #[test]
    fn only_the_leader_changes_what_a_guild_says() {
        let mut db = store();
        let guild = founded(&mut db);
        let said = Recruiting {
            introduction: "Evenings".into(),
            play_style: 3,
            min_level: 20,
            max_level: 60,
            join_method: JoinMethod::Open,
        };
        for stranger in [2, 3] {
            let changed = db.set_recruiting(stranger, &said, NOW).unwrap();
            assert_eq!(changed, Err(GuildRefusal::NoAuthority));
        }
        assert_eq!(
            db.guild(guild).unwrap().unwrap().recruiting,
            Recruiting::default()
        );
        assert_eq!(db.set_recruiting(1, &said, NOW).unwrap(), Ok(guild));
        assert_eq!(db.guild(guild).unwrap().unwrap().recruiting, said);
        let closed = Recruiting {
            join_method: JoinMethod::Closed,
            ..said
        };
        let soon = db.set_recruiting(1, &closed, NOW + 9).unwrap();
        assert!(matches!(soon, Err(GuildRefusal::TooSoon(_))));
        let later = NOW + RECRUITING_PAUSE_SECONDS;
        assert_eq!(db.set_recruiting(1, &closed, later).unwrap(), Ok(guild));
        assert_eq!(db.guild(guild).unwrap().unwrap().recruiting, closed);
    }

    #[test]
    fn adverts_are_paged_wait_and_end_with_time_or_a_guild() {
        let mut db = store();
        let guild = founded(&mut db);
        assert_eq!(
            db.advertise(1, &wish(""), NOW).unwrap(),
            Err(GuildRefusal::InGuild)
        );
        for (who, now) in [(3, NOW), (4, NOW + 1), (5, NOW + 2)] {
            assert_eq!(db.advertise(who, &wish("Hello"), now).unwrap(), Ok(()));
        }
        let ids =
            |list: &Adverts| -> Vec<i32> { list.shown.iter().map(|one| one.character).collect() };
        let list = db.guild_adverts(1, 1, 2, NOW + 2).unwrap();
        assert_eq!((ids(&list), list.page, list.pages), (vec![5, 4], 1, 2));
        assert!(list.may_invite && list.in_guild);
        assert_eq!(list.shown[0].wish, wish("Hello"));
        let list = db.guild_adverts(3, 9, 2, NOW + 2).unwrap();
        assert_eq!((ids(&list), list.page), (vec![3], 2));
        assert!(!list.may_invite && !list.in_guild);
        assert_eq!(list.pause, ADVERT_PAUSE_SECONDS - 2);

        // Not again at once, and later instead of the first.
        let soon = db.advertise(3, &wish("Again"), NOW + 599).unwrap();
        assert!(matches!(soon, Err(GuildRefusal::TooSoon(_))));
        let later = NOW + ADVERT_PAUSE_SECONDS;
        assert_eq!(db.advertise(3, &wish("Again"), later).unwrap(), Ok(()));
        let list = db.guild_adverts(1, 1, 8, later).unwrap();
        assert_eq!(ids(&list), [3, 5, 4]);
        assert_eq!(list.shown[0].wish.message, "Again");

        // The guild sees whom it invited.
        db.invite_to_guild(1, 5, later).unwrap().unwrap();
        let list = db.guild_adverts(1, 1, 8, later).unwrap();
        let invited: Vec<_> = list.shown.iter().map(|one| one.invited).collect();
        assert_eq!(invited, [false, true, false]);

        // Whoever joins a guild looks for none any more.
        db.join_guild(5, guild, true, LIMITS, later)
            .unwrap()
            .unwrap();
        assert!(!db.has_advert(5, later).unwrap());
        assert!(db.has_advert(4, NOW + ADVERT_SECONDS).unwrap());
        assert!(!db.has_advert(4, NOW + 1 + ADVERT_SECONDS).unwrap());
    }
}
