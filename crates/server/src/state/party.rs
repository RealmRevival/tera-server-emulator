// SPDX-License-Identifier: AGPL-3.0-only
//! Party membership, invitations, leader transfers, party chat, markers, and member state
//! replication (`S_PARTY_MEMBER_LIST`, `S_PARTY_MEMBER_STAT_UPDATE`, `S_PARTY_MARKER`).

use parking_lot::Mutex;

use std::{
    collections::HashMap,
    io,
    sync::Arc,
    time::{Duration, Instant},
};

use tera_protocol::{
    opcode,
    packets::*,
    wire::{Packet, Record},
};

use crate::{
    online::{Online, Player, Players, find_player},
    persistence::{Database, with_database},
    social::{system_chat, system_chat_frame, system_message},
};

const INVITE_TYPE: i32 = 4;
/// How often a member's map position reaches the party.
const POSITION_INTERVAL: Duration = Duration::from_secs(2);
const LIMIT: usize = 5;
const INVITE_DURATION: Duration = Duration::from_secs(30);

/// How a party shares its drops (`C_PARTY_LOOTING_METHOD`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LootRule {
    /// No rule chosen: the killer owns the drops.
    #[default]
    Killer,
    /// Free for all: every member in the space may loot at once.
    FreeForAll,
    /// Round robin: the drops go to the members in turn.
    RoundRobin,
}

#[derive(Default)]
pub struct Directory {
    groups: HashMap<u64, Vec<Player>>,
    /// The looting settings of each party, as the leader last sent them.
    looting: HashMap<u64, (C_PARTY_LOOTING_METHOD, usize)>,
    /// When each member's position last reached the party.
    positions_sent: HashMap<i32, Instant>,
    invites: HashMap<u32, Invitation>,
    next_id: u32,
    quest_shares: HashMap<i32, QuestShare>,
}

pub type Parties = Arc<Mutex<Directory>>;

struct Invitation {
    sender: Player,
    recipient: Player,
    expires: Instant,
}

struct QuestShare {
    group: u64,
    sender: i32,
    quest: i32,
    expires: Instant,
}

impl Directory {
    fn group(&self, player: i32) -> Option<u64> {
        self.groups.iter().find_map(|(&id, members)| {
            members
                .iter()
                .any(|member| member.id == player)
                .then_some(id)
        })
    }

    pub fn members(&self, player: i32) -> &[Player] {
        self.group(player).map_or(&[], |id| &self.groups[&id])
    }

    pub fn offer_quest(
        &mut self,
        online: &Online,
        sender: i32,
        quest: i32,
        title: &str,
    ) -> io::Result<usize> {
        let (Some(group), Some(sharer)) = (self.group(sender), online.players.get(&sender)) else {
            return Ok(0);
        };
        let now = Instant::now();
        self.quest_shares.retain(|_, share| share.expires > now);
        let escape = |text: &str| {
            text.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let name = escape(&sharer.name);
        let quest_name = if title.is_empty() {
            format!("Quest #{quest}")
        } else {
            escape(title)
        };
        let frame = system_chat_frame(&format!("{name} wants to share {quest_name}."))?;
        let mut delivered = 0;
        for member in &self.groups[&group] {
            if member.id != sender
                && let std::collections::hash_map::Entry::Vacant(slot) =
                    self.quest_shares.entry(member.id)
                && let Some(peer) = online.players.get(&member.id)
                && online.same_space(sharer, peer)
                && let Ok(permit) = peer.mailbox.try_reserve()
            {
                slot.insert(QuestShare {
                    group,
                    sender,
                    quest,
                    expires: now + INVITE_DURATION,
                });
                permit.send(frame.clone());
                delivered += 1;
            }
        }
        Ok(delivered)
    }

    /// Takes `recipient`'s pending quest offer, if it is still valid.
    pub fn take_quest_share(&mut self, online: &Online, recipient: i32) -> Option<(i32, i32)> {
        let share = self.quest_shares.remove(&recipient)?;
        let sender = online.players.get(&share.sender)?;
        let peer = online.players.get(&recipient)?;
        (Instant::now() < share.expires
            && self.group(recipient) == Some(share.group)
            && self.group(share.sender) == Some(share.group)
            && online.same_space(sender, peer))
        .then_some((share.quest, share.sender))
    }

    fn remove_quest_shares(&mut self, player: i32) {
        self.quest_shares
            .retain(|&recipient, share| recipient != player && share.sender != player);
    }

    fn can_add(&self, leader: i32, recipient: i32) -> bool {
        self.group(recipient).is_none()
            && self
                .group(leader)
                .is_none_or(|id| self.groups[&id][0].id == leader && self.groups[&id].len() < LIMIT)
    }

    fn invite(&mut self, sender: Player, recipient: Player) -> io::Result<Vec<Vec<u8>>> {
        if sender.id == recipient.id
            || sender.mailbox.is_closed()
            || recipient.mailbox.is_closed()
            || !self.can_add(sender.id, recipient.id)
        {
            return system_chat("The party invitation could not be sent.");
        }
        let now = Instant::now();
        self.invites.retain(|_, invite| {
            invite.expires > now
                && (invite.sender.id != sender.id || invite.recipient.id != recipient.id)
        });
        self.next_id += 1;
        let id = self.next_id;
        let request = S_REQUEST_CONTRACT {
            SenderId: sender.game_id(),
            RecipientId: recipient.game_id(),
            Type: INVITE_TYPE,
            Id: id as i32,
            ServerId: 2800,
            SenderName: sender.name.clone(),
            RecipientName: recipient.name.clone(),
            Data: vec![0; 4],
            Time: INVITE_DURATION.as_secs() as i32,
            ..Default::default()
        }
        .encode()?;
        let begin = S_BEGIN_THROUGH_ARBITER_CONTRACT {
            SenderName: sender.name.clone(),
            Type: INVITE_TYPE as u32,
            Id: id,
            ArbiterId: id,
            Data: vec![0; 4],
            ..Default::default()
        }
        .encode()?;
        let mailbox = recipient.mailbox.clone();
        if let Ok(permits) = mailbox.try_reserve_many(2) {
            for (permit, message) in permits.zip([request.clone(), begin]) {
                permit.send(message);
            }
            self.invites.insert(
                id,
                Invitation {
                    sender,
                    recipient,
                    expires: now + INVITE_DURATION,
                },
            );
            Ok(vec![
                S_REPLY_REQUEST_CONTRACT { Type: INVITE_TYPE }.encode()?,
                request,
            ])
        } else {
            system_chat("The party invitation could not be delivered.")
        }
    }

    fn respond(&mut self, player: i32, id: u32, accept: bool, arbiter: bool) -> io::Result<()> {
        if self
            .invites
            .get(&id)
            .is_none_or(|invite| invite.recipient.id != player)
        {
            return Ok(());
        }
        let invitation = self
            .invites
            .remove(&id)
            .expect("invitation belongs to recipient");
        let Invitation {
            sender,
            recipient,
            expires,
        } = invitation;
        let accepted = accept
            && Instant::now() < expires
            && !sender.mailbox.is_closed()
            && self.can_add(sender.id, recipient.id);

        if arbiter {
            send(
                &recipient,
                S_END_THROUGH_ARBITER_CONTRACT {
                    Type: INVITE_TYPE as u32,
                    Id: id,
                    Success: accepted,
                }
                .encode()?,
            );
        }
        if !accepted {
            return cancel_invite(&sender, &recipient, id);
        }

        let accepted = S_ACCEPT_CONTRACT {
            Type: INVITE_TYPE,
            Id: id as i32,
        }
        .encode()?;
        send(&sender, accepted.clone());
        send(&recipient, accepted);
        let group = self.group(sender.id).unwrap_or(u64::from(id));
        let members = self.groups.entry(group).or_insert_with(|| vec![sender]);
        members.push(recipient);
        publish(group, members)
    }

    pub fn update_vitals(&mut self, player: i32, vitals: &crate::vitals::Vitals) -> io::Result<()> {
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        let members = self.groups.get_mut(&id).unwrap();
        let member = members
            .iter_mut()
            .find(|member| member.id == player)
            .unwrap();
        let (hp_changed, mp_changed) = (member.hp != vitals.hp, member.mp != vitals.mp);
        member.hp = vitals.hp;
        member.mp = vitals.mp;
        let mut quick = Vec::new();
        if hp_changed {
            quick.push(
                S_PARTY_MEMBER_CHANGE_HP {
                    PlayerId: player as u32,
                    CurrentHp: vitals.hp,
                    MaxHp: vitals.max_hp,
                    ..Default::default()
                }
                .encode()?,
            );
        }
        if mp_changed {
            quick.push(
                S_PARTY_MEMBER_CHANGE_MP {
                    PlayerId: player as u32,
                    CurrentMp: vitals.mp,
                    MaxMp: vitals.max_mp,
                    ..Default::default()
                }
                .encode()?,
            );
        }
        for member in members.iter().filter(|member| member.id != player) {
            for frame in &quick {
                send(member, frame.clone());
            }
        }
        let member = members
            .iter_mut()
            .find(|member| member.id == player)
            .unwrap();
        let frame = S_PARTY_MEMBER_STAT_UPDATE {
            PlayerId: player as u32,
            CurHp: vitals.hp,
            CurMp: vitals.mp,
            MaxHp: vitals.max_hp,
            MaxMp: vitals.max_mp,
            Level: member.level as i16,
            ..Default::default()
        }
        .encode()?;
        for member in members {
            send(member, frame.clone());
        }
        Ok(())
    }

    /// Shows `player`'s active abnormalities (ID, remaining milliseconds) under their HP bar
    /// in the other members' party window.
    pub fn update_buffs(&mut self, player: i32, active: &[(u32, u64)]) -> io::Result<()> {
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        let frame = S_PARTY_MEMBER_BUFF_UPDATE {
            PlayerId: player as u32,
            Abnormalities: active
                .iter()
                .map(|&(id, remaining)| PartyMemberAbnormality {
                    Id: id,
                    Duration: i32::try_from(remaining).unwrap_or(i32::MAX),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
        .encode()?;
        for member in self.groups[&id].iter().filter(|member| member.id != player) {
            send(member, frame.clone());
        }
        Ok(())
    }

    /// Sends `player`'s position to the other members, at most every two seconds.
    pub fn update_position(&mut self, player: i32, zone: i32, xyz: [f32; 3]) -> io::Result<()> {
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        let now = Instant::now();
        if self
            .positions_sent
            .get(&player)
            .is_some_and(|sent| now.duration_since(*sent) < POSITION_INTERVAL)
        {
            return Ok(());
        }
        self.positions_sent.insert(player, now);
        let frame = S_PARTY_MEMBER_INTERVAL_POS_UPDATE {
            PlayerId: player as u32,
            X: xyz[0],
            Y: xyz[1],
            Z: xyz[2],
            Zone: zone,
            ..Default::default()
        }
        .encode()?;
        for member in self.groups[&id].iter().filter(|member| member.id != player) {
            send(member, frame.clone());
        }
        Ok(())
    }

    /// Who may pick up the drops of a kill by `killer` among `present` members of the space,
    /// by the party's looting rule.
    pub fn loot_owners(&mut self, killer: i32, present: &[i32]) -> Vec<i32> {
        let Some(id) = self.group(killer) else {
            return vec![killer];
        };
        let members: Vec<i32> = self.groups[&id]
            .iter()
            .map(|member| member.id)
            .filter(|member| present.contains(member) || *member == killer)
            .collect();
        let Some((settings, turn)) = self.looting.get_mut(&id) else {
            return vec![killer];
        };
        match rule_of(settings) {
            LootRule::Killer => vec![killer],
            LootRule::FreeForAll => members,
            LootRule::RoundRobin => {
                let owner = members[*turn % members.len()];
                *turn = turn.wrapping_add(1);
                vec![owner]
            }
        }
    }

    /// GM: forms a party of `leader` and `members` at once (`make_party`), leaving any
    /// earlier party first. Returns how many joined besides the leader.
    pub fn gm_make_party(&mut self, leader: Player, members: Vec<Player>) -> io::Result<usize> {
        self.leave(leader.id)?;
        let mut group = vec![leader];
        for member in members {
            if group.len() >= LIMIT || group.iter().any(|known| known.id == member.id) {
                continue;
            }
            self.leave(member.id)?;
            group.push(member);
        }
        let joined = group.len() - 1;
        if joined == 0 {
            return Ok(0);
        }
        self.next_id += 1;
        let id = u64::from(self.next_id) | (1 << 40);
        publish(id, &group)?;
        self.groups.insert(id, group);
        Ok(joined)
    }

    /// GM: `player` leaves their party (`leave_party`).
    pub fn gm_leave(&mut self, player: i32) -> io::Result<bool> {
        let member = self.group(player).is_some();
        self.leave(player)?;
        Ok(member)
    }

    /// GM: the leader kicks `target` (`kick_party`) or hands them the lead
    /// (`change_party_manager`).
    pub fn gm_manage(&mut self, leader: i32, target: i32, kick: bool) -> io::Result<bool> {
        let Some(id) = self.group(leader) else {
            return Ok(false);
        };
        if self.groups[&id][0].id != leader
            || !self.groups[&id].iter().any(|member| member.id == target)
        {
            return Ok(false);
        }
        let (code, body) = if kick {
            (
                opcode::C_BAN_PARTY_MEMBER,
                C_BAN_PARTY_MEMBER {
                    PlayerId: target as u32,
                    ..Default::default()
                }
                .encode()?,
            )
        } else {
            (
                opcode::C_CHANGE_PARTY_MANAGER,
                C_CHANGE_PARTY_MANAGER {
                    PlayerId: target as u32,
                    ..Default::default()
                }
                .encode()?,
            )
        };
        self.manage(code, leader, &body)?;
        Ok(true)
    }

    pub fn disconnect(&mut self, player: i32) {
        self.positions_sent.remove(&player);
        self.invites
            .retain(|_, invite| invite.sender.id != player && invite.recipient.id != player);
        if let Err(error) = self.leave(player) {
            tracing::warn!("Could not publish party update: {error}");
        }
    }

    fn leave(&mut self, player: i32) -> io::Result<()> {
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        self.remove_quest_shares(player);
        let members = self.groups.get_mut(&id).unwrap();
        let position = members
            .iter()
            .position(|member| member.id == player)
            .unwrap();
        let removed = members.remove(position);
        let left = S_LEAVE_PARTY_MEMBER {
            Name: removed.name.clone(),
            PlayerId: removed.id as u32,
            ..Default::default()
        }
        .encode()?;
        for member in members.iter() {
            send(member, left.clone());
        }
        publish_leave(&removed)?;
        if members.len() == 1 {
            self.looting.remove(&id);
            for member in self.groups.remove(&id).unwrap() {
                publish_leave(&member)?;
            }
        } else {
            publish(id, members)?;
        }
        Ok(())
    }

    fn manage(&mut self, code: u16, player: i32, packet: &[u8]) -> io::Result<()> {
        if code == opcode::C_LEAVE_PARTY {
            return self.leave(player);
        }
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        let members = &mut self.groups.get_mut(&id).unwrap();
        if members[0].id != player {
            return Ok(());
        }
        match code {
            opcode::C_DISMISS_PARTY => {
                self.quest_shares.retain(|_, share| share.group != id);
                self.looting.remove(&id);
                for member in self.groups.remove(&id).unwrap() {
                    publish_leave(&member)?;
                }
            }
            opcode::C_BAN_PARTY_MEMBER => {
                let target = C_BAN_PARTY_MEMBER::decode(packet)?.PlayerId as i32;
                if target != player
                    && let Some(banned) = members.iter().find(|member| member.id == target)
                {
                    let frame = S_BAN_PARTY_MEMBER {
                        Name: banned.name.clone(),
                        PlayerId: target as u32,
                        ..Default::default()
                    }
                    .encode()?;
                    for member in members.iter() {
                        send(member, frame.clone());
                    }
                    self.leave(target)?;
                }
            }
            opcode::C_PARTY_MARKER => {
                // Like the historical party view, the leader's markers reach every member.
                let frame = S_PARTY_MARKER {
                    Markers: C_PARTY_MARKER::decode(packet)?.Markers,
                }
                .encode()?;
                for member in members.iter() {
                    send(member, frame.clone());
                }
            }
            opcode::C_CHANGE_PARTY_MANAGER => {
                let target = C_CHANGE_PARTY_MANAGER::decode(packet)?.PlayerId as i32;
                if let Some(position) = members.iter().position(|member| member.id == target)
                    && position != 0
                {
                    let leader = members.remove(position);
                    let frame = S_CHANGE_PARTY_MANAGER {
                        Name: leader.name.clone(),
                        PlayerId: leader.id as u32,
                        ..Default::default()
                    }
                    .encode()?;
                    members.insert(0, leader);
                    for member in members.iter() {
                        send(member, frame.clone());
                    }
                    publish(id, members)?;
                }
            }
            opcode::C_PARTY_LOOTING_METHOD => {
                let settings = C_PARTY_LOOTING_METHOD::decode(packet)?;
                let frame = S_PARTY_LOOTING_METHOD {
                    MethodLoot: settings.MethodLoot,
                    RareGrade: settings.RareGrade,
                    MethodRare: settings.MethodRare,
                    RareEquipment: settings.RareEquipment,
                    RareClass: settings.RareClass,
                    MethodBound: settings.MethodBound,
                    NoCombat: settings.NoCombat,
                }
                .encode()?;
                for member in members.iter() {
                    send(member, frame.clone());
                }
                self.looting.insert(id, (settings, 0));
            }
            _ => {}
        }
        Ok(())
    }
}

/// The rule a `C_PARTY_LOOTING_METHOD` sets: 0 free for all, 1 round robin.
fn rule_of(settings: &C_PARTY_LOOTING_METHOD) -> LootRule {
    match settings.MethodLoot {
        0 => LootRule::FreeForAll,
        1 => LootRule::RoundRobin,
        _ => LootRule::Killer,
    }
}

fn send(player: &Player, frame: Vec<u8>) -> bool {
    player.mailbox.try_send(frame).is_ok()
}

fn publish_leave(player: &Player) -> io::Result<()> {
    send(player, S_LEAVE_PARTY::default().encode()?);
    send(
        player,
        S_PARTY_INFO {
            GameId: player.game_id(),
            ..Default::default()
        }
        .encode()?,
    );
    Ok(())
}

fn publish(id: u64, members: &[Player]) -> io::Result<()> {
    let entries = members
        .iter()
        .enumerate()
        .map(|(index, member)| PartyMemberEntry {
            Name: member.name.clone(),
            PlayerId: member.id as u32,
            Level: member.level as u32,
            Class: member.class as u32,
            Race: member.race as u32,
            Gender: member.gender as u32,
            GameId: member.game_id(),
            Order: index as i32,
            CanInvite: index == 0,
            ..Default::default()
        })
        .collect();
    let roster = S_PARTY_MEMBER_LIST {
        Members: entries,
        PartyId: id,
        MemberLimit: LIMIT as u32,
        LeaderPlayerId: members[0].id as u32,
        ..Default::default()
    }
    .encode()?;
    for member in members {
        send(member, roster.clone());
        for peer in members {
            send(
                member,
                S_PARTY_INFO {
                    GameId: peer.game_id(),
                    PartyId: id,
                    ..Default::default()
                }
                .encode()?,
            );
            send(
                member,
                S_PARTY_MEMBER_STAT_UPDATE {
                    PlayerId: peer.id as u32,
                    CurHp: peer.hp,
                    CurMp: peer.mp,
                    MaxHp: peer.max_hp,
                    MaxMp: peer.max_mp,
                    Level: peer.level as i16,
                    ..Default::default()
                }
                .encode()?,
            );
        }
    }
    Ok(())
}

fn arbiter_response(packet: &[u8]) -> Option<(u32, bool)> {
    [4, 12].into_iter().find_map(|mut position| {
        let offset = usize::from(u16::read(packet, &mut position).ok()?);
        let kind = i32::read(packet, &mut position).ok()?;
        let id = u32::try_from(u64::read(packet, &mut position).ok()?).ok()?;
        let accept = u32::read(packet, &mut position).ok()? != 0;
        (kind == INVITE_TYPE && (position..=packet.len()).contains(&offset)).then_some((id, accept))
    })
}

pub async fn dispatch(
    db: Database,
    players: &Players,
    parties: &Parties,
    player: i32,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    if code == opcode::C_REQUEST_CONTRACT {
        if packet.len() < 34 {
            return Ok(Vec::new());
        }
        let request = C_REQUEST_CONTRACT::decode(packet)?;
        if request.Type != INVITE_TYPE {
            return Ok(Vec::new());
        }
        let Some(sender) = players.lock().players.get(&player).cloned() else {
            return Ok(Vec::new());
        };
        let Some(recipient) = find_player(players, request.Name.trim()) else {
            return system_message("SMT_GENERAL_NOT_IN_THE_WORLD", &[]);
        };
        let sender_name = sender.name.clone();
        let recipient_id = recipient.id;
        if with_database(db, move |db| {
            db.blocks(recipient_id, &sender_name)
                .map_err(io::Error::other)
        })
        .await?
        {
            return system_message("SMT_FRIEND_BLOCKED_USER", &[]);
        }
        return parties.lock().invite(sender, recipient);
    }

    if matches!(
        code,
        opcode::C_ACCEPT_CONTRACT | opcode::C_REJECT_CONTRACT | opcode::C_CANCEL_CONTRACT
    ) && packet.len() < 20
    {
        return Ok(Vec::new());
    }

    let mut directory = parties.lock();
    match code {
        opcode::C_REPLY_THROUGH_ARBITER_CONTRACT => {
            if let Some((id, accept)) = arbiter_response(packet) {
                directory.respond(player, id, accept, true)?;
            }
        }
        opcode::C_ACCEPT_CONTRACT => {
            let request = C_ACCEPT_CONTRACT::decode(packet)?;
            if request.Type == INVITE_TYPE {
                directory.respond(player, request.Id as u32, true, false)?;
            }
        }
        opcode::C_REJECT_CONTRACT => {
            let request = C_REJECT_CONTRACT::decode(packet)?;
            if request.Type == INVITE_TYPE {
                directory.respond(player, request.Id as u32, false, false)?;
            }
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            let id = request.Id as u32;
            if request.Type == INVITE_TYPE
                && directory
                    .invites
                    .get(&id)
                    .is_some_and(|invite| invite.sender.id == player)
                && let Some(invite) = directory.invites.remove(&id)
            {
                cancel_invite(&invite.sender, &invite.recipient, id)?;
            }
        }
        _ => directory.manage(code, player, packet)?,
    }
    Ok(Vec::new())
}

fn cancel_invite(sender: &Player, recipient: &Player, id: u32) -> io::Result<()> {
    let frame = S_CANCEL_CONTRACT {
        SenderId: sender.game_id(),
        RecipientId: recipient.game_id(),
        Type: INVITE_TYPE,
        Id: id as i32,
    }
    .encode()?;
    send(sender, frame.clone());
    send(recipient, frame);
    Ok(())
}
