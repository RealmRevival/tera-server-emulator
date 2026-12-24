// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, io, sync::Arc, time::Duration};

use tera_database::{AskFriend, Contact, EndedFriend, FriendKind, FriendLimits, Peer, Store};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    handlers::text::{fitted, plain_line, shortened},
    inventory,
    online::{Players, find_player},
    party::Parties,
    persistence::{Database, with_database},
    session::ServerContext,
    world::{ItemCooldown, StackRef, Visit},
};

/// Friend groups a character may have (GF `SMT_FRIEND_GROUP_OVER`), and the longest group name
/// and description kept (emulator limits), in UTF-16 units.
const FRIEND_GROUPS: u32 = 10;
const GROUP_NAME: usize = 32;
const DESCRIPTION: usize = 256;
/// The longest introduction and note about a blocked player (emulator limits).
const INTRODUCTION: usize = 200;
const BLOCK_NOTE: usize = 200;
/// How many players somebody can block (GF `SMT_BANLIST_MAX_USER`).
const BLOCKS: usize = 120;
/// The states a player can show to friends; [`HIDDEN`] looks like being offline.
const STATES: std::ops::Range<i32> = 0..4;
const HIDDEN: i32 = 2;
/// The chat channel of megaphones, and the letters of a line (GF, text of the item).
const MEGAPHONE: u32 = 213;
const MEGAPHONE_LINE: usize = 50;
/// Entries of a friend list, requests included, and requests to the same player per day (GF
/// `SMT_FRIEND_OVER_TRIED`).
const FRIENDS: FriendLimits = FriendLimits {
    entries: 100,
    asks: 3,
};
/// Longest message of a friend request and note about a friend, in UTF-16 units.
const FRIEND_MEMO: usize = 20;

fn is_memo(text: &str) -> bool {
    text.encode_utf16().count() <= FRIEND_MEMO
}

fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| (elapsed.as_secs() / 86_400) as i64)
}

/// The friend panel: the groups, the friends in them and who is online. Open requests tell
/// nothing about the other player but the name.
fn friend_list(db: &Store, players: &Players, owner: i32) -> io::Result<[Vec<u8>; 3]> {
    let rows = db.friends(owner).map_err(io::Error::other)?;
    let groups = db.friend_groups(owner).map_err(io::Error::other)?;
    let members: HashMap<u32, u32> = db
        .friend_group_members(owner)
        .map_err(io::Error::other)?
        .into_iter()
        .collect();
    let own = db.introduction(owner).map_err(io::Error::other)?;
    let own = shortened(&own, INTRODUCTION);
    let cut_notes = |friend: &mut FriendEntry| {
        friend.MyNote = shortened(&friend.MyNote, FRIEND_MEMO);
        friend.TheirNote = shortened(&friend.TheirNote, FRIEND_MEMO);
    };
    let (mut friends, mut states) = (Vec::new(), Vec::new());
    for row in rows {
        let mut entry = FriendEntry {
            Name: row.name.clone(),
            MyNote: row.memo,
            Id: row.id,
            Type: row.kind as u32,
            Group: members.get(&row.id).map_or(0, |&group| group as i32),
            ..Default::default()
        };
        let mut state = FriendStateEntry {
            Name: row.name,
            Id: row.id,
            ..Default::default()
        };
        if row.shown {
            entry.TheirNote = row.introduction;
        }
        if row.shown
            && let Some(player) = find_player(players, &entry.Name)
        {
            let shown = (player.level, player.race, player.class, player.gender);
            (entry.Level, entry.Race, entry.Class, entry.Gender) = shown;
            (state.Level, state.Race, state.Class, state.Gender) = shown;
            let presence = players.lock().presence.get(&player.id).copied();
            let presence = presence.unwrap_or_default();
            state.Status = presence.state;
            if presence.state != HIDDEN {
                [state.WorldId, state.GuardId, state.SectionId] = presence.section;
            }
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
        fitted(friends, cut_notes, |friends| {
            S_FRIEND_LIST {
                Friends: friends,
                PersonalNote: own.clone(),
            }
            .encode()
        })?,
        S_UPDATE_FRIEND_INFO { Friends: states }.encode()?,
    ])
}

/// Sends `frames` and the fresh friend panel to `peer` when they are online.
fn tell_friend(
    db: &Store,
    players: &Players,
    peer: &Peer,
    mut frames: Vec<Vec<u8>>,
) -> io::Result<()> {
    if let Some(online) = find_player(players, &peer.name) {
        frames.extend(friend_list(db, players, peer.character)?);
        for frame in frames {
            let _ = online.mailbox.try_send(frame);
        }
    }
    Ok(())
}

/// Tells the friends who are online what `owner` writes about themselves now.
fn tell_introduction(db: &Store, players: &Players, owner: i32, text: &str) -> io::Result<()> {
    for (friend, id) in db.shown_to(owner).map_err(io::Error::other)? {
        if let Some(online) = find_player(players, &friend) {
            let news = S_CHANGE_FRIEND_PROFILE {
                Text: text.into(),
                Id: id,
            };
            let _ = online.mailbox.try_send(news.encode()?);
        }
    }
    Ok(())
}

/// Shows the friends who are online what `owner` does now.
fn tell_state(db: &Store, players: &Players, owner: i32, state: i32) -> io::Result<()> {
    for (friend, id) in db.shown_to(owner).map_err(io::Error::other)? {
        if let Some(online) = find_player(players, &friend) {
            let news = S_CHANGE_FRIEND_STATE {
                Id: id,
                State: state,
            };
            let _ = online.mailbox.try_send(news.encode()?);
        }
    }
    Ok(())
}

/// The character `renamed` has a new name: whoever lists it reads it at once.
pub(crate) async fn renamed(ctx: &ServerContext, renamed: i32) -> io::Result<()> {
    let players = ctx.players.clone();
    with_database(ctx.db.clone(), move |db| {
        let name = db.character_name(renamed).map_err(io::Error::other)?;
        let [friends, blockers] = db
            .who_lists(&name.unwrap_or_default())
            .map_err(io::Error::other)?;
        let mailbox = |id: i32| {
            let online = players.lock();
            online.players.get(&id).map(|player| player.mailbox.clone())
        };
        for friend in friends {
            if let Some(mailbox) = mailbox(friend) {
                for frame in friend_list(db, &players, friend)? {
                    let _ = mailbox.try_send(frame);
                }
            }
        }
        for blocker in blockers {
            if let Some(mailbox) = mailbox(blocker) {
                let _ = mailbox.try_send(block_list(db, &players, blocker)?);
            }
        }
        Ok(())
    })
    .await
}

/// `owner` asks for a friendship. The client shows both sides the open request from its kind in
/// the list; GF has no text for more than that.
fn ask_friend(
    db: &mut Store,
    players: &Players,
    (owner, owner_name): (i32, &str),
    request: &C_ADD_FRIEND,
) -> io::Result<Vec<Vec<u8>>> {
    let name = request.Name.trim();
    if name.is_empty() || !is_memo(&request.Message) {
        return Ok(Vec::new());
    }
    let asked = db
        .ask_friend(owner, name, &request.Message, &FRIENDS, today())
        .map_err(io::Error::other)?;
    let (refusal, about) = match &asked {
        AskFriend::Asked(peer) => {
            tell_friend(db, players, peer, Vec::new())?;
            return Ok(friend_list(db, players, owner)?.into());
        }
        AskFriend::Friends(peer) => return befriended(db, players, (owner, owner_name), peer),
        AskFriend::NoSuchPlayer => ("SMT_FRIEND_NOT_EXIST_USER", None),
        AskFriend::InvalidTarget => ("SMT_FRIEND_INVALID_TARGET", None),
        AskFriend::ListFull => ("SMT_FRIEND_LIST_IS_FULL", None),
        AskFriend::TheirListFull => ("SMT_TARGET_FRIEND_LIST_IS_FULL", None),
        AskFriend::AlreadyListed => ("SMT_FRIEND_ALREADY_EXIST", None),
        AskFriend::TooOften => ("SMT_FRIEND_OVER_TRIED", None),
        AskFriend::BlockedByYou(name) => ("SMT_FRIEND_CANT_INVITE_IS_BAN_USER", Some(name)),
        AskFriend::BlockedByThem(name) => ("SMT_FRIEND_BLOCKED_USER", Some(name)),
    };
    let params: Vec<_> = about
        .iter()
        .map(|name| ("UserName", name.as_str()))
        .collect();
    system_message(refusal, &params)
}

/// Tells both sides that they are friends now.
fn befriended(
    db: &Store,
    players: &Players,
    (owner, owner_name): (i32, &str),
    peer: &Peer,
) -> io::Result<Vec<Vec<u8>>> {
    let notice = system_message("SMT_FRIEND_SOMEONE_ADDED_ME", &[("UserName", owner_name)])?;
    tell_friend(db, players, peer, notice)?;
    let mut replies = system_message("SMT_FRIEND_ADD_SUCCESS", &[("UserName", &peer.name)])?;
    replies.extend(friend_list(db, players, owner)?);
    Ok(replies)
}

/// Takes an ended friendship or request off both lists.
fn friend_ended(
    db: &Store,
    players: &Players,
    owner: i32,
    ended: &EndedFriend,
) -> io::Result<Vec<Vec<u8>>> {
    if let Some((peer, id)) = &ended.peer {
        let removed = S_DELETE_FRIEND { Id: *id }.encode()?;
        tell_friend(db, players, peer, vec![removed])?;
    }
    let Some(id) = ended.id else {
        return Ok(Vec::new());
    };
    let mut replies = vec![S_DELETE_FRIEND { Id: id }.encode()?];
    replies.extend(friend_list(db, players, owner)?);
    Ok(replies)
}

fn blocked_entry(players: &Players, row: Contact) -> BlockedUserEntry {
    let player = find_player(players, &row.name);
    let mut entry = BlockedUserEntry {
        Id: row.id,
        Name: row.name,
        MyNote: row.memo,
        ..Default::default()
    };
    if let Some(player) = player {
        entry.Level = player.level;
        entry.Class = player.class;
    }
    entry
}

/// Adds the player called `name` to those whom `owner` blocks.
fn block(
    db: &mut Store,
    players: &Players,
    owner: i32,
    request: &C_BLOCK_USER,
) -> io::Result<Vec<Vec<u8>>> {
    let name = request.Name.trim();
    let known = db.character_named(name).map_err(io::Error::other)?;
    if known.is_none() {
        return system_message("SMT_FRIEND_NOT_EXIST_USER", &[]);
    }
    let same = |row: &Contact| row.name.eq_ignore_ascii_case(name);
    let blocked = db.blocked_users(owner).map_err(io::Error::other)?;
    if blocked.iter().any(same) {
        return system_message("SMT_BANLIST_CANT_REG_ALREADY_USERNAME", &[]);
    }
    if blocked.len() >= BLOCKS {
        return system_message("SMT_BANLIST_MAX_USER", &[]);
    }
    let mut replies = Vec::new();
    if let Some(ended) = db.block_user(owner, name).map_err(io::Error::other)? {
        replies.extend(friend_ended(db, players, owner, &ended)?);
    }
    let blocked = db.blocked_users(owner).map_err(io::Error::other)?;
    if let Some(row) = blocked.into_iter().find(same) {
        let row = blocked_entry(players, row);
        let added = S_ADD_BLOCKED_USER {
            Name: row.Name,
            MyNote: row.MyNote,
            Id: row.Id,
            ServerId: request.ServerId,
            Level: row.Level,
            Class: row.Class,
        };
        replies.push(added.encode()?);
    }
    Ok(replies)
}

fn block_list(db: &Store, players: &Players, owner: i32) -> io::Result<Vec<u8>> {
    let rows = db.blocked_users(owner).map_err(io::Error::other)?;
    let rows = rows.into_iter().map(|row| blocked_entry(players, row));
    let block_list = rows.collect();
    let cut = |entry: &mut BlockedUserEntry| {
        entry.Name = shortened(&entry.Name, FRIEND_MEMO);
        entry.MyNote = shortened(&entry.MyNote, FRIEND_MEMO);
    };
    fitted(block_list, cut, |list| {
        S_USER_BLOCK_LIST { BlockList: list }.encode()
    })
}

pub async fn initial_block_list(db: Database, players: Players, owner: i32) -> io::Result<Vec<u8>> {
    with_database(db, move |db| block_list(db, &players, owner)).await
}

/// Without `tells_friends` those who are online see a new introduction or state only when they ask
/// again.
pub async fn dispatch(
    db: Database,
    players: Players,
    visit: &Visit,
    code: u16,
    packet: Vec<u8>,
    tells_friends: bool,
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
                replies.extend(ask_friend(db, &players, (owner, &owner_name), &request)?);
            }
            opcode::C_ACCEPT_FRIEND => {
                let request = C_ACCEPT_FRIEND::decode(&packet)?;
                if let Some(peer) = db
                    .accept_friend(owner, &request.Name)
                    .map_err(io::Error::other)?
                {
                    replies.extend(befriended(db, &players, (owner, &owner_name), &peer)?);
                }
            }
            opcode::C_CHANGE_FRIEND_MEMO => {
                let request = C_CHANGE_FRIEND_MEMO::decode(&packet)?;
                if is_memo(&request.Memo)
                    && db
                        .set_friend_memo(owner, request.Id, &request.Memo)
                        .map_err(io::Error::other)?
                {
                    let result = S_RESULT_CHANGE_FRIEND_MEMO {
                        Memo: request.Memo,
                        Id: request.Id,
                    };
                    replies.push(result.encode()?);
                }
            }
            opcode::C_DELETE_FRIEND => {
                let request = C_DELETE_FRIEND::decode(&packet)?;
                if let Some(ended) = db.end_friend(owner, request.Id).map_err(io::Error::other)? {
                    replies.extend(friend_ended(db, &players, owner, &ended)?);
                    if ended.kind == FriendKind::Friends {
                        let name = [("UserName", ended.name.as_str())];
                        replies.extend(system_message("SMT_FRIEND_DELETE_SUCCESS", &name)?);
                    }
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
            opcode::C_CHANGE_MY_PROFILE => {
                let request = C_CHANGE_MY_PROFILE::decode(&packet)?;
                let text = shortened(&request.Text, INTRODUCTION);
                db.set_introduction(owner, &text)
                    .map_err(io::Error::other)?;
                if tells_friends {
                    tell_introduction(db, &players, owner, &text)?;
                }
                replies.push(S_RESULT_CHANGE_MY_PROFILE { Text: text }.encode()?);
            }
            opcode::C_CHANGE_MY_STATE => {
                let state = C_CHANGE_MY_STATE::decode(&packet)?.State;
                if STATES.contains(&state) {
                    let mut online = players.lock();
                    online.presence.entry(owner).or_default().state = state;
                    drop(online);
                    if tells_friends {
                        tell_state(db, &players, owner, state)?;
                    }
                }
            }
            opcode::C_EDIT_BLOCKED_USER_MEMO => {
                let request = C_EDIT_BLOCKED_USER_MEMO::decode(&packet)?;
                let memo = shortened(&request.Memo, BLOCK_NOTE);
                db.set_block_memo(owner, request.Id, &memo)
                    .map_err(io::Error::other)?;
            }
            opcode::C_BLOCK_USER => {
                let request = C_BLOCK_USER::decode(&packet)?;
                let name = request.Name.trim();
                if !name.is_empty() && !name.eq_ignore_ascii_case(&owner_name) {
                    replies.extend(block(db, &players, owner, &request)?);
                }
            }
            opcode::C_REMOVE_BLOCKED_USER => {
                let request = C_REMOVE_BLOCKED_USER::decode(&packet)?;
                if db
                    .unblock_user(owner, request.PlayerId)
                    .map_err(io::Error::other)?
                {
                    let removed = S_REMOVE_BLOCKED_USER {
                        Id: request.PlayerId,
                        ServerId: request.ServerId,
                    };
                    replies.push(removed.encode()?);
                }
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

    if !self_message {
        let author = (character.Id, character.Name.as_str());
        let mut online = players.lock();
        online.keep_links(author, &request.Message, &[recipient.id]);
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
        return system_message("SMT_OPPONENT_NO_EXIST", &[]);
    }
    Ok(vec![wire])
}

/// `C_REQUEST_MEGAPHONE`: a line for everybody who plays, but not for those who block its author.
/// One megaphone is used up.
pub async fn megaphone(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
    visit: &mut Visit,
    request: C_REQUEST_MEGAPHONE,
) -> io::Result<Vec<Vec<u8>>> {
    let line = plain_line(plain_chat(&request.Message));
    if line.is_empty() {
        return Ok(Vec::new());
    }
    if line.encode_utf16().count() > MEGAPHONE_LINE {
        let most = [("length", &*MEGAPHONE_LINE.to_string())];
        return system_message("SMT_CHAT_CANT_INPUT_MEGAPHONE", &most);
    }
    let (owner, author, instance) = (
        visit.character().Id,
        visit.character().Name.clone(),
        request.DbId,
    );
    let held = with_database(db.clone(), move |db| {
        db.item(owner, instance).map_err(io::Error::other)
    });
    let held = held.await?.filter(|item| item.position.container.is_bag());
    let kind = held.and_then(|item| Some((item.template, tera_assets::megaphone(item.template)?)));
    let Some((item, pause)) = kind else {
        return system_message("SMT_CHAT_CANT_USE_MEGAPHONE_AMOUNT", &[]);
    };
    let stack = StackRef::new(instance, item);
    if visit.contracts.holds(stack) || players.lock().offers(owner, stack) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    // All kinds share the pause.
    let cooldown = ItemCooldown::Item(0);
    if !visit.item_ready(cooldown) {
        return system_message("SMT_CHAT_CANT_USE_MEGAPHONE_COOLTIME", &[]);
    }
    let name = author.clone();
    let (used, deaf) = with_database(db.clone(), move |db| {
        let used = db
            .use_up_item(owner, instance, item)
            .map_err(io::Error::other)?;
        Ok((used, db.blocked_by(&name).map_err(io::Error::other)?))
    })
    .await?;
    if !used {
        return system_message("SMT_CHAT_CANT_USE_MEGAPHONE_AMOUNT", &[]);
    }
    visit.start_item_cooldown(cooldown, Duration::from_secs(pause));
    let wire = S_CHAT {
        AuthorName: author,
        Message: format!("<FONT>{line}</FONT>"),
        Channel: MEGAPHONE,
        GameId: visit.game_id(),
        ..Default::default()
    }
    .encode()?;
    for reader in players.lock().players.values() {
        if reader.id != owner && !deaf.contains(&reader.id) {
            let _ = reader.mailbox.try_send(wire.clone());
        }
    }
    let cooldown = S_START_COOLTIME_ITEM {
        ItemId: item,
        Cooldown: pause as i32,
    };
    let mut frames = vec![wire, cooldown.encode()?];
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

/// What the client calls a quest in a message or on a button, in its own language: the first
/// text of the quest in `StrSheet_Quest`.
pub fn quest_name(quest: i32) -> String {
    // The one quest whose texts are numbered otherwise.
    const DIVER: i32 = 18_119;
    if quest == DIVER {
        return "@quest:1811901".to_owned();
    }
    format!("@quest:{quest}001")
}

/// A native message about one quest.
pub fn quest_message(name: &str, quest: i32) -> io::Result<Vec<Vec<u8>>> {
    system_message(name, &[("QuestName", &quest_name(quest))])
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
    let author = (owner.Id, owner.Name.as_str());
    let said = S_CHAT {
        AuthorName: owner.Name.clone(),
        Message: request.Message,
        Channel: request.Channel,
        GameId: visit.game_id(),
        ..Default::default()
    };
    let wire = said.encode()?;

    match request.Channel {
        channel @ crate::channels::FIRST_CHAT..=crate::channels::LAST_CHAT => {
            let mut registry = players.lock();
            let members = registry
                .private_channels
                .members_at(owner.Id, (channel - crate::channels::FIRST_CHAT) as usize);
            let others = members.into_iter().filter(|&id| id != owner.Id);
            let readers = Vec::from_iter(others);
            registry.say(author, &said.Message, &readers, &wire);
        }
        1 | 32 => {
            let others = {
                let parties = parties.lock();
                let members = parties.members(owner.Id);
                if members.is_empty() {
                    return system_message("SMT_CHAT_CANT_INPUT_PARTY", &[]);
                }
                let others = members.iter().filter(|member| member.id != owner.Id);
                Vec::from_iter(others.map(|member| (member.id, member.mailbox.clone())))
            };
            let readers = Vec::from_iter(others.iter().map(|&(id, _)| id));
            players.lock().keep_links(author, &said.Message, &readers);
            for (_, mailbox) in others {
                let _ = mailbox.try_send(wire.clone());
            }
        }
        2 => {
            let mut registry = players.lock();
            let Some(guild) = registry.guilds.tag(owner.Id).map(|tag| tag.guild) else {
                return system_message("SMT_CHAT_CANT_INPUT_GUILD", &[]);
            };
            let mut readers = registry.guilds.online_members(guild);
            readers.retain(|&id| id != owner.Id);
            registry.keep_links(author, &said.Message, &readers);
            for reader in readers {
                registry.guilds.tell(reader, std::slice::from_ref(&wire));
            }
        }
        channel => {
            let mut registry = players.lock();
            let Some(sender) = registry.players.get(&owner.Id) else {
                return Ok(Vec::new());
            };
            let hearers = registry.players.values().filter(|player| {
                player.id != owner.Id
                    && (matches!(channel, 4 | 20 | 27) || registry.same_space(sender, player))
            });
            let readers = Vec::from_iter(hearers.map(|player| player.id));
            registry.say(author, &said.Message, &readers, &wire);
        }
    }
    Ok(vec![wire])
}
