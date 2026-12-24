// SPDX-License-Identifier: AGPL-3.0-only
//! Guilds as the logged-in players see them: whose guild name hangs over whom, and who hears
//! about a guild's changes. The guilds themselves live in the database; whoever changes one
//! still holds the store when it updates this registry, so both change in the same order.

mod founding;
pub(crate) mod war;

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::time::Instant;

use tera_database::{GuildMember, GuildSearch, GuildTag};
use tera_protocol::{packets::*, wire::Packet};
use tokio::sync::mpsc;

use crate::{
    online::{Online, WorkEvent, game_id},
    social::system_message,
};

pub(crate) use founding::{Answered, CONTRACT, NAME_UNITS, Outcome, Proposal};

/// `S_GUILD_MEMBER_LIST` status of a member.
pub(crate) const ONLINE: i32 = 0;
pub(crate) const OFFLINE: i32 = 2;
/// Frames kept for a player whose mailbox is full.
const WAITING_LIMIT: usize = 1_024;
/// How often a client asks for a picture, and how many requests may come together after a delay
/// on the way (an emulator choice).
const PICTURE_PAUSE: Duration = Duration::from_millis(50);
const PICTURES_AT_ONCE: u32 = 100;
/// The time between two changes to guild quests of a player (an emulator choice).
const QUEST_PAUSE: Duration = Duration::from_millis(500);
/// Monsters remembered whose death has counted.
const COUNTED: usize = 256;

/// A logged-in character. It stays through travel, when the player is in no zone.
struct Session {
    tag: Option<GuildTag>,
    mailbox: mpsc::Sender<Vec<u8>>,
    /// The character has entered the world; before, its client cannot take guild frames.
    entered: bool,
    /// Frames that did not fit the mailbox, oldest first. They go out before any later guild
    /// frame, so a crowd arriving at once costs nobody the end of a guild or a name.
    waiting: VecDeque<Vec<u8>>,
    /// When the character last asked its party to found a guild.
    proposed: Option<Instant>,
    /// What the character last looked for in a guild; the client asks for a page without it.
    search: GuildSearch,
    /// When its last search was answered.
    searched: Option<tokio::time::Instant>,
    /// Guild quests it does not want to see beside the map.
    hidden: BTreeSet<i32>,
    /// When it last changed something about the quests.
    acted: Option<Instant>,
    /// The skills of its guild are others now, or the guild itself; the session looks at it.
    perks_changed: Arc<AtomicBool>,
    /// Up to when the pictures it asked for would have kept a client busy.
    pictures: Instant,
}

impl Session {
    fn send(&mut self, frame: Vec<u8>) {
        self.flush();
        if self.waiting.len() < WAITING_LIMIT {
            self.waiting.push_back(frame);
        }
        self.flush();
    }

    fn flush(&mut self) {
        while let Some(frame) = self.waiting.pop_front() {
            match self.mailbox.try_send(frame) {
                Ok(()) => {}
                Err(mpsc::error::TrySendError::Full(frame)) => {
                    self.waiting.push_front(frame);
                    return;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => self.waiting.clear(),
            }
        }
    }
}

#[derive(Default)]
pub struct Guilds {
    sessions: HashMap<i32, Session>,
    foundings: founding::Foundings,
    /// The last monsters whose death counted for guild quests: a scripted death is told to
    /// everybody who fought.
    counted: VecDeque<u64>,
    /// Guilds at war with each other; whoever began it comes first.
    wars: Vec<[i32; 2]>,
    /// Who died in a war, by whom, until the session of the dead has counted it.
    slain: HashMap<i32, i32>,
}

impl Guilds {
    /// A character logs in with its stored guild.
    /// Returns what tells the session that the skills of its guild changed.
    pub(crate) fn admit(
        &mut self,
        id: i32,
        tag: Option<GuildTag>,
        mailbox: mpsc::Sender<Vec<u8>>,
    ) -> Arc<AtomicBool> {
        let perks_changed = Arc::new(AtomicBool::new(false));
        self.sessions.insert(
            id,
            Session {
                tag,
                mailbox,
                entered: false,
                waiting: VecDeque::new(),
                proposed: None,
                search: GuildSearch::default(),
                searched: None,
                pictures: Instant::now(),
                hidden: BTreeSet::new(),
                acted: None,
                perks_changed: perks_changed.clone(),
            },
        );
        perks_changed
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

    pub(crate) fn set_search(&mut self, id: i32, search: GuildSearch) {
        if let Some(session) = self.sessions.get_mut(&id) {
            session.search = search;
        }
    }

    pub(crate) fn search(&self, id: i32) -> GuildSearch {
        let session = self.sessions.get(&id);
        session.map_or_else(GuildSearch::default, |session| session.search.clone())
    }

    /// When the character's last search was answered.
    pub(crate) fn searched(&self, id: i32) -> Option<tokio::time::Instant> {
        self.sessions.get(&id)?.searched
    }

    pub(crate) fn note_search(&mut self, id: i32) {
        if let Some(session) = self.sessions.get_mut(&id) {
            session.searched = Some(tokio::time::Instant::now());
        }
    }

    /// Whether the character may change something about the quests of its guild again.
    pub(crate) fn may_act(&mut self, id: i32) -> bool {
        let Some(session) = self.sessions.get_mut(&id) else {
            return false;
        };
        let now = Instant::now();
        let may = session.acted.is_none_or(|last| now >= last + QUEST_PAUSE);
        if may {
            session.acted = Some(now);
        }
        may
    }

    pub(crate) fn watch_quest(&mut self, id: i32, quest: i32, shown: bool) {
        if let Some(session) = self.sessions.get_mut(&id) {
            if shown {
                session.hidden.remove(&quest);
            } else {
                session.hidden.insert(quest);
            }
        }
    }

    pub(crate) fn hidden_quests(&self, id: i32) -> BTreeSet<i32> {
        let session = self.sessions.get(&id);
        session.map_or_else(BTreeSet::new, |session| session.hidden.clone())
    }

    /// Whether the death of `npc` has not counted for guild quests yet.
    pub(crate) fn first_death(&mut self, npc: u64) -> bool {
        if self.counted.contains(&npc) {
            return false;
        }
        if self.counted.len() == COUNTED {
            self.counted.pop_front();
        }
        self.counted.push_back(npc);
        true
    }

    /// Counts a picture the character asks for; `false` when it asked for more than a client does.
    pub(crate) fn take_picture(&mut self, id: i32) -> bool {
        let Some(session) = self.sessions.get_mut(&id) else {
            return false;
        };
        let now = Instant::now();
        let busy = session.pictures.max(now);
        let free = busy < now + PICTURE_PAUSE * PICTURES_AT_ONCE;
        if free {
            session.pictures = busy + PICTURE_PAUSE;
        }
        free
    }

    pub(crate) fn tell(&mut self, id: i32, frames: &[Vec<u8>]) {
        if let Some(session) = self.sessions.get_mut(&id).filter(|session| session.entered) {
            for frame in frames {
                session.send(frame.clone());
            }
        }
    }

    /// Sends what waits for room in a mailbox; the simulation calls this every tick.
    pub(crate) fn retry(&mut self) {
        for session in self.sessions.values_mut() {
            session.flush();
        }
    }

    /// The members of `guild` who are online.
    pub(crate) fn online_members(&self, guild: i32) -> Vec<i32> {
        let sessions = self.sessions.iter().filter(|(_, session)| {
            session.entered && session.tag.as_ref().is_some_and(|tag| tag.guild == guild)
        });
        sessions.map(|(&id, _)| id).collect()
    }

    /// Sends `frames` to the members of `guild` who are online, except `except`.
    pub(crate) fn tell_guild(&mut self, guild: i32, frames: &[Vec<u8>], except: Option<i32>) {
        for member in self.online_members(guild) {
            if Some(member) != except {
                self.tell(member, frames);
            }
        }
    }
}

impl Online {
    /// Lets the session of `id` look at the skills of its guild again. With a full mailbox it
    /// does so after the event it is at.
    pub(crate) fn perks_changed(&self, id: i32) {
        if let Some(session) = self.guilds.sessions.get(&id) {
            session.perks_changed.store(true, Ordering::Release);
        }
        if let Some(player) = self.players.get(&id) {
            let _ = player.work_mailbox.try_send(WorkEvent::GuildPerks);
        }
    }

    /// Puts a guild and rank over a character, or takes them away, for everyone who sees it.
    pub(crate) fn set_guild(&mut self, id: i32, tag: Option<GuildTag>) -> io::Result<()> {
        let frame = guild_name(id, tag.as_ref())?;
        let foes = self.war_sights(Some(id));
        if let Some(player) = self.players.get_mut(&id) {
            let avatar = Arc::make_mut(&mut player.avatar);
            (avatar.GuildName, avatar.GuildRank, avatar.GuildLogo) = tag
                .as_ref()
                .map(|tag| (tag.name.clone(), tag.rank.clone(), tag.emblem.clone()))
                .unwrap_or_default();
        }
        let guild = tag.as_ref().map(|tag| tag.guild);
        if let Some(session) = self.guilds.sessions.get_mut(&id) {
            let before = std::mem::replace(&mut session.tag, tag);
            if before.map(|tag| tag.guild) != guild {
                self.perks_changed(id);
            }
        }
        self.guilds.tell(id, std::slice::from_ref(&frame));
        for viewer in self
            .players
            .values()
            .filter(|viewer| viewer.displayed.contains(&id))
        {
            if let Some(session) = self.guilds.sessions.get_mut(&viewer.id) {
                session.send(frame.clone());
            }
        }
        self.show_war_sights(&foes, Some(id))
    }

    /// The character logs out: its guild hears of it, and a founding it asked for ends.
    pub(crate) fn guild_logout(&mut self, character: &LobbyEntry) -> io::Result<()> {
        let id = character.Id;
        self.links.forget_reader(id);
        self.cancel_founding(id)?;
        self.guilds.take_slayer(id);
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
            contribution: 0,
            total_contribution: 0,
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
    let (guild, rank, emblem) = tag
        .map(|tag| (tag.name.clone(), tag.rank.clone(), tag.emblem.clone()))
        .unwrap_or_default();
    S_GUILD_NAME {
        Guild: guild,
        Rank: rank,
        Emblem: emblem,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_wait_for_room_in_a_full_mailbox_and_keep_their_order() {
        let mut guilds = Guilds::default();
        let (mailbox, mut inbox) = mpsc::channel(2);
        guilds.admit(1, None, mailbox.clone());
        guilds.tell(1, &[vec![9]]);
        assert!(inbox.try_recv().is_err(), "not in the world yet");
        guilds.enter(1);
        // Arriving neighbours fill the mailbox first.
        mailbox.try_send(vec![0]).unwrap();
        guilds.tell(1, &[vec![1], vec![2], vec![3]]);
        guilds.retry();
        let mut read = Vec::new();
        while let Ok(frame) = inbox.try_recv() {
            read.push(frame[0]);
            guilds.retry();
        }
        assert_eq!(read, [0, 1, 2, 3]);
        // A closed connection keeps nothing.
        drop(inbox);
        guilds.tell(1, &[vec![4]]);
        assert!(guilds.sessions[&1].waiting.is_empty());
    }
}
