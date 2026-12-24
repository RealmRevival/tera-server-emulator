// SPDX-License-Identifier: AGPL-3.0-only
//! Votes of a party: whether to kick a member (`C_BAN_PARTY_MEMBER`), whether to end the party
//! (`C_DISMISS_PARTY`), whether to share drops by another rule (`C_PARTY_LOOTING_METHOD`) and
//! whether its dungeons begin anew (`C_RESET_ALL_DUNGEON`). Any member may ask for a kick, only
//! the leader for the others. Everybody who is there has to agree, except the member it is about,
//! who hears nothing of it. One no is enough to end the vote, and so is silence for [`VOTE_TIME`].
//!
//! The client has one window for all votes, so a party holds one at a time. Whoever is offline
//! or goes away meanwhile does not count. A vote ends with the member who asked, and what only the
//! leader may ask with a new leader. A party of two votes about its rule alone.

use std::{collections::HashSet, io, time::Duration};
use tokio::time::Instant;

use tera_protocol::{packets::*, wire::Packet};

use super::{Directory, refuse_division, rolls::notice, send};

/// How long the members have to answer. Their window counts 30 seconds down.
const VOTE_TIME: Duration = Duration::from_millis(31_500);
/// How long the leader waits before asking the party the same again (an emulator choice, against
/// floods of windows).
const LEADER_PAUSE: Duration = Duration::from_secs(10);

/// How long a player waits before asking for another kick.
fn kick_pause() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("party_kick_vote_sec"))
}

/// How long nobody is kicked after the party has killed a monster.
fn fight_pause() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("party_kick_after_fight_sec"))
}

/// What a party votes about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Motion {
    Kick(i32),
    Dismiss,
    /// The rule that shares drops.
    Rule,
    /// Whether the dungeons of the party begin anew.
    Reset,
}

/// The open vote of a party.
pub(super) struct Ballot {
    motion: Motion,
    /// What [`Motion::Rule`] is about.
    rule: Option<C_PARTY_LOOTING_METHOD>,
    asker: i32,
    /// Who was asked and has not answered.
    waiting: HashSet<i32>,
    ends: Instant,
}

/// Why a vote ends without its aim.
enum Failure<'a> {
    /// This member has refused or kept silent.
    Refused(&'a str),
    /// The member who asked does not want it any more, or is gone.
    Withdrawn,
    /// There is nothing left to vote about.
    Void,
}

impl Directory {
    /// Whether party `id` votes about something.
    pub(super) fn is_voting(&self, id: u64) -> bool {
        self.ballots.contains_key(&id)
    }

    /// The party of `player` has killed a monster.
    pub fn note_kill(&mut self, player: i32, now: Instant) {
        if let Some(id) = self.group(player) {
            self.last_kills.insert(id, now);
        }
    }

    /// `asker` wants party `id` to kick `target`.
    pub(super) fn ask_kick(&mut self, id: u64, asker: i32, target: i32) -> io::Result<()> {
        let members = &self.groups[&id];
        let Some(player) = members.iter().find(|member| member.id == asker) else {
            return Ok(());
        };
        if asker == target || !members.iter().any(|member| member.id == target) {
            return Ok(());
        }
        let now = Instant::now();
        let decided = self.kicks.get(&id);
        let refusal = if !self.may_kick(id, asker) {
            Some("SMT_CAN_PARTY_BAN_ONLY_IN_DUNGEON")
        } else if decided.is_some_and(|kicks| kicks.contains(&target)) {
            Some("SMT_ALREADY_PARTY_BAN_DOING")
        } else if self.is_voting(id) {
            Some("SMT_CANT_PARTY_BALLOT")
        } else if members.len() == 2 && members[0].id != asker {
            Some("SMT_PARTY_CANT_YOUR_NOT_PARTYMASTER")
        } else {
            None
        };
        if let Some(refusal) = refusal {
            return notice(player, refusal, &[]);
        }
        let fought = self.last_kills.get(&id).copied();
        if let Some(left) = fought.and_then(|at| remaining(at + fight_pause(), now)) {
            let sec = left.as_secs_f64().ceil().to_string();
            return notice(
                player,
                "SMT_CANT_PARTYPLAYER_BAN_ON_BATTLE_MODE",
                &[("sec", &sec)],
            );
        }
        if members.len() == 2 {
            return self.kick_after_roll(id, asker, target);
        }
        let motion = Motion::Kick(target);
        self.start_ballot(id, asker, (motion, None), kick_pause(), now)
    }

    /// The leader wants to end party `id`.
    pub(super) fn ask_dismiss(&mut self, id: u64) -> io::Result<()> {
        let members = &self.groups[&id];
        if self.is_voting(id) {
            return notice(&members[0], "SMT_CANT_PARTY_BALLOT", &[]);
        }
        if members.len() < 3 {
            return self.dissolve(id);
        }
        let leader = members[0].id;
        let motion = (Motion::Dismiss, None);
        self.start_ballot(id, leader, motion, LEADER_PAUSE, Instant::now())
    }

    /// The leader wants party `id` to share its drops by `rule`.
    pub(super) fn ask_rule(&mut self, id: u64, rule: C_PARTY_LOOTING_METHOD) -> io::Result<()> {
        let leader = &self.groups[&id][0];
        if self.is_voting(id) {
            return notice(leader, "SMT_CANT_PARTY_BALLOT", &[]);
        }
        if self.rolls.running(id) {
            return notice(leader, "SMT_CANT_CHANGE_DIVIDE_OPTION", &[]);
        }
        let motion = (Motion::Rule, Some(rule));
        self.start_ballot(id, leader.id, motion, LEADER_PAUSE, Instant::now())
    }

    /// The leader wants the dungeons of party `id` to begin anew. One alone in a raid asks nobody.
    pub(super) fn ask_party_reset(&mut self, id: u64) -> io::Result<()> {
        let leader = &self.groups[&id][0];
        if self.is_voting(id) {
            return notice(leader, "SMT_CANT_PARTY_BALLOT", &[]);
        }
        if self.rolls.running(id) {
            return refuse_division(leader);
        }
        if self.groups[&id].len() == 1 {
            return self.reset_together(id);
        }
        let motion = (Motion::Reset, None);
        self.start_ballot(id, leader.id, motion, LEADER_PAUSE, Instant::now())
    }

    fn start_ballot(
        &mut self,
        id: u64,
        asker: i32,
        (motion, rule): (Motion, Option<C_PARTY_LOOTING_METHOD>),
        pause: Duration,
        now: Instant,
    ) -> io::Result<()> {
        let members = &self.groups[&id];
        let concerned = |member: i32| motion != Motion::Kick(member);
        let there: Vec<_> = members
            .iter()
            .filter(|one| concerned(one.id) && !self.is_absent(one.id))
            .collect();
        // Each kind of vote has a pause of its own.
        let kind = std::mem::discriminant(&motion);
        self.last_votes.retain(|_, until| *until > now);
        if self.last_votes.contains_key(&(asker, kind)) {
            let asker = there.iter().find(|member| member.id == asker);
            return asker.map_or(Ok(()), |asker| {
                notice(asker, "SMT_CANNOT_VOTE_WAITING_TIME", &[])
            });
        }
        let waiting: HashSet<i32> = there.iter().map(|member| member.id).collect();
        let needed = members.iter().filter(|one| concerned(one.id)).count();
        for member in &there {
            let window = question(motion, rule.as_ref(), member.id == asker, needed as i32);
            send(member, window?);
        }
        let mut ballot = Ballot {
            motion,
            rule,
            asker,
            waiting,
            ends: now + VOTE_TIME,
        };
        ballot.waiting.remove(&asker);
        self.last_votes.insert((asker, kind), now + pause);
        self.ballots.insert(id, ballot);
        self.count_ballot(id)
    }

    /// `player` answers the vote of its party about `motion`. The client of whoever asked agrees
    /// by itself; its no takes the question back.
    pub(super) fn answer_ballot(
        &mut self,
        player: i32,
        motion: Motion,
        agrees: bool,
    ) -> io::Result<()> {
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        let Some(ballot) = self.ballots.get_mut(&id) else {
            return Ok(());
        };
        if ballot.motion != motion {
            return Ok(());
        }
        if ballot.asker == player {
            return if agrees {
                Ok(())
            } else {
                self.fail_ballot(id, player, &Failure::Withdrawn)
            };
        }
        if !ballot.waiting.contains(&player) {
            return Ok(());
        }
        if agrees {
            ballot.waiting.remove(&player);
            return self.count_ballot(id);
        }
        self.refuse_ballot(id, player)
    }

    fn refuse_ballot(&mut self, id: u64, player: i32) -> io::Result<()> {
        let mut members = self.groups[&id].iter();
        let name = members.find(|member| member.id == player);
        let name = name.map(|member| member.name.clone()).unwrap_or_default();
        self.fail_ballot(id, player, &Failure::Refused(&name))
    }

    /// Does what party `id` votes about once nobody's answer is missing.
    fn count_ballot(&mut self, id: u64) -> io::Result<()> {
        let open = self.ballots.get(&id);
        let Some(ballot) = open.filter(|ballot| ballot.waiting.is_empty()) else {
            return Ok(());
        };
        let (motion, asker) = (ballot.motion, ballot.asker);
        let members = &self.groups[&id];
        if members.len() == 2 && members[0].id != asker {
            // Everybody else has gone: now the leader decides.
            return self.fail_ballot(id, asker, &Failure::Void);
        }
        let rule = self.ballots.remove(&id).and_then(|ballot| ballot.rule);
        for member in members.iter().filter(|one| motion != Motion::Kick(one.id)) {
            send(member, S_COMPLETE_VOTE {}.encode()?);
        }
        match motion {
            Motion::Kick(target) => self.kick_after_roll(id, asker, target),
            // Somebody may have picked up a drop meanwhile.
            Motion::Dismiss if self.rolls.running(id) => refuse_division(&self.groups[&id][0]),
            Motion::Dismiss => self.dissolve(id),
            Motion::Rule => rule.map_or(Ok(()), |rule| self.set_rule(id, rule)),
            Motion::Reset => self.reset_together(id),
        }
    }

    /// Kicks `target`, but takes no roll from it: then the kick waits for the end of that.
    /// Refusing it while any drop waits for a roll would let a silent member hold one off for
    /// minutes.
    fn kick_after_roll(&mut self, id: u64, asker: i32, target: i32) -> io::Result<()> {
        if !self.rolls.takes_part(id, target) {
            return self.kick(id, target);
        }
        let kicks = self.kicks.entry(id).or_default();
        if !kicks.contains(&target) {
            kicks.push(target);
        }
        let mut members = self.groups[&id].iter();
        members
            .find(|member| member.id == asker)
            .map_or(Ok(()), refuse_division)
    }

    /// Ends the vote of party `id` and closes its windows. Everybody but `by` reads why.
    fn fail_ballot(&mut self, id: u64, by: i32, why: &Failure) -> io::Result<()> {
        let Some(ballot) = self.ballots.remove(&id) else {
            return Ok(());
        };
        let (closed, refused) = match ballot.motion {
            Motion::Kick(_) => (
                S_CANCEL_PARTY_MEMBER_BAN {}.encode()?,
                "SMT_REJECT_VOTE_PARTYPLAYER_BAN",
            ),
            Motion::Dismiss => (
                S_CANCEL_VOTE_DISMISS_PARTY {}.encode()?,
                "SMT_REJECT_VOTE_PARTY_DISMISS",
            ),
            Motion::Rule => (
                S_CANCEL_PARTY_LOOTING_METHOD_VOTE {}.encode()?,
                "SMT_PARTY_BALLOT_ROUTINGRULES_DISSENT",
            ),
            Motion::Reset => (
                S_CANCEL_VOTE_RESET_ALL_DUNGEON {}.encode()?,
                "SMT_REJECT_VOTE_PARTY_DUNGEONRESET",
            ),
        };
        // This text spells the name of its parameter differently.
        let parameter = if ballot.motion == Motion::Rule {
            "USERNAME"
        } else {
            "UserName"
        };
        for member in self.groups.get(&id).into_iter().flatten() {
            if ballot.motion == Motion::Kick(member.id) {
                continue;
            }
            send(member, closed.clone());
            if member.id == by {
                continue;
            }
            match why {
                Failure::Refused(name) => notice(member, refused, &[(parameter, name)])?,
                Failure::Withdrawn => notice(member, "SMT_CANCEL_VOTE_PARTYMASTER", &[])?,
                Failure::Void => {}
            }
        }
        Ok(())
    }

    /// `player` has left party `id` or the world. The vote does not wait for its answer.
    pub(super) fn leave_ballot(&mut self, id: u64, player: i32) -> io::Result<()> {
        let Some(ballot) = self.ballots.get_mut(&id) else {
            return Ok(());
        };
        ballot.waiting.remove(&player);
        if ballot.asker == player {
            return self.fail_ballot(id, player, &Failure::Withdrawn);
        }
        let member = self.groups[&id].iter().any(|member| member.id == player);
        if ballot.motion == Motion::Kick(player) && !member {
            return self.fail_ballot(id, player, &Failure::Void);
        }
        self.count_ballot(id)
    }

    /// Party `id` has a new leader: what the former one wanted is no longer asked.
    pub(super) fn lead_ballot(&mut self, id: u64) -> io::Result<()> {
        match self.ballots.get(&id) {
            Some(ballot) if !matches!(ballot.motion, Motion::Kick(_)) => {
                let asker = ballot.asker;
                self.fail_ballot(id, asker, &Failure::Withdrawn)
            }
            _ => Ok(()),
        }
    }

    /// Party `id` is no more.
    pub(super) fn end_ballot(&mut self, id: u64) -> io::Result<()> {
        self.last_kills.remove(&id);
        self.fail_ballot(id, 0, &Failure::Void)
    }

    /// Takes the silence of members whose time is over as a no.
    pub fn expire_ballots(&mut self, now: Instant) -> io::Result<()> {
        let late = self.ballots.iter().filter(|(_, ballot)| now >= ballot.ends);
        for id in late.map(|(&id, _)| id).collect::<Vec<_>>() {
            let waiting = &self.ballots[&id].waiting;
            let mut members = self.groups[&id].iter().map(|member| member.id);
            if let Some(silent) = members.find(|member| waiting.contains(member)) {
                self.refuse_ballot(id, silent)?;
            }
        }
        Ok(())
    }
}

fn remaining(until: Instant, now: Instant) -> Option<Duration> {
    until.checked_duration_since(now).filter(|it| !it.is_zero())
}

/// The window of a vote: the member who asked sees that it runs, the others are asked.
fn question(
    motion: Motion,
    rule: Option<&C_PARTY_LOOTING_METHOD>,
    asker: bool,
    needed: i32,
) -> io::Result<Vec<u8>> {
    match motion {
        Motion::Kick(target) => S_ASK_BANNING_PARTY_MEMBER {
            PlayerId: target as u32,
            Asker: asker,
            Everybody: true,
            Needed: needed,
            ..Default::default()
        }
        .encode(),
        Motion::Dismiss => S_VOTE_DISMISS_PARTY { Leader: asker }.encode(),
        Motion::Reset => S_VOTE_RESET_ALL_DUNGEON { Leader: asker }.encode(),
        Motion::Rule => {
            let rule = rule.cloned().unwrap_or_default();
            S_PARTY_LOOTING_METHOD_VOTE {
                MethodLoot: rule.MethodLoot,
                RareGrade: rule.RareGrade,
                MethodRare: rule.MethodRare,
                RareEquipment: rule.RareEquipment,
                RareClass: rule.RareClass,
                MethodBound: rule.MethodBound,
                NoCombat: rule.NoCombat,
                Leader: asker,
            }
            .encode()
        }
    }
}

#[cfg(test)]
mod tests {
    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::party::testing::player;

    type Inbox = mpsc::Receiver<Vec<u8>>;

    /// A party of `count`, led by player 1, with their inboxes emptied.
    fn party(count: i32) -> (Directory, u64, Vec<Inbox>) {
        let mut parties = Directory::default();
        let (mut members, mut inboxes) = (Vec::new(), Vec::new());
        for id in 1..=count {
            let (member, inbox, _) = player(id);
            members.push(member);
            inboxes.push(inbox);
        }
        let leader = members.remove(0);
        parties.gm_make_party(leader, members).unwrap();
        let id = parties.group(1).unwrap();
        inboxes.iter_mut().for_each(|inbox| drop(codes(inbox)));
        (parties, id, inboxes)
    }

    fn codes(inbox: &mut Inbox) -> Vec<u16> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .map(|frame| field_u16(&frame, 2).unwrap())
            .collect()
    }

    fn members(parties: &Directory) -> Vec<i32> {
        parties.members(1).iter().map(|member| member.id).collect()
    }

    const ASK: u16 = S_ASK_BANNING_PARTY_MEMBER::OPCODE;
    const CLOSE: u16 = S_CANCEL_PARTY_MEMBER_BAN::OPCODE;
    const SAYS: u16 = S_SYSTEM_MESSAGE::OPCODE;

    #[tokio::test(start_paused = true)]
    async fn everybody_but_the_one_concerned_is_asked_and_has_to_agree() {
        let (mut parties, id, mut inboxes) = party(4);
        // Any member may ask, not only the leader.
        parties.ask_kick(id, 2, 4).unwrap();
        assert_eq!(codes(&mut inboxes[0]), [ASK]);
        assert_eq!(codes(&mut inboxes[1]), [ASK]);
        assert!(codes(&mut inboxes[3]).is_empty(), "he hears nothing of it");
        let kick = Motion::Kick(4);
        // Only answers of those who were asked count, once each, and to this question.
        for (voter, motion) in [
            (4, kick),
            (1, Motion::Dismiss),
            (1, Motion::Kick(3)),
            (2, kick),
        ] {
            parties.answer_ballot(voter, motion, true).unwrap();
        }
        parties.answer_ballot(1, kick, true).unwrap();
        parties.answer_ballot(1, kick, false).unwrap();
        assert_eq!(members(&parties), [1, 2, 3, 4]);
        parties.answer_ballot(3, kick, true).unwrap();
        assert_eq!(members(&parties), [1, 2, 3]);
        let told = codes(&mut inboxes[3]);
        assert_eq!(told[0], S_BAN_PARTY::OPCODE);
        assert!(!told.contains(&S_LEAVE_PARTY::OPCODE));
        let told = codes(&mut inboxes[0]);
        assert_eq!(
            told[..2],
            [S_COMPLETE_VOTE::OPCODE, S_BAN_PARTY_MEMBER::OPCODE]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_no_silence_or_a_change_of_mind_end_the_vote() {
        let (mut parties, id, mut inboxes) = party(4);
        parties.ask_kick(id, 1, 4).unwrap();
        parties.answer_ballot(3, Motion::Kick(4), false).unwrap();
        // Who refuses reads no message.
        assert_eq!(codes(&mut inboxes[0]), [ASK, CLOSE, SAYS]);
        assert_eq!(codes(&mut inboxes[2]), [ASK, CLOSE]);
        assert!(codes(&mut inboxes[3]).is_empty());

        // She may not ask again at once, but somebody else may.
        parties.ask_kick(id, 1, 4).unwrap();
        assert_eq!(codes(&mut inboxes[0]), [SAYS]);
        parties.ask_kick(id, 2, 4).unwrap();
        parties.answer_ballot(2, Motion::Kick(4), false).unwrap();
        assert_eq!(codes(&mut inboxes[0]), [ASK, CLOSE, SAYS]);

        parties.ask_kick(id, 3, 4).unwrap();
        parties.answer_ballot(1, Motion::Kick(4), true).unwrap();
        let start = Instant::now();
        parties.expire_ballots(start + VOTE_TIME / 2).unwrap();
        assert!(parties.is_voting(id));
        parties.expire_ballots(start + VOTE_TIME).unwrap();
        assert!(!parties.is_voting(id));
        assert_eq!(members(&parties).len(), 4);

        tokio::time::advance(kick_pause()).await;
        parties.ask_kick(id, 1, 4).unwrap();
        assert!(parties.is_voting(id));
    }

    #[tokio::test(start_paused = true)]
    async fn a_party_votes_about_one_thing_at_a_time() {
        let (mut parties, id, mut inboxes) = party(4);
        parties.ask_kick(id, 2, 4).unwrap();
        inboxes.iter_mut().for_each(|inbox| drop(codes(inbox)));
        parties.ask_kick(id, 3, 2).unwrap();
        assert_eq!(codes(&mut inboxes[2]), [SAYS]);
        parties.ask_dismiss(id).unwrap();
        assert_eq!(codes(&mut inboxes[0]), [SAYS]);
        assert!(codes(&mut inboxes[1]).is_empty());

        // Refused before it began, the other vote costs no pause.
        parties.answer_ballot(1, Motion::Kick(4), false).unwrap();
        parties.ask_dismiss(id).unwrap();
        assert_eq!(parties.ballots[&id].motion, Motion::Dismiss);
        parties.answer_ballot(2, Motion::Kick(4), true).unwrap();
        for voter in [2, 3, 4] {
            assert!(!parties.groups.is_empty());
            parties.answer_ballot(voter, Motion::Dismiss, true).unwrap();
        }
        assert!(parties.groups.is_empty() && parties.ballots.is_empty());
        assert!(parties.last_kills.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn who_goes_away_does_not_hold_up_the_vote() {
        // Offline members are not asked.
        let (mut parties, id, mut inboxes) = party(5);
        parties.disconnect(5);
        parties.ask_kick(id, 2, 4).unwrap();
        parties.answer_ballot(1, Motion::Kick(4), true).unwrap();
        // The last one who was asked loses the connection.
        parties.disconnect(3);
        assert_eq!(members(&parties), [1, 2, 3, 5]);

        // The one who asked leaves: nothing happens to the other.
        inboxes.iter_mut().for_each(|inbox| drop(codes(inbox)));
        parties.ask_kick(id, 1, 3).unwrap();
        parties.leave(1).unwrap();
        let told = codes(&mut inboxes[1]);
        assert!(told.contains(&CLOSE) && !parties.is_voting(id));

        // A new leader does not decide about the end of the party for the former one.
        let (mut parties, id, _inboxes) = party(4);
        parties.ask_dismiss(id).unwrap();
        parties.set_leader(id, 1).unwrap();
        assert!(!parties.is_voting(id));
        parties.ask_kick(id, 1, 4).unwrap();
        parties.set_leader(id, 1).unwrap();
        assert!(parties.is_voting(id), "a kick is no matter of the leader");
        parties.leave(4).unwrap();
        assert!(!parties.is_voting(id));

        // The vote passes in the moment in which its last voter leaves.
        let (mut parties, id, _inboxes) = party(3);
        parties.ask_dismiss(id).unwrap();
        parties.answer_ballot(2, Motion::Dismiss, true).unwrap();
        parties.leave(3).unwrap();
        assert!(parties.groups.is_empty());

        // Of two who are left, only the leader kicks.
        let (mut parties, id, _inboxes) = party(3);
        parties.ask_kick(id, 3, 1).unwrap();
        parties.leave(2).unwrap();
        assert_eq!(members(&parties), [1, 3]);
        parties.ask_kick(id, 3, 1).unwrap();
        assert_eq!(members(&parties), [1, 3]);
        parties.ask_kick(id, 1, 3).unwrap();
        assert!(parties.groups.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn nobody_is_kicked_right_after_a_kill() {
        let (mut parties, id, mut inboxes) = party(3);
        parties.note_kill(2, Instant::now());
        parties.ask_kick(id, 1, 3).unwrap();
        assert_eq!(codes(&mut inboxes[0]), [SAYS]);
        assert!(!parties.is_voting(id));
        tokio::time::advance(fight_pause()).await;
        parties.ask_kick(id, 1, 3).unwrap();
        assert!(parties.is_voting(id));
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_looting_rule_needs_everybody_and_the_leader_who_asked() {
        let rule = |method| C_PARTY_LOOTING_METHOD {
            MethodLoot: method,
            ..Default::default()
        };
        // Two vote about it as well.
        let (mut parties, id, _inboxes) = party(2);
        let before = parties.rule(id).MethodLoot;
        let other = 1 - before;
        parties.ask_rule(id, rule(other)).unwrap();
        assert_eq!(parties.rule(id).MethodLoot, before);
        parties.answer_ballot(2, Motion::Rule, true).unwrap();
        assert_eq!(parties.rule(id).MethodLoot, other);

        // A no and a new leader leave the rule as it is.
        tokio::time::advance(LEADER_PAUSE).await;
        parties.ask_rule(id, rule(before)).unwrap();
        parties.answer_ballot(2, Motion::Rule, false).unwrap();
        tokio::time::advance(LEADER_PAUSE).await;
        parties.ask_rule(id, rule(before)).unwrap();
        parties.set_leader(id, 1).unwrap();
        parties.answer_ballot(2, Motion::Rule, true).unwrap();
        parties.answer_ballot(1, Motion::Rule, true).unwrap();
        assert_eq!(parties.rule(id).MethodLoot, other);

        // Nobody has to agree who is not there.
        parties.disconnect(1);
        parties.ask_rule(id, rule(before)).unwrap();
        assert_eq!(parties.rule(id).MethodLoot, before);
        assert!(!parties.is_voting(id));
    }

    #[tokio::test(start_paused = true)]
    async fn a_leader_cannot_flood_the_party_with_votes() {
        let (mut parties, id, mut inboxes) = party(3);
        for _ in 0..50 {
            parties.ask_dismiss(id).unwrap();
            parties.answer_ballot(1, Motion::Dismiss, false).unwrap();
        }
        let asked = codes(&mut inboxes[1]);
        let windows = asked
            .iter()
            .filter(|&&code| code == S_VOTE_DISMISS_PARTY::OPCODE);
        assert_eq!(windows.count(), 1);
    }
}
