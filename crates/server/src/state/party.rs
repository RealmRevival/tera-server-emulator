// SPDX-License-Identifier: AGPL-3.0-only
//! Party membership, invitations, leader transfers, party chat, markers, and member state
//! replication (`S_PARTY_MEMBER_LIST`, `S_PARTY_MEMBER_STAT_UPDATE`, `S_PARTY_MARKER`).
//! Client requests enter through `handlers/party.rs`; the party board (LFG) lives in
//! `party/board.rs`.

mod absence;
mod board;
mod copies;
mod loot;
mod matched;
mod queue;
mod raids;
mod ready;
mod recruit;
mod reset;
mod rolls;
mod votes;

pub use copies::{CopyId, CopyKind, Departure};
pub use loot::{DropOwners, Pickup};
pub use matched::Content;

use parking_lot::Mutex;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;

use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    online::{Online, Player},
    social::{system_chat, system_chat_frame, system_message},
};

pub(crate) const INVITE_TYPE: i32 = 4;
/// How often a member's map position reaches the party.
const POSITION_INTERVAL: Duration = Duration::from_secs(2);
/// How long a shared quest waits for its answer.
const QUEST_SHARE_DURATION: Duration = Duration::from_secs(30);
/// Members a party holds that is no raid.
const LIMIT: usize = 5;

/// The most targets that a party marks at once (an emulator choice, against forged lists).
const MARKER_LIMIT: usize = 32;

/// How long an invitation waits for its answer.
fn invite_duration() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("party_invite_sec"))
}

#[derive(Default)]
pub struct Directory {
    groups: HashMap<u64, Vec<Player>>,
    /// The looting rule of each party whose leader changed it; others use the default.
    looting: HashMap<u64, C_PARTY_LOOTING_METHOD>,
    /// Whose turn it is to receive an ordinary drop, next member first.
    turns: HashMap<u64, VecDeque<i32>>,
    /// The party a player was still in when it ended: its drops stay open to them.
    heirs: HashMap<i32, u64>,
    /// When each member's position last reached the party.
    positions_sent: HashMap<i32, Instant>,
    invites: HashMap<u32, Invitation>,
    next_id: u32,
    quest_shares: HashMap<i32, QuestShare>,
    board: board::Board,
    rolls: rolls::Rolls,
    /// Kicks of each party that wait for the end of the roll shown to it.
    kicks: HashMap<u64, Vec<i32>>,
    /// The targets each leader has marked.
    markers: HashMap<u64, Vec<PartyMarker>>,
    /// The parties that are raids.
    raids: HashMap<u64, raids::Raid>,
    /// Members besides the leaders who may invite.
    inviters: HashSet<i32>,
    /// The open questions to whole parties whether they join another one, by number.
    mergers: HashMap<i64, raids::Merger>,
    /// The open vote of each party.
    ballots: HashMap<u64, votes::Ballot>,
    /// Until when a player may not ask for another vote of the same kind.
    last_votes: HashMap<(i32, std::mem::Discriminant<votes::Motion>), Instant>,
    /// When each party killed its last monster.
    last_kills: HashMap<u64, Instant>,
    /// The ready checks of each party that ever started one.
    checks: HashMap<u64, ready::ReadyCheck>,
    /// The dungeon each matched party goes to.
    runs: HashMap<u64, matched::Run>,
    /// The copies of dungeons of all others.
    copies: copies::Copies,
    /// Copies that have ended.
    ended_copies: Vec<CopyId>,
    /// Those who wait to be matched, by ID and as they were when they asked.
    pool: crate::matching::Pool<Content>,
    waiting: HashMap<i32, Player>,
    /// The full party of everything somebody has waited for.
    compositions: HashMap<Content, tera_datacenter::Composition>,
    /// The open questions whether to join a party, by number.
    questions: HashMap<u32, recruit::JoinQuestion>,
    /// Who has left a party that the pool made too early.
    dropouts: HashSet<i32>,
    /// Members who are not in the world.
    absent: HashMap<i32, absence::Absence>,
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

    pub fn party_id(&self, player: i32) -> Option<u64> {
        self.group(player)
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

    fn can_add(&self, sender: i32, recipient: i32) -> bool {
        self.group(recipient).is_none() && self.bars_invitation(sender, 1).is_none()
    }

    pub(crate) fn invite(&mut self, sender: Player, recipient: Player) -> io::Result<Vec<Vec<u8>>> {
        if sender.id == recipient.id || sender.mailbox.is_closed() || recipient.mailbox.is_closed()
        {
            return system_chat("The party invitation could not be sent.");
        }
        if let Some(bar) = self.bars_invitation(sender.id, 1) {
            return system_message(bar, &[]);
        }
        if self.group(recipient.id).is_some() {
            return system_message("SMT_PARTY_ALREADY_JOINED", &[]);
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
        self.expire_mergers(now)?;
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
        // A player who joins another party no longer looks for one, and neither side waits to
        // be matched any more.
        self.board.joined(recipient.id);
        self.leave_queue(sender.id, "SMT_DUNGEONMATCHING_CANCEL2")?;
        self.leave_queue(recipient.id, "SMT_DUNGEONMATCHING_CANCEL2")?;
        let group = match self.group(sender.id) {
            Some(group) => {
                self.join_party(group, recipient.id);
                group
            }
            None => {
                self.form_party(u64::from(id), &[sender.id, recipient.id]);
                self.groups.insert(u64::from(id), vec![sender]);
                u64::from(id)
            }
        };
        self.groups.get_mut(&group).unwrap().push(recipient.clone());
        self.publish(group)?;
        self.show_markers(&recipient)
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

    /// `player`, who is in no party, has a new name. Whoever waits for a match keeps waiting.
    pub(crate) fn rename(&mut self, player: i32, name: &str) {
        if let Some(waiting) = self.waiting.get_mut(&player) {
            name.clone_into(&mut waiting.name);
        }
        // Old questions name somebody who does not exist any more.
        let asks = |invite: &Invitation| [invite.sender.id, invite.recipient.id].contains(&player);
        self.invites.retain(|_, invite| !asks(invite));
    }

    /// Sends `frame` to the other members of `player`'s party.
    pub(crate) fn tell_others(&self, player: i32, frame: &[u8]) {
        for member in self.members(player) {
            if member.id != player {
                send(member, frame.to_vec());
            }
        }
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

    /// `/roll` (`C_REQUEST_DICE_THROW`): a number from `min` to `max` that `player`'s party
    /// (or the player alone) sees as `SMT_CHAT_DICE_THROW`.
    pub fn throw_dice(&self, online: &Online, player: i32, min: i32, max: i32) -> io::Result<()> {
        let Some(thrower) = online.players.get(&player) else {
            return Ok(());
        };
        let (min, max) = (min.clamp(0, 9_999), max.clamp(0, 9_999));
        let (low, high) = (min.min(max), min.max(max));
        let value = low + (getrandom::u32().unwrap_or(0) % (high - low + 1) as u32) as i32;
        let frames = system_message(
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
        let players: Vec<i32> = group.iter().map(|member| member.id).collect();
        self.form_party(id, &players);
        self.groups.insert(id, group);
        self.publish(id)?;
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
            || target == leader
            || (kick && self.rolls.takes_part(id, target))
            || !self.groups[&id].iter().any(|member| member.id == target)
        {
            return Ok(false);
        }
        if kick {
            // A GM asks nobody.
            self.kick(id, target)?;
        } else {
            let lead = C_CHANGE_PARTY_MANAGER {
                PlayerId: target as u32,
                ..Default::default()
            };
            self.manage(opcode::C_CHANGE_PARTY_MANAGER, leader, &lead.encode()?)?;
        }
        Ok(true)
    }

    /// The character `player` is no more.
    pub(crate) fn forget(&mut self, player: i32) -> io::Result<()> {
        self.dropouts.remove(&player);
        self.leave(player)
    }

    pub(crate) fn leave(&mut self, player: i32) -> io::Result<()> {
        self.remove(player, false)
    }

    /// Takes `player` out of its party, `kicked` or by its own will.
    fn remove(&mut self, player: i32, kicked: bool) -> io::Result<()> {
        self.leave_queue(player, "SMT_DUNGEONMATCHING_CANCEL2")?;
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        self.remove_quest_shares(player);
        self.leave_rolls(player);
        self.inviters.remove(&player);
        if let Some(kicks) = self.kicks.get_mut(&id) {
            kicks.retain(|&target| target != player);
        }
        let members = self.groups.get_mut(&id).unwrap();
        let position = members
            .iter()
            .position(|member| member.id == player)
            .unwrap();
        let removed = members.remove(position);
        let gone = if kicked {
            S_BAN_PARTY_MEMBER {
                Name: removed.name.clone(),
                PlayerId: removed.id as u32,
                ..Default::default()
            }
            .encode()?
        } else {
            S_LEAVE_PARTY_MEMBER {
                Name: removed.name.clone(),
                PlayerId: removed.id as u32,
                ..Default::default()
            }
            .encode()?
        };
        for member in members.iter() {
            send(member, gone.clone());
        }
        if kicked {
            send(&removed, S_BAN_PARTY {}.encode()?);
            publish_alone(&removed)?;
        } else {
            publish_leave(&removed)?;
        }
        self.absent.remove(&player);
        self.leave_ballot(id, player)?;
        if !self.groups.contains_key(&id) {
            // The vote that waited for this member alone has ended the party.
            return Ok(());
        }
        self.leave_check(id, player)?;
        self.leave_run(id, player);
        let left = self.groups[&id].len();
        // The last member of a matched party may stay in the dungeon.
        if left == 0 || (left == 1 && !self.runs.contains_key(&id)) {
            self.dissolve(id)
        } else {
            self.pass_lead_on(id)?;
            self.publish(id)
        }
    }

    /// Removes `target` from party `id`, as the party has decided.
    fn kick(&mut self, id: u64, target: i32) -> io::Result<()> {
        if self.groups[&id].iter().any(|member| member.id == target) {
            self.remove(target, true)?;
        }
        Ok(())
    }

    /// Carries out the kicks that waited for the end of a roll. The kicked members take no
    /// part in the rolls that follow.
    fn carry_out_kicks(&mut self, id: u64) -> io::Result<()> {
        for target in self.kicks.remove(&id).unwrap_or_default() {
            // The party may have ended with the kick before.
            if self.groups.contains_key(&id) {
                self.kick(id, target)?;
            }
        }
        Ok(())
    }

    /// Ends party `id` for the members still in it.
    fn dissolve(&mut self, id: u64) -> io::Result<()> {
        if let Some(player) = self.groups[&id].first().map(|member| member.id) {
            self.leave_queue(player, "SMT_DISSOLUTION_MATCHING_CANCEL")?;
        }
        self.quest_shares.retain(|_, share| share.group != id);
        self.looting.remove(&id);
        self.turns.remove(&id);
        self.kicks.remove(&id);
        self.end_ballot(id)?;
        self.raids.remove(&id);
        self.markers.remove(&id);
        for member in &self.groups[&id] {
            self.inviters.remove(&member.id);
        }
        self.close_rolls(id);
        self.settle_check(id, None, false)?;
        self.checks.remove(&id);
        self.end_run(id)?;
        self.end_claims(id, None);
        for member in self.groups.remove(&id).unwrap_or_default() {
            if self.absent.remove(&member.id).is_none() {
                self.heirs.insert(member.id, id);
            }
            publish_leave(&member)?;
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

    /// Member management requests (leave, kick, votes, leader change, looting, ready checks,
    /// markers).
    pub(crate) fn manage(&mut self, code: u16, player: i32, packet: &[u8]) -> io::Result<()> {
        if code == opcode::C_LEAVE_PARTY {
            self.desert(player);
            return self.leave(player);
        }
        if code == opcode::C_CHECK_TO_READY_PARTY_ANSWER {
            return self.answer_check(player, packet);
        }
        if code == opcode::C_ANSWER_BANNING_PARTY_MEMBER {
            let answer = C_ANSWER_BANNING_PARTY_MEMBER::decode(packet)?;
            let motion = votes::Motion::Kick(answer.PlayerId as i32);
            return self.answer_ballot(player, motion, answer.Agrees);
        }
        if code == opcode::C_VOTE_DISMISS_PARTY {
            let agrees = C_VOTE_DISMISS_PARTY::decode(packet)?.Agrees;
            return self.answer_ballot(player, votes::Motion::Dismiss, agrees);
        }
        if code == opcode::C_VOTE_RESET_ALL_DUNGEON {
            let agrees = C_VOTE_RESET_ALL_DUNGEON::decode(packet)?.Agrees;
            return self.answer_ballot(player, votes::Motion::Reset, agrees);
        }
        if code == opcode::C_PARTY_LOOTING_METHOD_VOTE {
            let agrees = C_PARTY_LOOTING_METHOD_VOTE::decode(packet)?.Agrees;
            return self.answer_ballot(player, votes::Motion::Rule, agrees);
        }
        if code == opcode::C_MERGE_PARTY_TO_RAID {
            let answer = C_MERGE_PARTY_TO_RAID::decode(packet)?;
            return self.answer_merger(player, answer.Id, answer.Accept);
        }
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        if code == opcode::C_BAN_PARTY_MEMBER {
            let target = C_BAN_PARTY_MEMBER::decode(packet)?.PlayerId as i32;
            return self.ask_kick(id, player, target);
        }
        let members = &mut self.groups.get_mut(&id).unwrap();
        if members[0].id != player {
            return Ok(());
        }
        match code {
            // Ending the party would count missing answers as passes, for the good of whoever
            // has rolled already.
            opcode::C_DISMISS_PARTY if self.rolls.running(id) => refuse_division(&members[0])?,
            // Nobody ends the run of those who came from the pool.
            opcode::C_DISMISS_PARTY
                if self.runs.get(&id).is_some_and(matched::Run::has_strangers) =>
            {
                rolls::notice(&members[0], "SMT_DUNGEONMATCHING_CANNOT", &[])?;
            }
            opcode::C_DISMISS_PARTY => self.ask_dismiss(id)?,
            opcode::C_CHECK_TO_READY_PARTY => self.start_check(id)?,
            opcode::C_SWAP_PARTY => {
                let swap = C_SWAP_PARTY::decode(packet)?;
                self.swap_places(id, swap.From, swap.To)?;
            }
            opcode::C_CHANGE_PARTY_MEMBER_AUTHORITY => {
                let change = C_CHANGE_PARTY_MEMBER_AUTHORITY::decode(packet)?;
                self.authorize(id, change.PlayerId as i32, change.CanInvite)?;
            }
            opcode::C_PARTY_MARKER => {
                // The leader's markers reach every member, later ones too.
                let markers = C_PARTY_MARKER::decode(packet)?.Markers;
                if markers.len() > MARKER_LIMIT {
                    return Ok(());
                }
                self.markers.insert(id, markers);
                for member in &self.groups[&id] {
                    self.show_markers(member)?;
                }
            }
            opcode::C_CHANGE_PARTY_MANAGER => {
                let target = C_CHANGE_PARTY_MANAGER::decode(packet)?.PlayerId as i32;
                if let Some(position) = members.iter().position(|member| member.id == target)
                    && position != 0
                {
                    if self.is_absent(target) {
                        let leader = &self.groups[&id][0];
                        return rolls::notice(leader, "SMT_PARTY_SET_MANAGER_ONLY_WORLD", &[]);
                    }
                    self.set_leader(id, position)?;
                    self.publish(id)?;
                }
            }
            opcode::C_PARTY_LOOTING_METHOD => {
                let settings = C_PARTY_LOOTING_METHOD::decode(packet)?;
                if loot::is_valid(&settings) {
                    self.ask_rule(id, settings)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// What shows `player` the targets that its party has marked, if there are any.
    pub fn marked(&self, player: i32) -> io::Result<Option<Vec<u8>>> {
        let markers = self.group(player).and_then(|id| self.markers.get(&id));
        let frame = markers.map(|markers| {
            let markers = markers.clone();
            S_PARTY_MARKER { Markers: markers }.encode()
        });
        frame.transpose()
    }

    fn show_markers(&self, member: &Player) -> io::Result<()> {
        if let Some(frame) = self.marked(member.id)? {
            send(member, frame);
        }
        Ok(())
    }

    /// Party `id` shares its drops by `rule` from now on.
    fn set_rule(&mut self, id: u64, rule: C_PARTY_LOOTING_METHOD) -> io::Result<()> {
        let frame = S_PARTY_LOOTING_METHOD {
            MethodLoot: rule.MethodLoot,
            RareGrade: rule.RareGrade,
            MethodRare: rule.MethodRare,
            RareEquipment: rule.RareEquipment,
            RareClass: rule.RareClass,
            MethodBound: rule.MethodBound,
            NoCombat: rule.NoCombat,
        }
        .encode()?;
        for member in &self.groups[&id] {
            send(member, frame.clone());
        }
        self.looting.insert(id, rule);
        Ok(())
    }

    /// Lets the member at `position` lead party `id`.
    fn set_leader(&mut self, id: u64, position: usize) -> io::Result<()> {
        let members = self.groups.get_mut(&id).unwrap();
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
        self.lead_ballot(id)
    }

    /// Sends the roster of party `id` with its looting rule, and every member's state. In a raid
    /// only the states somebody has not heard of: 30 members have not much room for frames.
    fn publish(&mut self, id: u64) -> io::Result<()> {
        let raid = self.seat(id);
        let members = &self.groups[&id];
        let rule = self.rule(id);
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
                Order: raid
                    .as_ref()
                    .map_or(index as i32, |(places, _)| places[index]),
                CanInvite: index == 0 || self.inviters.contains(&member.id),
                Online: !self.is_absent(member.id),
                ..Default::default()
            })
            .collect();
        let run = self.runs.get(&id);
        let roster = S_PARTY_MEMBER_LIST {
            Members: entries,
            InstanceMatching: run.is_some(),
            Raid: raid.is_some(),
            PartyId: id,
            MemberLimit: run.map_or(self.limit(id) as u32, |run| run.seats),
            LeaderPlayerId: members[0].id as u32,
            LootMethod: rule.MethodLoot as u32,
            LootRarity: rule.RareGrade as u32,
            DistributeAllEquipment: rule.RareEquipment,
            DistributeOnlyRequiredClass: rule.RareClass,
            DistributeMode: rule.MethodRare as u32,
            DistributeModeBindOnPickup: rule.MethodBound as u32,
            DisableCombatLooting: rule.NoCombat,
            ..Default::default()
        }
        .encode()?;
        let roles = self.run_roles(id)?;
        let mut states = Vec::new();
        for peer in members {
            let info = S_PARTY_INFO {
                GameId: peer.game_id(),
                PartyId: id,
                Raid: raid.is_some(),
            };
            let state = S_PARTY_MEMBER_STAT_UPDATE {
                PlayerId: peer.id as u32,
                CurHp: peer.hp,
                CurMp: peer.mp,
                MaxHp: peer.max_hp,
                MaxMp: peer.max_mp,
                Level: peer.level as i16,
                ..Default::default()
            };
            states.push((peer.id, [info.encode()?, state.encode()?]));
        }
        let is_new = |player: i32| {
            let raid = raid.as_ref();
            raid.is_none_or(|(_, new)| new.contains(&player))
        };
        for member in members {
            send(member, roster.clone());
            if let Some(roles) = &roles {
                send(member, roles.clone());
            }
            let unheard = states
                .iter()
                .filter(|(peer, _)| is_new(member.id) || is_new(*peer));
            for frame in unheard.flat_map(|(_, frames)| frames) {
                send(member, frame.clone());
            }
        }
        Ok(())
    }
}

/// Tells `player` that a drop is being rolled for.
fn refuse_division(player: &Player) -> io::Result<()> {
    rolls::notice(player, "SMT_CANT_PARTYPLAYER_BAN_ON_ITEM_DIVISION", &[])
}

fn send(player: &Player, frame: Vec<u8>) -> bool {
    player.mailbox.try_send(frame).is_ok()
}

fn publish_leave(player: &Player) -> io::Result<()> {
    send(player, S_LEAVE_PARTY::default().encode()?);
    publish_alone(player)
}

/// `player` belongs to no party any more.
fn publish_alone(player: &Player) -> io::Result<()> {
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

#[cfg(test)]
pub(crate) mod testing {
    use tokio::sync::mpsc;

    use super::*;
    use crate::online::WorkEvent;

    /// A player in zone 5 with what reads their mailboxes.
    pub fn player(id: i32) -> (Player, mpsc::Receiver<Vec<u8>>, mpsc::Receiver<WorkEvent>) {
        let (work_mailbox, work_inbox) = mpsc::channel(64);
        let (mailbox, inbox) = mpsc::channel(64);
        let player = Player {
            abnormality_damage: Default::default(),
            id,
            name: format!("Member{id}"),
            zone: 5,
            level: 1,
            x: 0.0,
            y: 0.0,
            z: 0.0,
            class: 0,
            race: 0,
            gender: 0,
            hp: 100,
            mp: 100,
            max_hp: 100,
            max_mp: 100,
            mana: Default::default(),
            incoming_stats: Default::default(),
            abnormalities: Default::default(),
            shield: Default::default(),
            great_shield: 0,
            owed_damage: 0,
            barrier: Default::default(),
            mailbox,
            work_mailbox,
            avatar: Arc::default(),
            heading: 0,
            displayed: Default::default(),
            followers: Default::default(),
            displayed_followers: Default::default(),
            flying: false,
            soaring: None,
            unseated: false,
            reaction_gauge: Default::default(),
            instance: None,
            action: None,
            block_toll: Default::default(),
            pending_despawns: Vec::new(),
            visible_npcs: Default::default(),
            damage_guard: Default::default(),
            reaction: None,
            skill_hit_invincibility: None,
            block: Default::default(),
            in_combat: false,
            pve_damaged_at: None,
            pve_cleared_at: None,
            resurrection: None,
            getting_up: false,
            mission: None,
            recent_skills: Default::default(),
            combo: Default::default(),
            feats: None,
            killer: None,
            duel: None,
            side: None,
        };
        (player, inbox, work_inbox)
    }
}
