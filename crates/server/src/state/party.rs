// SPDX-License-Identifier: AGPL-3.0-only
//! Party membership, invitations, leader transfers, party chat, markers, and member state
//! replication (`S_PARTY_MEMBER_LIST`, `S_PARTY_MEMBER_STAT_UPDATE`, `S_PARTY_MARKER`).
//! Client requests enter through `handlers/party.rs`; the party board (LFG) lives in
//! `party/board.rs`.

mod board;
mod rolls;

use parking_lot::Mutex;

use std::{
    collections::HashMap,
    io,
    sync::Arc,
    time::{Duration, Instant},
};

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    online::{Online, Player},
    social::{system_chat, system_chat_frame},
};

pub(crate) const INVITE_TYPE: i32 = 4;
/// How often a member's map position reaches the party.
const POSITION_INTERVAL: Duration = Duration::from_secs(2);
/// How long a shared quest waits for its answer.
const QUEST_SHARE_DURATION: Duration = Duration::from_secs(30);
/// Members a party holds. The historical server lets a raid hold 30, which is not modelled.
const LIMIT: usize = 5;

/// How long an invitation waits for its answer.
fn invite_duration() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("party_invite_sec"))
}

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
    board: board::Board,
    rolls: rolls::Rolls,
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
                    expires: now + QUEST_SHARE_DURATION,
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

    pub(crate) fn invite(&mut self, sender: Player, recipient: Player) -> io::Result<Vec<Vec<u8>>> {
        if sender.id == recipient.id
            || sender.mailbox.is_closed()
            || recipient.mailbox.is_closed()
            || !self.can_add(sender.id, recipient.id)
        {
            return system_chat("The party invitation could not be sent.");
        }
        let now = Instant::now();
        // Lapsed ones first, so that their windows close.
        self.expire_invites(now)?;
        self.invites.retain(|_, invite| {
            invite.sender.id != sender.id || invite.recipient.id != recipient.id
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
            Time: invite_duration().as_secs() as i32,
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
                    expires: now + invite_duration(),
                },
            );
            Ok(vec![request])
        } else {
            system_chat("The party invitation could not be delivered.")
        }
    }

    /// Withdraws the invitations nobody answered in time, on both sides.
    pub fn expire_invites(&mut self, now: Instant) -> io::Result<()> {
        let expired: Vec<u32> = self
            .invites
            .iter()
            .filter(|(_, invite)| invite.expires <= now)
            .map(|(&id, _)| id)
            .collect();
        for id in expired {
            if let Some(invite) = self.invites.remove(&id) {
                let end = S_END_THROUGH_ARBITER_CONTRACT {
                    Type: INVITE_TYPE as u32,
                    Id: id,
                    Success: false,
                };
                send(&invite.recipient, end.encode()?);
                cancel_invite(&invite.sender, &invite.recipient, id)?;
            }
        }
        Ok(())
    }

    pub(crate) fn respond(
        &mut self,
        player: i32,
        id: u32,
        accept: bool,
        arbiter: bool,
    ) -> io::Result<()> {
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
            SenderId: sender.game_id(),
            RecipientId: recipient.game_id(),
            Type: INVITE_TYPE,
            Id: id as i32,
        }
        .encode()?;
        send(&sender, accepted.clone());
        send(&recipient, accepted);
        // A player who joins another party no longer looks for one.
        self.board.joined(recipient.id);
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

    /// `/roll` (`C_REQUEST_DICE_THROW`): a number from `min` to `max` that `player`'s party
    /// (or the player alone) sees as `SMT_CHAT_DICE_THROW`.
    pub fn throw_dice(&self, online: &Online, player: i32, min: i32, max: i32) -> io::Result<()> {
        let Some(thrower) = online.players.get(&player) else {
            return Ok(());
        };
        let (min, max) = (min.clamp(0, 9_999), max.clamp(0, 9_999));
        let (low, high) = (min.min(max), min.max(max));
        let value = low + (getrandom::u32().unwrap_or(0) % (high - low + 1) as u32) as i32;
        let frames = crate::social::system_message(
            "SMT_CHAT_DICE_THROW",
            &[
                ("UserName", &thrower.name),
                ("DiceValue", &value.to_string()),
                ("MinValue", &low.to_string()),
                ("MaxValue", &high.to_string()),
            ],
        )?;
        let members: Vec<&Player> = match self.members(player) {
            [] => vec![thrower],
            members => members
                .iter()
                .filter_map(|member| online.players.get(&member.id))
                .collect(),
        };
        for member in members {
            for frame in &frames {
                send(member, frame.clone());
            }
        }
        Ok(())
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
            self.board.joined(member.id);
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
        self.board.forget(player);
        self.leave_rolls(player);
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
        self.leave_rolls(player);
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

    /// The sender withdraws invitation `id`.
    pub(crate) fn cancel(&mut self, player: i32, id: u32) -> io::Result<()> {
        if self
            .invites
            .get(&id)
            .is_some_and(|invite| invite.sender.id == player)
            && let Some(invite) = self.invites.remove(&id)
        {
            cancel_invite(&invite.sender, &invite.recipient, id)?;
        }
        Ok(())
    }

    /// Member management requests (leave, kick, leader change, looting, markers, chat).
    pub(crate) fn manage(&mut self, code: u16, player: i32, packet: &[u8]) -> io::Result<()> {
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
                // The leader's markers reach every member.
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

#[cfg(test)]
mod tests {
    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::handlers::peers::tests::player;

    fn codes(mailbox: &mut mpsc::Receiver<Vec<u8>>) -> Vec<u16> {
        std::iter::from_fn(|| mailbox.try_recv().ok())
            .map(|frame| field_u16(&frame, 2).unwrap())
            .collect()
    }

    #[test]
    fn an_unanswered_invitation_is_withdrawn_after_twenty_seconds() {
        let (alice, mut to_alice) = mpsc::channel(8);
        let (boris, mut to_boris) = mpsc::channel(8);
        let mut parties = Directory::default();
        let before = Instant::now();
        parties.invite(player(1, alice), player(2, boris)).unwrap();
        let after = Instant::now();
        codes(&mut to_boris);

        parties
            .expire_invites(before + Duration::from_millis(19_999))
            .unwrap();
        assert!(codes(&mut to_alice).is_empty() && codes(&mut to_boris).is_empty());

        parties
            .expire_invites(after + Duration::from_secs(20))
            .unwrap();
        assert_eq!(codes(&mut to_alice), [opcode::S_CANCEL_CONTRACT]);
        assert_eq!(
            codes(&mut to_boris),
            [
                opcode::S_END_THROUGH_ARBITER_CONTRACT,
                opcode::S_CANCEL_CONTRACT
            ]
        );
        // A new invitation between two checks closes a lapsed one as well.
        let (alice, _to_alice) = mpsc::channel(8);
        let (boris, mut to_boris) = mpsc::channel(8);
        let (clara, _to_clara) = mpsc::channel(8);
        parties.invite(player(1, alice), player(2, boris)).unwrap();
        codes(&mut to_boris);
        for invite in parties.invites.values_mut() {
            invite.expires = Instant::now();
        }
        let (dora, _to_dora) = mpsc::channel(8);
        parties.invite(player(4, dora), player(3, clara)).unwrap();
        assert_eq!(
            codes(&mut to_boris),
            [
                opcode::S_END_THROUGH_ARBITER_CONTRACT,
                opcode::S_CANCEL_CONTRACT
            ]
        );
        // A late answer finds no invitation.
        parties.respond(2, 1, true, true).unwrap();
        assert!(parties.members(2).is_empty());
    }

    /// The page `reader` gets for `purpose`: the poster IDs and the last page's index.
    fn search(parties: &mut Directory, online: &Online, reader: i32, purpose: &str) -> Vec<u32> {
        let frames = parties
            .search_listings(online, reader, 0, 0, purpose)
            .unwrap();
        let page = S_SHOW_PARTY_MATCH_INFO::decode(&frames[0]).unwrap();
        page.Listings
            .iter()
            .map(|listing| listing.LeaderPlayerId)
            .collect()
    }

    #[test]
    fn the_board_shows_sixteen_goals_of_sixty_characters_per_page() {
        let (mailbox, _keep) = mpsc::channel(1);
        let mut online = Online::default();
        let mut parties = Directory::default();
        for id in 1..=17 {
            online.players.insert(id, player(id, mailbox.clone()));
            parties
                .post_listing(id, &format!("Goal {id}"), false)
                .unwrap();
        }
        // The reader's own listing opens the first page, the rest follow newest first.
        let first = search(&mut parties, &online, 3, "");
        assert_eq!(first.len(), 16);
        assert_eq!(first[..3], [3, 17, 16]);
        let frames = parties.listing_page(&online, 3, 1).unwrap();
        let second = S_SHOW_PARTY_MATCH_INFO::decode(&frames[0]).unwrap();
        assert_eq!((second.PageCurrent, second.PageCount), (1, 1));
        assert_eq!(second.Listings.len(), 1);

        // Any word of the search is enough.
        parties.post_listing(5, "Velik's Hold hard", false).unwrap();
        assert_eq!(search(&mut parties, &online, 9, "bastion HARD"), [5]);

        parties.post_listing(6, &"a".repeat(60), false).unwrap();
        assert_eq!(search(&mut parties, &online, 9, "aaa"), [6]);
        parties.post_listing(7, &"b".repeat(61), false).unwrap();
        assert!(search(&mut parties, &online, 9, "bbb").is_empty());
    }
}
