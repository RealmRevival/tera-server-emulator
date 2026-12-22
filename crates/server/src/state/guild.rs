// SPDX-License-Identifier: AGPL-3.0-only
//! Guilds as the logged-in players see them: whose guild name hangs over whom, and who hears
//! about a guild's changes. The guilds themselves live in the database; whoever changes one
//! still holds the store when it updates this registry, so both change in the same order.

mod founding;

use std::{collections::HashMap, io, sync::Arc};

use tera_database::{GuildMember, GuildTag};
use tera_protocol::{packets::*, wire::Packet};
use tokio::sync::mpsc;

use crate::{
    online::{Online, game_id},
    social::system_message,
};

pub(crate) use founding::{Answered, CONTRACT, Outcome, Proposal};

/// `S_GUILD_MEMBER_LIST` status of a member.
pub(crate) const ONLINE: i32 = 0;
pub(crate) const OFFLINE: i32 = 2;

/// A logged-in character. It stays through travel, when the player is in no zone.
struct Session {
    tag: Option<GuildTag>,
    mailbox: mpsc::Sender<Vec<u8>>,
    /// The character has entered the world; before, its client cannot take guild frames.
    entered: bool,
}

#[derive(Default)]
pub struct Guilds {
    sessions: HashMap<i32, Session>,
    foundings: founding::Foundings,
}

impl Guilds {
    /// A character logs in with its stored guild.
    pub(crate) fn admit(&mut self, id: i32, tag: Option<GuildTag>, mailbox: mpsc::Sender<Vec<u8>>) {
        self.sessions.insert(
            id,
            Session {
                tag,
                mailbox,
                entered: false,
            },
        );
    }

    /// The character's first world entry; returns its guild.
    pub(crate) fn enter(&mut self, id: i32) -> Option<i32> {
        let session = self.sessions.get_mut(&id)?;
        session.entered = true;
        session.tag.as_ref().map(|tag| tag.guild)
    }

    pub(crate) fn tag(&self, id: i32) -> Option<&GuildTag> {
        self.sessions.get(&id)?.tag.as_ref()
    }

    pub(crate) fn is_online(&self, id: i32) -> bool {
        self.sessions
            .get(&id)
            .is_some_and(|session| session.entered)
    }

    pub(crate) fn tell(&self, id: i32, frames: &[Vec<u8>]) {
        if let Some(session) = self.sessions.get(&id).filter(|session| session.entered) {
            for frame in frames {
                let _ = session.mailbox.try_send(frame.clone());
            }
        }
    }

    /// Sends `frames` to the members of `guild` who are online, except `except`.
    pub(crate) fn tell_guild(&self, guild: i32, frames: &[Vec<u8>], except: Option<i32>) {
        for (&id, session) in &self.sessions {
            if Some(id) != except && session.tag.as_ref().is_some_and(|tag| tag.guild == guild) {
                self.tell(id, frames);
            }
        }
    }
}

impl Online {
    /// Puts a guild and rank over a character, or takes them away, for everyone who sees it.
    pub(crate) fn set_guild(&mut self, id: i32, tag: Option<GuildTag>) -> io::Result<()> {
        let frame = guild_name(id, tag.as_ref())?;
        if let Some(player) = self.players.get_mut(&id) {
            let avatar = Arc::make_mut(&mut player.avatar);
            (avatar.GuildName, avatar.GuildRank) = tag
                .as_ref()
                .map(|tag| (tag.name.clone(), tag.rank.clone()))
                .unwrap_or_default();
        }
        if let Some(session) = self.guilds.sessions.get_mut(&id) {
            session.tag = tag;
        }
        self.guilds.tell(id, std::slice::from_ref(&frame));
        for viewer in self
            .players
            .values()
            .filter(|viewer| viewer.displayed.contains(&id))
        {
            let _ = viewer.mailbox.try_send(frame.clone());
        }
        Ok(())
    }

    /// The character logs out: its guild hears of it, and a founding it asked for ends.
    pub(crate) fn guild_logout(&mut self, character: &LobbyEntry) -> io::Result<()> {
        let id = character.Id;
        self.cancel_founding(id)?;
        let Some(Session {
            tag: Some(tag),
            entered: true,
            ..
        }) = self.guilds.sessions.remove(&id)
        else {
            return Ok(());
        };
        let member = GuildMember {
            id,
            account: String::new(),
            name: character.Name.clone(),
            rank: tag.rank_id,
            level: character.Level,
            race: character.Race,
            class: character.Class,
            gender: character.Gender,
            place: [character.WorldId, character.GuardId, character.SectionId],
            last_online: 0,
        };
        let mut frames = vec![member_update(&member, OFFLINE)?];
        frames.extend(system_message(
            "SMT_GUILD_MEMBER_LOGOUT",
            &[("UserName", &member.name)],
        )?);
        self.guilds.tell_guild(tag.guild, &frames, None);
        Ok(())
    }
}

fn guild_name(id: i32, tag: Option<&GuildTag>) -> io::Result<Vec<u8>> {
    let (guild, rank) = tag
        .map(|tag| (tag.name.clone(), tag.rank.clone()))
        .unwrap_or_default();
    S_GUILD_NAME {
        Guild: guild,
        Rank: rank,
        GameId: game_id(id),
        ..Default::default()
    }
    .encode()
}

/// A member whose rank or online state changed.
pub(crate) fn member_update(member: &GuildMember, status: i32) -> io::Result<Vec<u8>> {
    let [world, guard, section] = member.place;
    S_UPDATE_GUILD_MEMBER {
        Name: member.name.clone(),
        PlayerId: member.id,
        WorldId: world,
        GuardId: guard,
        SectionId: section,
        RankId: member.rank,
        Level: member.level,
        Race: member.race,
        Class: member.class,
        Status: status,
        Gender: member.gender,
        ..Default::default()
    }
    .encode()
}
