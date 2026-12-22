// SPDX-License-Identifier: AGPL-3.0-only
//! World channels and private chat channels. The emulator runs one channel per zone, so the
//! channel list shows it with a density from the zone's population and switching to it is
//! cancelled. Private channels are password-protected chat rooms: a player holds up to eight,
//! which chat on channels 11 to 18, and a channel holds up to 100 members. Layouts follow tera-data.

use std::{collections::HashMap, io};

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    online::{Online, Players},
    social::system_chat,
    world::Visit,
};

/// Chat channels of the eight private channel slots.
pub const FIRST_CHAT: u32 = 11;
pub const LAST_CHAT: u32 = 18;
const SLOTS: usize = 8;
/// Members a private channel holds.
const MEMBERS: usize = 100;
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
    members: Vec<i32>,
}

impl PrivateChannels {
    /// The members of the channel in `owner`'s slot `index`.
    pub fn members_at(&self, player: i32, index: usize) -> Vec<i32> {
        self.slots
            .get(&player)
            .and_then(|slots| slots.get(index).copied().flatten())
            .and_then(|id| self.channels.get(&id))
            .map(|channel| channel.members.clone())
            .unwrap_or_default()
    }

    fn by_name(&self, name: &str) -> Option<i32> {
        self.channels
            .iter()
            .find(|(_, channel)| channel.name.eq_ignore_ascii_case(name))
            .map(|(&id, _)| id)
    }

    fn slot_of(&self, player: i32, channel: i32) -> Option<usize> {
        self.slots
            .get(&player)?
            .iter()
            .position(|slot| *slot == Some(channel))
    }
}

pub fn dispatch(
    players: &Players,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let me = visit.character().Id;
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
            if online.private_channels.by_name(&request.Name).is_some() {
                return system_chat("A private channel with that name already exists.");
            }
            let frames = join(&mut online, me, &request.Name, request.Password)?;
            if let Some(channel) = online.private_channels.by_name(&request.Name) {
                for invited in request.Members {
                    let invited = invited.PlayerId as i32;
                    if invited != me && online.players.contains_key(&invited) {
                        let joined = enter(&mut online, invited, channel)?;
                        if let Some(player) = online.players.get(&invited) {
                            for frame in joined {
                                let _ = player.mailbox.try_send(frame);
                            }
                        }
                    }
                }
            }
            Ok(frames)
        }
        opcode::C_JOIN_PRIVATE_CHANNEL => {
            let request = C_JOIN_PRIVATE_CHANNEL::decode(packet)?;
            join(&mut online, me, &request.Name, request.Password)
        }
        opcode::C_EDIT_PRIVATE_CHANNEL => {
            let request = C_EDIT_PRIVATE_CHANNEL::decode(packet)?;
            let Some(id) = online.private_channels.by_name(&request.Name) else {
                return Ok(Vec::new());
            };
            if let Some(channel) = online.private_channels.channels.get_mut(&id)
                && channel.owner == me
            {
                channel.password = request.Password;
            }
            Ok(Vec::new())
        }
        opcode::C_LEAVE_PRIVATE_CHANNEL => {
            let index = usize::from(C_LEAVE_PRIVATE_CHANNEL::decode(packet)?.Index);
            let Some(id) = online
                .private_channels
                .slots
                .get(&me)
                .and_then(|slots| slots.get(index).copied().flatten())
            else {
                return Ok(Vec::new());
            };
            leave(&mut online, me, id);
            Ok(vec![S_LEAVE_PRIVATE_CHANNEL { ChannelId: id }.encode()?])
        }
        opcode::C_REQUEST_PRIVATE_CHANNEL_INFO => {
            let id = C_REQUEST_PRIVATE_CHANNEL_INFO::decode(packet)?.ChannelId;
            let channel = online.private_channels.channels.get(&id);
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
                                .filter_map(|id| online.players.get(id))
                                .map(|player| PrivateChannelMemberName {
                                    Name: player.name.clone(),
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

/// Joins the channel called `name`, creating it with `password` when it does not exist.
fn join(online: &mut Online, me: i32, name: &str, password: u16) -> io::Result<Vec<Vec<u8>>> {
    let name = name.trim();
    if name.is_empty() {
        return Ok(Vec::new());
    }
    let id = match online.private_channels.by_name(name) {
        Some(id) => {
            if online.private_channels.channels[&id].password != password {
                return system_chat("Wrong private channel password.");
            }
            id
        }
        None => {
            let channels = &mut online.private_channels;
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
            id
        }
    };
    enter(online, me, id)
}

/// Puts `player` into channel `id` and tells the other members.
fn enter(online: &mut Online, player: i32, id: i32) -> io::Result<Vec<Vec<u8>>> {
    let channels = &mut online.private_channels;
    if channels.slot_of(player, id).is_some() {
        return Ok(Vec::new());
    }
    if channels
        .channels
        .get(&id)
        .is_none_or(|channel| channel.members.len() >= MEMBERS)
    {
        return system_chat("The private channel is full.");
    }
    let slots = channels.slots.entry(player).or_default();
    let Some(index) = slots.iter().position(Option::is_none) else {
        return system_chat("You are in too many private channels.");
    };
    slots[index] = Some(id);
    let Some(channel) = channels.channels.get_mut(&id) else {
        return Ok(Vec::new());
    };
    channel.members.push(player);
    let name = channel.name.clone();
    let others: Vec<i32> = channel
        .members
        .iter()
        .copied()
        .filter(|member| *member != player)
        .collect();
    let who = online
        .players
        .get(&player)
        .map(|joined| joined.name.clone())
        .unwrap_or_default();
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
    channel.members.retain(|member| *member != player);
    if channel.members.is_empty() {
        channels.channels.remove(&id);
        return;
    }
    let mut new_owner = None;
    if channel.owner == player {
        channel.owner = channel.members[0];
        new_owner = Some(channel.owner);
    }
    let others = channel.members.clone();
    let name_of = |id: i32| {
        online
            .players
            .get(&id)
            .map(|player| player.name.clone())
            .unwrap_or_default()
    };
    let who = name_of(player);
    let chief = new_owner.map(name_of);
    notify(online, &others, id, NOTICE_EXIT, &who);
    if let Some(chief) = chief {
        notify(online, &others, id, NOTICE_CHIEF, &chief);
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

/// A player leaving the world leaves every private channel.
pub fn leave_all(online: &mut Online, player: i32) {
    let joined: Vec<i32> = online
        .private_channels
        .slots
        .remove(&player)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    online.private_channels.slots.insert(player, [None; SLOTS]);
    for id in joined {
        leave(online, player, id);
    }
    online.private_channels.slots.remove(&player);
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
            join(&mut online, id, "raid", 1234).unwrap();
        }
        let members = |online: &Online| online.private_channels.channels[&1].members.len();
        assert_eq!(members(&online), 100);
        assert_eq!(online.private_channels.slot_of(101, 1), None);

        // A free place lets the next one in.
        leave(&mut online, 50, 1);
        join(&mut online, 101, "raid", 1234).unwrap();
        assert_eq!(members(&online), 100);
        assert_eq!(online.private_channels.slot_of(101, 1), Some(0));
    }
}
