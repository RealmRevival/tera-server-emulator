// SPDX-License-Identifier: AGPL-3.0-only
//! Changes to the player's own guild: leaving, removing members, a new leader, disbanding,
//! ranks and the announcement. The client offers none of what the store refuses here, so a
//! refused request gets no answer.

use std::io;

use tera_database::{Departure, Guild, GuildRank};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    guild::{OFFLINE, ONLINE, member_update},
    social::system_message,
};

use super::{
    Hall,
    frames::{self, CHANGED},
    hidden, rank_name,
};

/// The longest announcement, in UTF-16 units.
const ANNOUNCEMENT: usize = 200;

/// A text as it is stored and shown where the client draws markup: with plain line feeds, without
/// markup of its own and hidden letters, cut to `most` UTF-16 units.
pub(super) fn escaped(text: &str, most: usize) -> String {
    let mut shown = String::new();
    let mut length = 0;
    let letters = text.chars();
    let shows = |letter: char| letter == '\n' || !letter.is_control() && !hidden(letter);
    for letter in letters.filter(|&letter| shows(letter)) {
        let mut own = [0; 4];
        let part = match letter {
            '<' => "&lt;",
            '>' => "&gt;",
            letter => letter.encode_utf8(&mut own),
        };
        length += part.encode_utf16().count();
        if length > most {
            break;
        }
        shown.push_str(part);
    }
    shown
}

impl Hall<'_> {
    pub(super) fn manage(&mut self, player: i32, code: u16, packet: &[u8]) -> io::Result<()> {
        match code {
            opcode::C_LEAVE_GUILD | opcode::C_BANISH_GUILD_MEMBER if self.war_holds(player)? => {
                self.tell(
                    player,
                    &system_message("SMT_GUILDWAR_CANT_GUILDLEAVE", &[])?,
                );
            }
            opcode::C_DESTROY_GUILD if self.at_war(player)?.is_some() => {
                let refusal = system_message("SMT_GUILDWAR_CANT_BREAKUP_GUILD", &[])?;
                self.tell(player, &refusal);
            }
            opcode::C_LEAVE_GUILD => {
                let left = self.store.leave_guild(player, self.now());
                if let Ok(departure) = left.map_err(io::Error::other)? {
                    self.departed(player, &departure, "SMT_GUILD_LOG_LEAVE")?;
                }
            }
            opcode::C_BANISH_GUILD_MEMBER => {
                let target = C_BANISH_GUILD_MEMBER::decode(packet)?.PlayerId;
                let left = self.store.banish_guild_member(player, target, self.now());
                if let Ok(departure) = left.map_err(io::Error::other)? {
                    self.departed(target, &departure, "SMT_GUILD_LOG_BAN")?;
                }
            }
            opcode::C_DESTROY_GUILD => {
                let ended = self.store.disband_guild(player);
                if let Ok(departure) = ended.map_err(io::Error::other)? {
                    self.after_departure(&departure)?;
                }
            }
            opcode::C_CHANGE_GUILD_CHIEF => {
                let name = C_CHANGE_GUILD_CHIEF::decode(packet)?.Name;
                let changed = self.store.change_guild_leader(player, name.trim());
                if let Ok((guild, leader)) = changed.map_err(io::Error::other)? {
                    let frame = S_CHANGE_GUILD_CHIEF { PlayerId: leader }.encode()?;
                    self.tell_guild(guild, &[frame], None);
                    self.show_name(player)?;
                    self.show_name(leader)?;
                }
            }
            opcode::C_REQUEST_UPDATE_ANNOUNCE => {
                let text = C_REQUEST_UPDATE_ANNOUNCE::decode(packet)?.Text;
                let text = escaped(&text, ANNOUNCEMENT);
                let changed = self.store.set_guild_announcement(player, &text);
                if let Ok(guild) = changed.map_err(io::Error::other)? {
                    let frame = S_UPDATE_GUILD_ANNOUNCE { Text: text }.encode()?;
                    self.tell_guild(guild, &[frame], None);
                }
            }
            opcode::C_CREATE_GUILDGROUP => {
                let name = C_CREATE_GUILDGROUP::decode(packet)?.Name;
                self.add_rank(player, name.trim())?;
            }
            opcode::C_REMOVE_GUILDGROUP => {
                self.remove_rank(player, C_REMOVE_GUILDGROUP::decode(packet)?.Id)?;
            }
            opcode::C_SET_GUILDGROUP_AUTHORITY => {
                let request = C_SET_GUILDGROUP_AUTHORITY::decode(packet)?;
                let rank = GuildRank {
                    id: request.Id,
                    name: request.Name.trim().into(),
                    authority: request.Authority,
                };
                self.edit_rank(player, &rank)?;
            }
            opcode::C_CHANGE_GUILDGROUP => {
                let request = C_CHANGE_GUILDGROUP::decode(packet)?;
                self.give_rank(player, request.PlayerId, request.RankId)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The own guild of `player`, if it is at war.
    fn at_war(&self, player: i32) -> io::Result<Option<Guild>> {
        let guild = self.own_guild(player)?;
        let online = self.players.lock();
        Ok(guild.filter(|guild| !online.guilds.wars_of(guild.id).is_empty()))
    }

    /// Whether a war keeps everybody in the guild of `player`: without one of its two last
    /// members it would end.
    fn war_holds(&self, player: i32) -> io::Result<bool> {
        let guild = self.at_war(player)?;
        Ok(guild.is_some_and(|guild| guild.members.len() <= 2))
    }

    fn add_rank(&mut self, player: i32, name: &str) -> io::Result<()> {
        if !rank_name(name) {
            return Ok(());
        }
        let added = self.store.add_guild_rank(player, name);
        if let Ok((guild, rank)) = added.map_err(io::Error::other)? {
            let frame = S_ADD_GUILD_GROUP {
                Name: rank.name,
                Id: rank.id,
                Authority: rank.authority,
            };
            self.tell_guild(guild, &[frame.encode()?], None);
        }
        Ok(())
    }

    fn remove_rank(&mut self, player: i32, rank: i32) -> io::Result<()> {
        let demoted = self.holders(player, rank)?;
        let removed = self.store.remove_guild_rank(player, rank);
        if let Ok(guild) = removed.map_err(io::Error::other)? {
            let frame = S_REMOVE_GUILD_GROUP { Id: rank }.encode()?;
            self.tell_guild(guild, &[frame], None);
            for member in demoted {
                self.show_name(member)?;
            }
        }
        Ok(())
    }

    fn edit_rank(&mut self, player: i32, rank: &GuildRank) -> io::Result<()> {
        if !rank_name(&rank.name) {
            return Ok(());
        }
        let edited = self.store.edit_guild_rank(player, rank);
        if let Ok(guild) = edited.map_err(io::Error::other)? {
            self.tell_guild(guild, &[frames::rank_changed(rank)?], None);
            for member in self.holders(player, rank.id)? {
                self.show_name(member)?;
            }
        }
        Ok(())
    }

    fn give_rank(&mut self, player: i32, target: i32, rank: i32) -> io::Result<()> {
        let given = self.store.set_guild_member_rank(player, target, rank);
        if let Ok(guild) = given.map_err(io::Error::other)?
            && let Some(guild) = self.guild(guild)?
            && let Some(member) = guild.member(target)
        {
            let online = self.players.lock().guilds.is_online(target);
            let status = if online { ONLINE } else { OFFLINE };
            self.tell_guild(guild.id, &[member_update(member, status)?], None);
            self.show_name(target)?;
        }
        Ok(())
    }

    /// The members of the player's guild who have `rank`.
    fn holders(&self, player: i32, rank: i32) -> io::Result<Vec<i32>> {
        let guild = self.own_guild(player)?;
        Ok(guild
            .iter()
            .flat_map(|guild| &guild.members)
            .filter(|member| member.rank == rank)
            .map(|member| member.id)
            .collect())
    }

    /// `player` left or was removed: it hears so, and the guild reads `news` about it.
    fn departed(&self, player: i32, departure: &Departure, news: &str) -> io::Result<()> {
        let mut own = system_message(
            "SMT_GC_SYSMSG_LEAVE_GUILD",
            &[("GuildName", &departure.name)],
        )?;
        own.push(S_LEAVE_GUILD {}.encode()?);
        self.tell(player, &own);
        self.players.lock().set_guild(player, None)?;
        let news = system_message(news, &[("UserName", &self.name(player)?)])?;
        self.tell_guild(departure.guild, &news, None);
        self.after_departure(departure)
    }

    /// Shows those who are left the guild, or its end.
    pub(super) fn after_departure(&self, departure: &Departure) -> io::Result<()> {
        if departure.disbanded {
            self.end_wars_of(departure)?;
            let end = [S_DESTROY_GUILD {}.encode()?];
            for &member in &departure.members {
                self.tell(member, &end);
            }
            for &member in &departure.members {
                self.players.lock().set_guild(member, None)?;
            }
            return Ok(());
        }
        let Some(guild) = self.guild(departure.guild)? else {
            return Ok(());
        };
        self.show_guild(&guild)?;
        self.tell_guild(guild.id, &self.members(&guild, false)?, None);
        Ok(())
    }

    /// Shows a changed guild to its members who are online.
    pub(super) fn show_guild(&self, guild: &Guild) -> io::Result<()> {
        let members = self.players.lock().guilds.online_members(guild.id);
        for member in members {
            self.tell(member, &[self.info(guild, member, CHANGED)?]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn announcement(text: &str) -> String {
        escaped(text, ANNOUNCEMENT)
    }

    #[test]
    fn announcements_keep_lines_lose_markup_and_end_at_the_limit() {
        assert_eq!(announcement("a\r\n<b>\t & c\n"), "a\n&lt;b&gt; & c\n");
        assert_eq!(announcement(&"x".repeat(300)).len(), ANNOUNCEMENT);
        // An escaped letter is kept whole or not at all.
        let text = format!("{}<", "x".repeat(198));
        assert_eq!(announcement(&text), "x".repeat(198));
    }
}
