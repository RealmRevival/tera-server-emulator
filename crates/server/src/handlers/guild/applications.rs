// SPDX-License-Identifier: AGPL-3.0-only
//! Applications to a guild: the question before one, applying, the list of applicants, and the
//! decision about each.

use tera_database::Applied;

use super::*;

/// The longest message to a guild, in UTF-16 units, the client's limit.
const MESSAGE: usize = 60;
/// Applicants on a page (an emulator choice: the client scrolls through any number).
const PER_PAGE: usize = 10;

/// A text as members see it: on one line, without hidden letters and anything a window could take
/// for markup, cut to the longest length.
pub(super) fn plain(text: &str, most: usize) -> String {
    let mut length = 0;
    let shown = text
        .chars()
        .filter(|&letter| !letter.is_control() && !hidden(letter) && !"<>".contains(letter));
    let shown = shown.take_while(|letter| {
        length += letter.len_utf16();
        length <= most
    });
    shown.collect::<String>().trim().to_owned()
}

impl Hall<'_> {
    /// The client asks before it lets the player write to the guild.
    pub(super) fn question(&self, player: i32, guild: i32) -> io::Result<Frames> {
        let limits = self.limits(guild)?;
        let may = self
            .store
            .may_apply(player, guild, limits, self.now())
            .map_err(io::Error::other)?;
        if let Err(refusal) = may {
            return refusal_message(refusal);
        }
        let Some(guild) = self.guild(guild)? else {
            return refusal_message(GuildRefusal::NoSuchGuild);
        };
        let question = S_REQUEST_GUILD_INFO_BEFORE_APPLY_GUILD {
            Name: guild.name,
            // There are no wars between guilds yet.
            Wars: 0,
            AtWar: false,
        };
        Ok(vec![question.encode()?])
    }

    pub(super) fn apply(&mut self, player: i32, name: &str, message: &str) -> io::Result<Frames> {
        let guild = self.store.guild_named(name).map_err(io::Error::other)?;
        let Some(guild) = guild else {
            return refusal_message(GuildRefusal::NoSuchGuild);
        };
        let named = self.store.guild_name(guild).map_err(io::Error::other)?;
        let message = plain(message, MESSAGE);
        let waited = self.applied(player)?;
        let limits = self.limits(guild)?;
        let applied = self
            .store
            .apply_to_guild(player, guild, &message, limits, self.now())
            .map_err(io::Error::other)?;
        match applied {
            Err(refusal) => return refusal_message(refusal),
            Ok(Applied::Joined) => {
                self.joined(guild, player, &self.arrival(player)?, &waited)?;
            }
            Ok(new @ (Applied::Waiting | Applied::Rewritten)) => {
                // A second application only changes the message: the player reads the same, and
                // the members have as many as before.
                if new == Applied::Waiting {
                    self.tell_applications(&[guild])?;
                }
                return system_message(
                    "SMT_REQUEST_JOIN_GUILD",
                    &[("GuildName", &named.unwrap_or_default())],
                );
            }
        }
        Ok(Vec::new())
    }

    /// Every member of these guilds sees how many applications wait.
    pub(super) fn tell_applications(&self, guilds: &[i32]) -> io::Result<()> {
        for &guild in guilds {
            let members = self.players.lock().guilds.online_members(guild);
            for member in members {
                self.tell(member, &[self.application_count(guild, member)?]);
            }
        }
        Ok(())
    }

    /// The number `reader` sees, without players it blocks.
    pub(super) fn application_count(&self, guild: i32, reader: i32) -> io::Result<Vec<u8>> {
        let count = self
            .store
            .guild_application_count(guild, reader, self.now());
        S_GUILD_APPLY_COUNT {
            Applications: count.map_err(io::Error::other)?,
        }
        .encode()
    }

    /// A page of the applicants. Members without the right to decide see it too, with buttons
    /// that do nothing.
    pub(super) fn applicants(&self, player: i32, page: i32) -> io::Result<Frames> {
        let Some(guild) = self.store.guild_of(player).map_err(io::Error::other)? else {
            return Ok(Vec::new());
        };
        let open = self.store.guild_applications(guild, player, self.now());
        let open = open.map_err(io::Error::other)?;
        let pages = open.len().div_ceil(PER_PAGE).max(1);
        let page = usize::try_from(page).unwrap_or(1).clamp(1, pages);
        let shown = open.into_iter().skip((page - 1) * PER_PAGE).take(PER_PAGE);
        let list = S_GUILD_APPLY_LIST {
            Applicants: shown
                .map(|one| ApplicantEntry {
                    Name: one.name,
                    Message: one.message,
                    PlayerId: one.character,
                    Class: one.class,
                    Level: one.level,
                    Applied: one.applied,
                })
                .collect(),
            MayDecide: self.store.may_invite(player).map_err(io::Error::other)?,
            Page: page as i32,
            Pages: pages as i32,
        };
        Ok(vec![list.encode()?])
    }

    pub(super) fn decide(
        &mut self,
        decider: i32,
        applicant: i32,
        accept: bool,
    ) -> io::Result<Frames> {
        let mut applied = self.applied(applicant)?;
        let own = self.store.guild_of(decider).map_err(io::Error::other)?;
        let limits = self.limits(own.unwrap_or(0))?;
        let decided = self
            .store
            .decide_application(decider, applicant, accept, limits, self.now())
            .map_err(io::Error::other)?;
        let guild = match decided {
            Ok(guild) => guild,
            // Somebody else was faster, or the application is over: the list shows it.
            Err(GuildRefusal::NotAllowed) => return self.applicants(decider, 1),
            // The right may have gone while the window was open: the new list has no buttons.
            Err(refusal) => {
                let mut frames = refusal_message(refusal)?;
                frames.extend(self.applicants(decider, 1)?);
                return Ok(frames);
            }
        };
        let named = self.store.guild_name(guild).map_err(io::Error::other)?;
        let message = if accept {
            "SMT_GC_SYSMSG_ACCEPT_GUILD_APPLY"
        } else {
            "SMT_GC_SYSMSG_REFUSE_GUILD_APPLY"
        };
        let news = system_message(
            message,
            &[
                ("Acceptor", &self.name(decider)?),
                ("Acceptee", &self.name(applicant)?),
                ("GuildName", &named.unwrap_or_default()),
            ],
        )?;
        if accept {
            self.joined(guild, applicant, &news, &applied)?;
        } else {
            applied.retain(|&one| one == guild);
            self.tell_applications(&applied)?;
            self.tell(applicant, &news);
            self.tell(decider, &news);
        }
        self.applicants(decider, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_one_plain_line() {
        assert_eq!(
            plain(" Hi,\n<b>I</b> play\t& heal ", 100),
            "Hi,bI/b play& heal"
        );
        assert_eq!(plain(&"x".repeat(300), MESSAGE).len(), MESSAGE);
        assert_eq!(plain("a\u{202e}b\u{200b}c", 9), "abc");
        // A letter of two units is kept whole or not at all.
        assert_eq!(plain("ab\u{1F600}", 3), "ab");
    }
}
