// SPDX-License-Identifier: AGPL-3.0-only
//! Founding a guild (contract 10): the founder's party is asked, the first yes founds the
//! guild, and every later yes joins it.

use std::{
    collections::BTreeMap,
    io,
    time::{Duration, Instant},
};

use tera_protocol::{packets::*, wire::Packet};

use crate::online::{Online, game_id};

pub(crate) const CONTRACT: i32 = 10;
const DURATION: Duration = Duration::from_secs(20);

/// The guild a founder wants, with the request's own data for the others' question.
pub(crate) struct Proposal {
    pub founder: i32,
    pub founder_name: String,
    pub name: String,
    pub leader_rank: String,
    pub member_rank: String,
    pub data: Vec<u8>,
}

/// What came of a proposal so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Open,
    Founded(i32),
    Failed,
}

struct Founding {
    proposal: Proposal,
    /// Everyone who was asked, and what they said.
    answers: BTreeMap<i32, Option<bool>>,
    outcome: Outcome,
    expires: Instant,
}

/// Open proposals by contract ID.
#[derive(Default)]
pub(super) struct Foundings {
    next_id: i32,
    open: BTreeMap<i32, Founding>,
}

/// An answer that counts.
pub(crate) struct Answered<'a> {
    pub proposal: &'a Proposal,
    pub outcome: Outcome,
}

impl Online {
    /// Asks `members` whether to found the guild. A founder has one open proposal at a time.
    pub(crate) fn propose_guild(
        &mut self,
        proposal: Proposal,
        members: &[i32],
        now: Instant,
    ) -> io::Result<()> {
        let founder = proposal.founder;
        let foundings = &mut self.guilds.foundings;
        if foundings
            .open
            .values()
            .any(|open| open.proposal.founder == founder)
        {
            return Ok(());
        }
        foundings.next_id += 1;
        let id = foundings.next_id;
        let question = S_BEGIN_THROUGH_ARBITER_CONTRACT {
            SenderName: proposal.founder_name.clone(),
            Type: CONTRACT as u32,
            Id: id as u32,
            ArbiterId: id as u32,
            Data: proposal.data.clone(),
            ..Default::default()
        }
        .encode()?;
        foundings.open.insert(
            id,
            Founding {
                proposal,
                answers: members.iter().map(|&member| (member, None)).collect(),
                outcome: Outcome::Open,
                expires: now + DURATION,
            },
        );
        for &member in members {
            self.guilds.tell(member, std::slice::from_ref(&question));
        }
        Ok(())
    }

    /// Records the first answer of `member`. One who is in a guild by now has no say.
    pub(crate) fn answer_founding(
        &mut self,
        id: i32,
        member: i32,
        accept: bool,
        now: Instant,
    ) -> io::Result<Option<Answered<'_>>> {
        if self.guilds.tag(member).is_some() {
            return Ok(None);
        }
        let end = ending(id, accept)?;
        let guilds = &mut self.guilds;
        let Some(founding) = guilds
            .foundings
            .open
            .get_mut(&id)
            .filter(|founding| now < founding.expires)
        else {
            return Ok(None);
        };
        match founding.answers.get_mut(&member) {
            Some(answer @ None) => *answer = Some(accept),
            _ => return Ok(None),
        }
        if let Some(session) = guilds.sessions.get(&member) {
            let _ = session.mailbox.try_send(end);
        }
        Ok(Some(Answered {
            proposal: &founding.proposal,
            outcome: founding.outcome,
        }))
    }

    /// Notes what the first yes led to.
    pub(crate) fn set_founding_outcome(&mut self, id: i32, outcome: Outcome) {
        if let Some(founding) = self.guilds.foundings.open.get_mut(&id) {
            founding.outcome = outcome;
        }
    }

    /// Ends proposal `id` once everyone answered.
    pub(crate) fn finish_founding(&mut self, id: i32) -> io::Result<()> {
        let foundings = &mut self.guilds.foundings;
        if foundings
            .open
            .get(&id)
            .is_none_or(|founding| founding.answers.values().any(Option::is_none))
        {
            return Ok(());
        }
        let Some(founding) = foundings.open.remove(&id) else {
            return Ok(());
        };
        let founder = founding.proposal.founder;
        let (sender, accepted) = (game_id(founder), Some(true));
        let mut frames = Vec::new();
        if founding.answers.values().all(|&answer| answer == accepted) {
            frames.push(
                S_ACCEPT_CONTRACT {
                    SenderId: sender,
                    RecipientId: 0,
                    Type: CONTRACT,
                    Id: id,
                }
                .encode()?,
            );
        } else if founding.answers.values().all(|&answer| answer != accepted) {
            frames.push(
                S_REJECT_CONTRACT {
                    SenderId: sender,
                    RecipientId: 0,
                    Type: CONTRACT,
                    Id: id,
                }
                .encode()?,
            );
            frames.push(
                S_CREATE_GUILD_RESULT {
                    Guild: founding.proposal.name,
                    ..Default::default()
                }
                .encode()?,
            );
        }
        self.guilds.tell(founder, &frames);
        Ok(())
    }

    /// The founder takes the proposal back.
    pub(crate) fn cancel_founding(&mut self, founder: i32) -> io::Result<()> {
        let id = self
            .guilds
            .foundings
            .open
            .iter()
            .find_map(|(&id, open)| (open.proposal.founder == founder).then_some(id));
        let Some(id) = id else {
            return Ok(());
        };
        let frame = S_CANCEL_CONTRACT {
            SenderId: game_id(founder),
            RecipientId: 0,
            Type: CONTRACT,
            Id: id,
        }
        .encode()?;
        self.close_founding(id, frame)
    }

    /// Ends the proposals nobody answered in time.
    pub(crate) fn expire_foundings(&mut self, now: Instant) -> io::Result<()> {
        let expired: Vec<(i32, i32)> = self
            .guilds
            .foundings
            .open
            .iter()
            .filter(|(_, founding)| founding.expires <= now)
            .map(|(&id, founding)| (id, founding.proposal.founder))
            .collect();
        for (id, founder) in expired {
            let frame = S_TIMEOVER_CONTRACT {
                SenderId: game_id(founder),
                RecipientId: 0,
                Type: CONTRACT,
                Id: id,
            }
            .encode()?;
            self.close_founding(id, frame)?;
        }
        Ok(())
    }

    /// Drops proposal `id`, tells its founder why and closes the questions still open.
    fn close_founding(&mut self, id: i32, frame: Vec<u8>) -> io::Result<()> {
        let Some(founding) = self.guilds.foundings.open.remove(&id) else {
            return Ok(());
        };
        self.guilds.tell(founding.proposal.founder, &[frame]);
        let end = [ending(id, false)?];
        for (&member, answer) in &founding.answers {
            if answer.is_none() {
                self.guilds.tell(member, &end);
            }
        }
        Ok(())
    }
}

/// Closes the question on a member's screen.
fn ending(id: i32, accepted: bool) -> io::Result<Vec<u8>> {
    S_END_THROUGH_ARBITER_CONTRACT {
        Type: CONTRACT as u32,
        Id: id as u32,
        Success: accepted,
    }
    .encode()
}

#[cfg(test)]
mod tests {
    use tera_protocol::{field_u16, opcode};
    use tokio::sync::mpsc;

    use super::*;

    type Inbox = mpsc::Receiver<Vec<u8>>;

    /// Alice (1) asks Boris (2) and Clara (3).
    fn proposal(now: Instant) -> (Online, [Inbox; 3]) {
        let mut online = Online::default();
        let inboxes = [1, 2, 3].map(|id| {
            let (mailbox, inbox) = mpsc::channel(16);
            online.guilds.admit(id, None, mailbox);
            online.guilds.enter(id);
            inbox
        });
        let proposal = Proposal {
            founder: 1,
            founder_name: "Alice".into(),
            name: "Wolves".into(),
            leader_rank: "Master".into(),
            member_rank: "Recruit".into(),
            data: vec![7; 138],
        };
        online.propose_guild(proposal, &[2, 3], now).unwrap();
        (online, inboxes)
    }

    fn opcodes(inbox: &mut Inbox) -> Vec<u16> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .map(|frame| field_u16(&frame, 2).unwrap())
            .collect()
    }

    #[test]
    fn a_proposal_nobody_answers_ends_after_twenty_seconds() {
        let now = Instant::now();
        let (mut online, [mut alice, mut boris, mut clara]) = proposal(now);
        let question = boris.try_recv().unwrap();
        let question = S_BEGIN_THROUGH_ARBITER_CONTRACT::decode(&question).unwrap();
        assert_eq!((question.SenderName.as_str(), question.Type), ("Alice", 10));
        assert_eq!(question.Data, [7; 138]);
        online
            .answer_founding(1, 2, false, now + DURATION / 2)
            .unwrap()
            .unwrap();
        online.expire_foundings(now + DURATION / 2).unwrap();
        assert!(opcodes(&mut alice).is_empty());
        online.expire_foundings(now + DURATION).unwrap();
        assert_eq!(opcodes(&mut alice), [opcode::S_TIMEOVER_CONTRACT]);
        // Boris has answered: only Clara's question is still to be closed.
        let end = opcode::S_END_THROUGH_ARBITER_CONTRACT;
        assert_eq!(opcodes(&mut boris), [end]);
        assert_eq!(
            opcodes(&mut clara),
            [opcode::S_BEGIN_THROUGH_ARBITER_CONTRACT, end]
        );
        assert!(
            online
                .answer_founding(1, 3, true, now + DURATION)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn everyone_answers_once_and_the_founder_hears_the_outcome() {
        let now = Instant::now();
        let (mut online, [mut alice, ..]) = proposal(now);
        assert!(online.answer_founding(1, 1, true, now).unwrap().is_none());
        for (member, accept) in [(2, true), (3, true)] {
            assert!(
                online
                    .answer_founding(1, member, accept, now)
                    .unwrap()
                    .is_some()
            );
            assert!(
                online
                    .answer_founding(1, member, !accept, now)
                    .unwrap()
                    .is_none()
            );
            online.finish_founding(1).unwrap();
        }
        assert_eq!(opcodes(&mut alice), [opcode::S_ACCEPT_CONTRACT]);

        let (mut online, [mut alice, ..]) = proposal(now);
        for member in [2, 3] {
            online.answer_founding(1, member, false, now).unwrap();
            online.finish_founding(1).unwrap();
        }
        assert_eq!(
            opcodes(&mut alice),
            [opcode::S_REJECT_CONTRACT, opcode::S_CREATE_GUILD_RESULT]
        );
    }
}
