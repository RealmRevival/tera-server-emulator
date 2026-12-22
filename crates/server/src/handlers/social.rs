// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, io};

use tera_database::{ContactList, Store};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    online::{Players, find_player},
    party::Parties,
    persistence::{Database, with_database},
    world::Visit,
};

/// Friend groups a character may have, and the longest group name and description kept
/// (emulator limits).
const FRIEND_GROUPS: u32 = 20;
const GROUP_NAME: usize = 32;
const DESCRIPTION: usize = 256;

fn shortened(text: &str, most: usize) -> String {
    text.trim().chars().take(most).collect()
}

/// The friend panel: the groups, the friends in them and who is online.
fn friend_list(db: &Store, players: &Players, owner: i32) -> io::Result<[Vec<u8>; 3]> {
    let rows = db
        .contacts(owner, ContactList::Friends)
        .map_err(io::Error::other)?;
    let groups = db.friend_groups(owner).map_err(io::Error::other)?;
    let members: HashMap<u32, u32> = db
        .friend_group_members(owner)
        .map_err(io::Error::other)?
        .into_iter()
        .collect();
    let (mut friends, mut states) = (Vec::new(), Vec::new());
    for row in rows {
        let mut entry = FriendEntry {
            Name: row.name.clone(),
            Id: row.id,
            Group: members.get(&row.id).map_or(0, |&group| group as i32),
            ..Default::default()
        };
        let mut state = FriendStateEntry {
            Name: row.name,
            Id: row.id,
            ..Default::default()
        };
        if let Some(player) = find_player(players, &entry.Name) {
            let shown = (player.level, player.race, player.class, player.gender);
            (entry.Level, entry.Race, entry.Class, entry.Gender) = shown;
            (state.Level, state.Race, state.Class, state.Gender) = shown;
            state.Status = 0;
        }
        friends.push(entry);
        states.push(state);
    }
    Ok([
        S_FRIEND_GROUP_LIST {
            Groups: groups
                .into_iter()
                .map(|(id, name)| FriendGroupEntry {
                    Name: name,
                    Id: id as i32,
                })
                .collect(),
        }
        .encode()?,
        S_FRIEND_LIST {
            Friends: friends,
            PersonalNote: db.description(owner).map_err(io::Error::other)?,
        }
        .encode()?,
        S_UPDATE_FRIEND_INFO { Friends: states }.encode()?,
    ])
}

fn block_list(db: &Store, players: &Players, owner: i32) -> io::Result<Vec<u8>> {
    let rows = db
        .contacts(owner, ContactList::Blocked)
        .map_err(io::Error::other)?;
    let block_list = rows
        .into_iter()
        .map(|row| {
            let player = find_player(players, &row.name);
            let mut entry = BlockedUserEntry {
                Id: row.id,
                Name: row.name,
                ..Default::default()
            };
            if let Some(player) = player {
                entry.Level = player.level;
                entry.Class = player.class;
            }
            entry
        })
        .collect();
    S_USER_BLOCK_LIST {
        BlockList: block_list,
    }
    .encode()
}

pub async fn initial_block_list(db: Database, players: Players, owner: i32) -> io::Result<Vec<u8>> {
    with_database(db, move |db| block_list(db, &players, owner)).await
}

pub async fn dispatch(
    db: Database,
    players: Players,
    visit: &Visit,
    code: u16,
    packet: Vec<u8>,
) -> io::Result<Vec<Vec<u8>>> {
    let character = visit.character();
    if code == opcode::C_WHISPER {
        return whisper(db, &players, visit, C_WHISPER::decode(&packet)?).await;
    }

    let owner = character.Id;
    let owner_name = character.Name.clone();
    with_database(db, move |db| {
        let mut replies = Vec::new();
        match code {
            opcode::C_UPDATE_FRIEND_INFO => replies.extend(friend_list(db, &players, owner)?),
            opcode::C_ADD_FRIEND => {
                let request = C_ADD_FRIEND::decode(&packet)?;
                let name = request.Name.trim();
                if name.is_empty() {
                    return Ok(replies);
                }
                let id = db
                    .add_contact(owner, ContactList::Friends, name)
                    .map_err(io::Error::other)?;
                let mut reply = S_ADD_FRIEND {
                    Name: name.into(),
                    Id: id,
                    ..Default::default()
                };
                if let Some(player) = find_player(&players, name) {
                    reply.Level = player.level as u32;
                    reply.Class = player.class as u32;
                    reply.Race = player.race as u32;
                    reply.Gender = player.gender as u32;
                }
                replies.push(reply.encode()?);
                replies.extend(friend_list(db, &players, owner)?);
            }
            opcode::C_DELETE_FRIEND => {
                let request = C_DELETE_FRIEND::decode(&packet)?;
                if db
                    .remove_contact(owner, ContactList::Friends, request.Id)
                    .map_err(io::Error::other)?
                {
                    replies.push(S_DELETE_FRIEND { Id: request.Id }.encode()?);
                    replies.extend(friend_list(db, &players, owner)?);
                }
            }
            opcode::C_ADD_FRIEND_GROUP => {
                let request = C_ADD_FRIEND_GROUP::decode(&packet)?;
                let name = shortened(&request.Name, GROUP_NAME);
                if name.is_empty() {
                    return Ok(replies);
                }
                let friends: Vec<u32> = request.Friends.iter().map(|entry| entry.Id).collect();
                db.add_friend_group(owner, &name, &friends, FRIEND_GROUPS)
                    .map_err(io::Error::other)?;
                replies.extend(friend_list(db, &players, owner)?);
            }
            opcode::C_EDIT_FRIEND_GROUP => {
                let request = C_EDIT_FRIEND_GROUP::decode(&packet)?;
                let moves: Vec<(u32, u32)> = request
                    .Friends
                    .iter()
                    .map(|entry| (entry.Friend, entry.Group))
                    .collect();
                let name = shortened(&request.Name, GROUP_NAME);
                db.edit_friend_group(owner, request.Id, &name, &moves)
                    .map_err(io::Error::other)?;
                replies.extend(friend_list(db, &players, owner)?);
            }
            opcode::C_DELETE_FRIEND_GROUP => {
                let request = C_DELETE_FRIEND_GROUP::decode(&packet)?;
                db.delete_friend_group(owner, request.Id)
                    .map_err(io::Error::other)?;
                replies.extend(friend_list(db, &players, owner)?);
            }
            opcode::C_UPDATE_MY_DESCRIPTION => {
                let request = C_UPDATE_MY_DESCRIPTION::decode(&packet)?;
                let text = shortened(&request.Text, DESCRIPTION);
                db.set_description(owner, &text).map_err(io::Error::other)?;
                replies.push(S_MY_DESCRIPTION { Text: text }.encode()?);
            }
            opcode::C_BLOCK_USER => {
                let request = C_BLOCK_USER::decode(&packet)?;
                let name = request.Name.trim();
                if !name.is_empty() && !name.eq_ignore_ascii_case(&owner_name) {
                    db.add_contact(owner, ContactList::Blocked, name)
                        .map_err(io::Error::other)?;
                    replies.push(block_list(db, &players, owner)?);
                }
            }
            opcode::C_REMOVE_BLOCKED_USER => {
                let request = C_REMOVE_BLOCKED_USER::decode(&packet)?;
                db.remove_contact(owner, ContactList::Blocked, request.PlayerId)
                    .map_err(io::Error::other)?;
                replies.push(block_list(db, &players, owner)?);
            }
            _ => {}
        }
        Ok(replies)
    })
    .await
}

async fn whisper(
    db: Database,
    players: &Players,
    visit: &Visit,
    request: C_WHISPER,
) -> io::Result<Vec<Vec<u8>>> {
    let character = visit.character();
    let Some(recipient) = find_player(players, request.Target.trim()) else {
        return system_message("SMT_GENERAL_NOT_IN_THE_WORLD", &[]);
    };

    let self_message = character.Id == recipient.id;
    if !self_message {
        let sender = character.Name.clone();
        let recipient_id = recipient.id;
        let blocked = with_database(db, move |db| {
            db.blocks(recipient_id, &sender).map_err(io::Error::other)
        })
        .await?;
        if blocked {
            return system_message("SMT_FRIEND_BLOCKED_USER", &[]);
        }
    }

    let wire = S_WHISPER {
        Name: character.Name.clone(),
        Recipient: recipient.name,
        Message: request.Message,
        GameId: visit.game_id(),
        ..Default::default()
    }
    .encode()?;
    if !self_message && recipient.mailbox.try_send(wire.clone()).is_err() {
        return system_chat("The message could not be delivered.");
    }
    Ok(vec![wire])
}

/// A native GF system message (`SMT_*` name with its `{parameter}` values), localized and
/// styled by the client.
pub fn system_message(name: &str, params: &[(&str, &str)]) -> io::Result<Vec<Vec<u8>>> {
    Ok(vec![
        S_SYSTEM_MESSAGE {
            Message: tera_protocol::sysmsg::format(name, params),
        }
        .encode()?,
    ])
}

pub fn system_chat(message: &str) -> io::Result<Vec<Vec<u8>>> {
    Ok(vec![system_chat_frame(message)?])
}

pub(crate) fn system_chat_frame(message: &str) -> io::Result<Vec<u8>> {
    S_CHAT {
        AuthorName: "System".into(),
        Message: format!("<FONT>{message}</FONT>"),
        IsGm: true,
        ..Default::default()
    }
    .encode()
}

pub fn plain_chat(message: &str) -> &str {
    let mut plain = message.trim_start();
    while plain.starts_with('<') {
        let Some((_, rest)) = plain.split_once('>') else {
            break;
        };
        plain = rest.trim_start();
    }
    plain = plain.trim_end();
    while let Some((text, tag)) = plain.rsplit_once("</")
        && tag.strip_suffix('>').is_some_and(|name| {
            !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
    {
        plain = text.trim_end();
    }
    plain
}

pub fn chat(
    players: &Players,
    parties: &Parties,
    visit: &Visit,
    request: C_CHAT,
) -> io::Result<Vec<Vec<u8>>> {
    let plain = plain_chat(&request.Message);
    if plain.starts_with(['/', '!']) {
        return Ok(Vec::new());
    }
    let owner = visit.character();
    let wire = S_CHAT {
        AuthorName: owner.Name.clone(),
        Message: request.Message,
        Channel: request.Channel,
        GameId: visit.game_id(),
        ..Default::default()
    }
    .encode()?;

    match request.Channel {
        channel @ crate::channels::FIRST_CHAT..=crate::channels::LAST_CHAT => {
            let registry = players.lock();
            let members = registry
                .private_channels
                .members_at(owner.Id, (channel - crate::channels::FIRST_CHAT) as usize);
            for online in members
                .iter()
                .filter(|id| **id != owner.Id)
                .filter_map(|id| registry.players.get(id))
            {
                let _ = online.mailbox.try_send(wire.clone());
            }
        }
        1 | 32 => {
            let parties = parties.lock();
            let members = parties.members(owner.Id);
            if members.is_empty() {
                return system_message("SMT_CHAT_CANT_INPUT_PARTY", &[]);
            }
            for online in members.iter().filter(|member| member.id != owner.Id) {
                let _ = online.mailbox.try_send(wire.clone());
            }
        }
        2 => {
            let mut registry = players.lock();
            let Some(guild) = registry.guilds.tag(owner.Id).map(|tag| tag.guild) else {
                return system_message("SMT_CHAT_CANT_INPUT_GUILD", &[]);
            };
            registry
                .guilds
                .tell_guild(guild, std::slice::from_ref(&wire), Some(owner.Id));
        }
        channel => {
            let registry = players.lock();
            let Some(sender) = registry.players.get(&owner.Id) else {
                return Ok(Vec::new());
            };
            for online in registry.players.values().filter(|player| {
                player.id != owner.Id
                    && (matches!(channel, 4 | 20 | 27) || registry.same_space(sender, player))
            }) {
                let _ = online.mailbox.try_send(wire.clone());
            }
        }
    }
    Ok(vec![wire])
}
