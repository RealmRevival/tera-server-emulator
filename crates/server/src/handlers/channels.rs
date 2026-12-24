// SPDX-License-Identifier: AGPL-3.0-only
//! World channels and private chat channels. The emulator runs one channel per zone, so the
//! channel list shows it with a density from the zone's population and switching to it is
//! cancelled. Private channels are password-protected chat rooms: a player holds up to eight,
//! which chat on channels 11 to 18, and a channel holds up to 100 members. Who made one, or got it
//! from there, changes its password, takes players in and throws them out. A player stays in its
//! channels when it travels. Layouts follow tera-data.

use std::{
    collections::{HashMap, HashSet},
    io,
};

use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    handlers::text::is_invisible,
    online::{Online, Players},
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Chat channels of the eight private channel slots.
pub const FIRST_CHAT: u32 = 11;
pub const LAST_CHAT: u32 = 18;
const SLOTS: usize = 8;
/// Members a private channel holds.
const MEMBERS: usize = 100;
/// Letters of a channel's name (GF `RESTRICTION_PERSONAL_CHAT_NAME`), and its highest password.
const NAME: std::ops::RangeInclusive<usize> = 2..=8;
const LAST_PASSWORD: u16 = 9999;
/// `S_PRIVATE_CHANNEL_NOTICE` events: the system message IDs of opening, entering, leaving
/// and a new chief.
const NOTICE_ENTER: u32 = 3593;
const NOTICE_EXIT: u32 = 3594;
const NOTICE_CHIEF: u32 = 3595;
/// Players per zone below which the channel reads low, and medium.
const LOW_DENSITY: usize = 30;
const MEDIUM_DENSITY: usize = 80;

#[derive(Default)]
pub struct PrivateChannels {
    next_id: i32,
    channels: HashMap<i32, PrivateChannel>,
    slots: HashMap<i32, [Option<i32>; SLOTS]>,
}

struct PrivateChannel {
    name: String,
    password: u16,
    owner: i32,
    members: Vec<Member>,
}

#[derive(Clone)]
struct Member {
    id: i32,
    name: String,
}

impl PrivateChannel {
    fn ids(&self) -> Vec<i32> {
        self.members.iter().map(|member| member.id).collect()
    }

    /// A text of the client about this channel.
    fn says(&self, text: &str) -> io::Result<Vec<Vec<u8>>> {
        system_message(text, &[("_ChannelName", &self.name)])
    }
}

impl PrivateChannels {
    /// The members of the channel in `owner`'s slot `index`.
    pub fn members_at(&self, player: i32, index: usize) -> Vec<i32> {
        self.at(player, index)
            .and_then(|id| self.channels.get(&id))
            .map(PrivateChannel::ids)
            .unwrap_or_default()
    }

    fn at(&self, player: i32, index: usize) -> Option<i32> {
        self.slots.get(&player)?.get(index).copied().flatten()
    }

    fn by_name(&self, name: &str) -> Option<i32> {
        self.channels
            .iter()
            .find(|(_, channel)| channel.name.eq_ignore_ascii_case(name))
            .map(|(&id, _)| id)
    }

    /// Whether `player` has no place for another channel.
    fn is_full(&self, player: i32) -> bool {
        let slots = self.slots.get(&player);
        slots.is_some_and(|slots| slots.iter().all(Option::is_some))
    }

    fn slot_of(&self, player: i32, channel: i32) -> Option<usize> {
        self.slots
            .get(&player)?
            .iter()
            .position(|slot| *slot == Some(channel))
    }
}

pub async fn dispatch(
    db: Database,
    players: &Players,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let me = visit.character().Id;
    // Others hear of each of these.
    let changes = matches!(
        code,
        opcode::C_CREATE_PRIVATE_CHANNEL
            | opcode::C_JOIN_PRIVATE_CHANNEL
            | opcode::C_EDIT_PRIVATE_CHANNEL
            | opcode::C_LEAVE_PRIVATE_CHANNEL
            | opcode::C_CHANGE_CHANNEL_PASSWORD
            | opcode::C_KICK_CHANNEL_MEMBER
    );
    if changes && !visit.channel_changes.allows(Instant::now()) {
        return system_message("SMT_CHAT_PENALTY_START", &[]);
    }
    let invites = matches!(
        code,
        opcode::C_CREATE_PRIVATE_CHANNEL | opcode::C_EDIT_PRIVATE_CHANNEL
    );
    // Nobody is taken into a channel by somebody it blocks.
    let refuse: HashSet<i32> = if invites {
        let name = visit.character().Name.clone();
        let blocked = with_database(db, move |db| db.blocked_by(&name).map_err(io::Error::other));
        blocked.await?.into_iter().collect()
    } else {
        HashSet::new()
    };
    let mut online = players.lock();
    match code {
        opcode::C_LIST_CHANNEL => {
            let zone = visit.location().0;
            let population = online
                .players
                .values()
                .filter(|player| player.zone == zone)
                .count();
            let density = match population {
                count if count < LOW_DENSITY => 0,
                count if count < MEDIUM_DENSITY => 1,
                _ => 2,
            };
            Ok(vec![
                S_LIST_CHANNEL {
                    Zone: zone,
                    Channels: vec![ChannelEntry {
                        Channel: 1,
                        Density: density,
                    }],
                    ..Default::default()
                }
                .encode()?,
            ])
        }
        // A single channel per zone: there is nowhere to switch to.
        opcode::C_SELECT_CHANNEL | opcode::C_CANCEL_SELECT_CHANNEL => {
            Ok(vec![S_CANCEL_SELECT_CHANNEL::default().encode()?])
        }
        opcode::C_CREATE_PRIVATE_CHANNEL => {
            let request = C_CREATE_PRIVATE_CHANNEL::decode(packet)?;
            let mut frames = create(&mut online, me, &request.Name, request.Password)?;
            if let Some(id) = online.private_channels.by_name(request.Name.trim())
                && online.private_channels.channels[&id].owner == me
            {
                frames.extend(invite(&mut online, me, id, &request.Members, &refuse)?);
            }
            Ok(frames)
        }
        opcode::C_JOIN_PRIVATE_CHANNEL => {
            let request = C_JOIN_PRIVATE_CHANNEL::decode(packet)?;
            let channels = &online.private_channels;
            let Some(id) = channels.by_name(request.Name.trim()) else {
                return system_message("SMT_CHAT_DONT_JOIN_CHANNEL_PRIVATE", &[]);
            };
            if channels.channels[&id].password != request.Password {
                return system_message("SMT_CHAT_CANT_COMMAND_IS_PASSWORD_FAIL", &[]);
            }
            enter(&mut online, me, id)
        }
        opcode::C_EDIT_PRIVATE_CHANNEL => {
            let request = C_EDIT_PRIVATE_CHANNEL::decode(packet)?;
            let Some(id) = online.private_channels.by_name(request.Name.trim()) else {
                return system_message("SMT_CHAT_CHANNEL_NUM_IS_FAIL", &[]);
            };
            let mut frames = change_password(&mut online, me, id, request.Password)?;
            if online.private_channels.channels[&id].owner == me {
                frames.extend(invite(&mut online, me, id, &request.Members, &refuse)?);
            }
            Ok(frames)
        }
        opcode::C_CHANGE_CHANNEL_PASSWORD => {
            let request = C_CHANGE_CHANNEL_PASSWORD::decode(packet)?;
            let channels = &online.private_channels;
            let Some(id) = channels.at(me, request.Index.into()) else {
                return system_message("SMT_CHAT_CHANNEL_NUM_IS_FAIL", &[]);
            };
            if channels.channels[&id].password != request.Password {
                return system_message("SMT_CHAT_CANT_COMMAND_IS_PASSWORD_FAIL", &[]);
            }
            change_password(&mut online, me, id, request.NewPassword)
        }
        opcode::C_KICK_CHANNEL_MEMBER => {
            let request = C_KICK_CHANNEL_MEMBER::decode(packet)?;
            let channels = &online.private_channels;
            let Some(id) = channels.at(me, request.Index.into()) else {
                return system_message("SMT_CHAT_CHANNEL_NUM_IS_FAIL", &[]);
            };
            let channel = &channels.channels[&id];
            if channel.owner != me {
                return system_message("SMT_CHAT_CANT_COMMAND_IS_UNAUTHORIZED", &[]);
            }
            let named = |member: &&Member| member.name.eq_ignore_ascii_case(request.Name.trim());
            let Some(target) = channel.members.iter().find(named).map(|member| member.id) else {
                return system_message("SMT_CHAT_CHARACTER_NONEXISTENT", &[]);
            };
            if target == me {
                return system_message("SMT_CHAT_WHISPER_SELF", &[]);
            }
            let mut frames = vec![S_LEAVE_PRIVATE_CHANNEL { ChannelId: id }.encode()?];
            frames.extend(channel.says("SMT_CHAT_BAN_CHANNEL")?);
            leave(&mut online, target, id);
            tell(&online, target, &frames);
            Ok(Vec::new())
        }
        opcode::C_REUQUEST_JOINED_CHANNEL_LIST => {
            let channels = &online.private_channels;
            let entry = |index: usize| {
                let channel = channels.channels.get(&channels.at(me, index)?)?;
                Some(JoinedChannelEntry {
                    Name: channel.name.clone(),
                    Index: index as u16,
                    Password: channel.password,
                    Members: channel.members.len() as i32,
                })
            };
            let list = S_REQUEST_JOINED_CHANNEL_LIST {
                Channels: (0..SLOTS).filter_map(entry).collect(),
            };
            Ok(vec![list.encode()?])
        }
        opcode::C_LEAVE_PRIVATE_CHANNEL => {
            let index = usize::from(C_LEAVE_PRIVATE_CHANNEL::decode(packet)?.Index);
            let Some(id) = online.private_channels.at(me, index) else {
                return system_message("SMT_CHAT_CHANNEL_NUM_IS_FAIL", &[]);
            };
            let mut frames = vec![S_LEAVE_PRIVATE_CHANNEL { ChannelId: id }.encode()?];
            frames.extend(online.private_channels.channels[&id].says("SMT_CHAT_EXIT_CHANNEL")?);
            leave(&mut online, me, id);
            Ok(frames)
        }
        opcode::C_REQUEST_PRIVATE_CHANNEL_INFO => {
            let id = C_REQUEST_PRIVATE_CHANNEL_INFO::decode(packet)?.ChannelId;
            let channel = online.private_channels.channels.get(&id);
            // Strangers learn nothing about it, least of all its password.
            if channel.is_some_and(|channel| channel.members.iter().all(|it| it.id != me)) {
                return Ok(Vec::new());
            }
            Ok(vec![
                S_REQUEST_PRIVATE_CHANNEL_INFO {
                    // A new channel from the chat window: the asker owns it.
                    Owner: channel.is_none_or(|channel| channel.owner == me),
                    Password: channel.map_or(1000, |channel| channel.password),
                    Members: channel
                        .map(|channel| {
                            channel
                                .members
                                .iter()
                                .map(|member| PrivateChannelMemberName {
                                    Name: member.name.clone(),
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    Friends: Vec::new(),
                }
                .encode()?,
            ])
        }
        _ => Ok(Vec::new()),
    }
}

/// Whether a channel can be called `name`: it stands in the chat window of others.
fn is_channel_name(name: &str) -> bool {
    let plain =
        |letter: char| !letter.is_control() && !is_invisible(letter) && !"<>&!".contains(letter);
    NAME.contains(&name.encode_utf16().count()) && name.chars().all(plain)
}

/// Makes a channel called `name`, whose first member and owner is `me`.
fn create(online: &mut Online, me: i32, name: &str, password: u16) -> io::Result<Vec<Vec<u8>>> {
    let name = name.trim();
    if !is_channel_name(name) {
        return system_message("SMT_CHAT_CANT_MAKE_CHANNEL_IS_NAME", &[]);
    }
    if password > LAST_PASSWORD {
        return system_message("SMT_CHAT_PASSWORD_IS_FAIL", &[]);
    }
    let channels = &mut online.private_channels;
    if channels.by_name(name).is_some() {
        return system_message("SMT_CHAT_CANT_MAKE_CHANNEL_IS_SAME_NAME", &[]);
    }
    if channels.is_full(me) {
        return system_message("SMT_CHAT_CANT_JOIN_CHANNEL_IS_LIMIT", &[]);
    }
    channels.next_id += 1;
    let id = channels.next_id;
    channels.channels.insert(
        id,
        PrivateChannel {
            name: name.to_owned(),
            password,
            owner: me,
            members: Vec::new(),
        },
    );
    enter(online, me, id)
}

/// Takes `invited` into channel `id` of `me`, except those who `refuse`.
fn invite(
    online: &mut Online,
    me: i32,
    id: i32,
    invited: &[PrivateChannelMemberId],
    refuse: &HashSet<i32>,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    for player in invited.iter().map(|invited| invited.PlayerId as i32) {
        let channels = &online.private_channels;
        if player == me || channels.slot_of(player, id).is_some() {
            continue;
        }
        let Some(name) = online.players.get(&player).map(|it| it.name.clone()) else {
            continue;
        };
        if channels.channels[&id].members.len() >= MEMBERS {
            frames.extend(system_message("SMT_CHAT_CANT_JOIN_ENTRY_IS_LIMIT", &[])?);
            break;
        }
        if refuse.contains(&player) || channels.is_full(player) {
            let who = [("UserName", name.as_str())];
            frames.extend(system_message(
                "SMT_CHAT_CANT_INVITE_CHANNEL_IS_LIMIT",
                &who,
            )?);
            continue;
        }
        let joined = enter(online, player, id)?;
        tell(online, player, &joined);
    }
    Ok(frames)
}

/// Gives channel `id` of `me` a new password.
fn change_password(
    online: &mut Online,
    me: i32,
    id: i32,
    password: u16,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(channel) = online.private_channels.channels.get_mut(&id) else {
        return Ok(Vec::new());
    };
    if channel.owner != me {
        return system_message("SMT_CHAT_CANT_COMMAND_IS_UNAUTHORIZED", &[]);
    }
    if password > LAST_PASSWORD {
        return system_message("SMT_CHAT_PASSWORD_IS_FAIL", &[]);
    }
    if channel.password == password {
        return Ok(Vec::new());
    }
    channel.password = password;
    channel.says("SMT_CHAT_CHANGE_PASSWORD")
}

fn tell(online: &Online, player: i32, frames: &[Vec<u8>]) {
    if let Some(player) = online.players.get(&player) {
        for frame in frames {
            let _ = player.mailbox.try_send(frame.clone());
        }
    }
}

/// Puts `player` into channel `id` and tells the other members.
fn enter(online: &mut Online, player: i32, id: i32) -> io::Result<Vec<Vec<u8>>> {
    let who = online.players.get(&player);
    let who = who.map(|joined| joined.name.clone()).unwrap_or_default();
    let channels = &mut online.private_channels;
    if channels.slot_of(player, id).is_some() {
        return Ok(Vec::new());
    }
    let Some(channel) = channels.channels.get_mut(&id) else {
        return Ok(Vec::new());
    };
    if channel.members.len() >= MEMBERS {
        return system_message("SMT_CHAT_CANT_JOIN_ENTRY_IS_LIMIT", &[]);
    }
    let slots = channels.slots.entry(player).or_default();
    let Some(index) = slots.iter().position(Option::is_none) else {
        return system_message("SMT_CHAT_CANT_JOIN_CHANNEL_IS_LIMIT", &[]);
    };
    slots[index] = Some(id);
    let others = channel.ids();
    channel.members.push(Member {
        id: player,
        name: who.clone(),
    });
    let name = channel.name.clone();
    notify(online, &others, id, NOTICE_ENTER, &who);
    Ok(vec![
        S_JOIN_PRIVATE_CHANNEL {
            Index: index as i32,
            ChannelId: id,
            Name: name,
            Unk: Vec::new(),
        }
        .encode()?,
    ])
}

/// Takes `player` out of channel `id`; an empty channel closes and a departed owner hands
/// the channel to the next member.
fn leave(online: &mut Online, player: i32, id: i32) {
    let channels = &mut online.private_channels;
    if let Some(slot) = channels
        .slots
        .get_mut(&player)
        .and_then(|slots| slots.iter_mut().find(|slot| **slot == Some(id)))
    {
        *slot = None;
    }
    let Some(channel) = channels.channels.get_mut(&id) else {
        return;
    };
    let place = channel
        .members
        .iter()
        .position(|member| member.id == player);
    let Some(gone) = place.map(|place| channel.members.remove(place)) else {
        return;
    };
    let Some(first) = channel.members.first().cloned() else {
        channels.channels.remove(&id);
        return;
    };
    let chief = (channel.owner == player).then_some(first);
    if let Some(chief) = &chief {
        channel.owner = chief.id;
    }
    let others = channel.ids();
    notify(online, &others, id, NOTICE_EXIT, &gone.name);
    if let Some(chief) = chief {
        notify(online, &others, id, NOTICE_CHIEF, &chief.name);
    }
}

fn notify(online: &Online, members: &[i32], id: i32, event: u32, name: &str) {
    let Ok(frame) = (S_PRIVATE_CHANNEL_NOTICE {
        ChannelId: id,
        Event: event,
        Name: name.to_owned(),
    })
    .encode() else {
        return;
    };
    for member in members.iter().filter_map(|id| online.players.get(id)) {
        let _ = member.mailbox.try_send(frame.clone());
    }
}

/// Who logs out leaves every private channel.
pub fn leave_all(online: &mut Online, player: i32) {
    let joined = online.private_channels.slots.remove(&player);
    for id in joined.into_iter().flatten().flatten() {
        leave(online, player, id);
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc;

    use super::*;
    use crate::handlers::peers::tests::player;

    #[test]
    fn a_private_channel_holds_a_hundred_members() {
        let (mailbox, _keep) = mpsc::channel(1);
        let mut online = Online::default();
        for id in 1..=101 {
            online.players.insert(id, player(id, mailbox.clone()));
        }
        create(&mut online, 1, "raid", 1234).unwrap();
        for id in 2..=101 {
            enter(&mut online, id, 1).unwrap();
        }
        let members = |online: &Online| online.private_channels.channels[&1].members.len();
        assert_eq!(members(&online), 100);
        assert_eq!(online.private_channels.slot_of(101, 1), None);

        // A free place lets the next one in.
        leave(&mut online, 50, 1);
        enter(&mut online, 101, 1).unwrap();
        assert_eq!(members(&online), 100);
        assert_eq!(online.private_channels.slot_of(101, 1), Some(0));

        // Whoever comes after the owner takes over, and the last one closes the channel.
        leave(&mut online, 1, 1);
        assert_eq!(online.private_channels.channels[&1].owner, 2);
        for id in 2..=101 {
            leave_all(&mut online, id);
        }
        assert!(online.private_channels.channels.is_empty());
        assert!(
            online
                .private_channels
                .slots
                .values()
                .flatten()
                .all(Option::is_none)
        );
    }

    #[test]
    fn a_player_makes_no_more_channels_than_it_can_hold() {
        let (mailbox, _keep) = mpsc::channel(1);
        let mut online = Online::default();
        online.players.insert(1, player(1, mailbox));
        for number in 0..20 {
            create(&mut online, 1, &format!("ch{number}"), 0).unwrap();
        }
        assert_eq!(online.private_channels.channels.len(), SLOTS);
        for bad in ["", "a", "ninechars", "<b>", "a\u{200B}b", "a\nb"] {
            assert!(!is_channel_name(bad), "{bad:?}");
        }
    }
}
