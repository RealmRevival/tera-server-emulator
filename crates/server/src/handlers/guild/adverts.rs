// SPDX-License-Identifier: AGPL-3.0-only
//! What the two sides of the guild finder say: the text and conditions of the own guild, and
//! the adverts of players who look for one.

use tera_database::{Adverts, JoinMethod, Recruiting, Wish};

use super::{applications::plain, manage::escaped, search::PLAY_STYLES, *};

/// The longest text of a guild, in UTF-16 units, as in the client's `InputRestrictionData`.
const INTRODUCTION: usize = 200;
/// The longest advert the client's window takes.
const WISH: usize = 50;
/// Lines of the client's list of adverts.
const PER_PAGE: usize = 8;
/// The sizes of the client's choice: any, small, medium and large.
const SIZES: std::ops::RangeInclusive<i32> = 0..=3;

impl Hall<'_> {
    pub(super) fn recruit(
        &mut self,
        player: i32,
        request: C_SET_GUILD_JOIN_CONDITION,
    ) -> io::Result<Frames> {
        let set = match conditions(request) {
            Some(said) => self
                .store
                .set_recruiting(player, &said)
                .map_err(io::Error::other)?
                .ok(),
            None => None,
        };
        if let Some(guild) = set
            && let Some(guild) = self.guild(guild)?
        {
            for member in &guild.members {
                self.tell(member.id, &[self.info(&guild, member.id, CHANGED)?]);
            }
        }
        Ok(vec![
            S_SET_GUILD_JOIN_CONDITION { Set: set.is_some() }.encode()?,
        ])
    }

    pub(super) fn advertise(
        &mut self,
        player: i32,
        request: C_REQUEST_SET_GUILD_WANTED_WRITING,
    ) -> io::Result<Frames> {
        let wish = Wish {
            message: plain(&request.Message, WISH),
            size: request.Size,
            play_style: request.PlayStyle,
        };
        let forged = !SIZES.contains(&wish.size) || !(0..=PLAY_STYLES).contains(&wish.play_style);
        let registered = !forged
            && self
                .store
                .advertise(player, &wish, unix_now())
                .map_err(io::Error::other)?
                .is_ok();
        // The client reads a message for either answer, and asks for the list after a yes.
        Ok(vec![
            S_REPLY_SET_GUILD_WANTED_WRITING { Set: registered }.encode()?,
        ])
    }

    pub(super) fn adverts(&self, player: i32, page: i32) -> io::Result<Frames> {
        let found = self
            .store
            .guild_adverts(player, page, PER_PAGE, unix_now())
            .map_err(io::Error::other)?;
        Ok(vec![list(found)?])
    }
}

/// What the leader sent, or `None` when the client could not have sent it.
fn conditions(request: C_SET_GUILD_JOIN_CONDITION) -> Option<Recruiting> {
    let levels = 1..=tera_assets::max_level();
    let fits = levels.contains(&request.MinLevel)
        && levels.contains(&request.MaxLevel)
        && request.MinLevel <= request.MaxLevel
        && (0..=PLAY_STYLES).contains(&request.PlayStyle);
    let join_method = JoinMethod::from_id(request.JoinMethod)?;
    fits.then(|| Recruiting {
        introduction: escaped(&request.Introduction, INTRODUCTION),
        play_style: request.PlayStyle,
        min_level: request.MinLevel,
        max_level: request.MaxLevel,
        join_method,
    })
}

fn list(found: Adverts) -> io::Result<Vec<u8>> {
    S_REPLY_GUILD_WANTED_WRITING_LIST {
        Adverts: found
            .shown
            .into_iter()
            .map(|one| AdvertEntry {
                Name: one.name,
                Message: one.wish.message,
                PlayerId: one.character,
                Level: one.level,
                Class: one.class,
                PlayStyle: one.wish.play_style,
                Size: one.wish.size,
                Registered: one.registered,
                Free: !one.invited,
            })
            .collect(),
        MayRegister: !found.in_guild && found.pause == 0,
        MayInvite: found.may_invite,
        Pause: if found.in_guild { 0 } else { found.pause },
        Page: found.page,
        Pages: found.pages,
    }
    .encode()
}
