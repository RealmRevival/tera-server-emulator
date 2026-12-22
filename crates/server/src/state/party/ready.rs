// SPDX-License-Identifier: AGPL-3.0-only
//! The ready check of a party (`C_CHECK_TO_READY_PARTY`). The leader starts it and counts as
//! ready; the others are asked. Every answer goes to the whole party, and the check ends when
//! all have answered or after [`CHECK_TIME`]. Whoever does not answer or leaves is not ready.

use std::{
    io,
    time::{Duration, Instant},
};

use tera_protocol::{packets::*, wire::Packet};

use super::{Directory, send};

const CHECK_TIME: Duration = Duration::from_secs(60);

/// The ready checks of a party: one at a time, each with its own number.
#[derive(Default)]
pub(super) struct ReadyCheck {
    /// The number of the running check, or of the next one.
    number: i32,
    /// When the running check ends.
    deadline: Option<Instant>,
    /// The members when the check began, with their answers.
    answers: Vec<(i32, Option<bool>)>,
}

impl ReadyCheck {
    /// The answers known so far; `start` asks the receiver.
    fn progress(&self, start: bool) -> io::Result<Vec<u8>> {
        S_CHECK_TO_READY_PARTY {
            Members: self
                .answers
                .iter()
                .filter_map(|&(member, answer)| {
                    Some(ReadyMember {
                        PlayerId: member as u32,
                        Ready: answer?,
                        ..Default::default()
                    })
                })
                .collect(),
            Check: self.number,
            Start: start,
        }
        .encode()
    }
}

impl Directory {
    /// The leader of party `id` asks everybody whether they are ready. Ignored while a check
    /// runs.
    pub(super) fn start_check(&mut self, id: u64) -> io::Result<()> {
        let members = &self.groups[&id];
        let check = self.checks.entry(id).or_default();
        if check.deadline.is_some() {
            return Ok(());
        }
        check.deadline = Some(Instant::now() + CHECK_TIME);
        check.answers = members.iter().map(|member| (member.id, None)).collect();
        check.answers[0].1 = Some(true);
        // The leader has answered already and only sees the state.
        for (index, member) in members.iter().enumerate() {
            send(member, check.progress(index != 0)?);
        }
        Ok(())
    }

    /// `C_CHECK_TO_READY_PARTY_ANSWER`: one answer per member, to the running check only.
    pub(super) fn answer_check(&mut self, player: i32, packet: &[u8]) -> io::Result<()> {
        let request = C_CHECK_TO_READY_PARTY_ANSWER::decode(packet)?;
        match self.group(player) {
            Some(id)
                if self.checks.get(&id).is_some_and(|check| {
                    check.deadline.is_some() && check.number == request.Check
                }) =>
            {
                self.settle_check(id, Some(player), request.Ready)
            }
            _ => Ok(()),
        }
    }

    /// Records `ready` for `player`, or for everybody who has not answered, and shows it. Ends
    /// the check when no answer is missing any more.
    pub(super) fn settle_check(
        &mut self,
        id: u64,
        player: Option<i32>,
        ready: bool,
    ) -> io::Result<()> {
        let (Some(members), Some(check)) = (self.groups.get(&id), self.checks.get_mut(&id)) else {
            return Ok(());
        };
        if check.deadline.is_none() {
            return Ok(());
        }
        let mut changed = false;
        for (member, answer) in &mut check.answers {
            if answer.is_none() && player.is_none_or(|player| player == *member) {
                *answer = Some(ready);
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        let progress = check.progress(false)?;
        for member in members {
            send(member, progress.clone());
        }
        if check.answers.iter().any(|(_, answer)| answer.is_none()) {
            return Ok(());
        }
        check.number = check.number.wrapping_add(1);
        check.deadline = None;
        let everybody = check
            .answers
            .drain(..)
            .all(|(_, answer)| answer == Some(true));
        let end = S_CHECK_TO_READY_PARTY_FIN {
            Check: check.number,
            Ready: everybody,
        }
        .encode()?;
        for member in members {
            send(member, end.clone());
        }
        Ok(())
    }

    /// `player` has left party `id`: they are not ready, even if they said so before.
    pub(super) fn leave_check(&mut self, id: u64, player: i32) -> io::Result<()> {
        if let Some(check) = self.checks.get_mut(&id) {
            for (member, answer) in &mut check.answers {
                if *member == player {
                    *answer = None;
                }
            }
        }
        self.settle_check(id, Some(player), false)
    }

    /// Ends the checks whose time is over; whoever has not answered is not ready.
    pub fn expire_checks(&mut self, now: Instant) -> io::Result<()> {
        let expired: Vec<u64> = self
            .checks
            .iter()
            .filter(|(_, check)| check.deadline.is_some_and(|deadline| deadline <= now))
            .map(|(&id, _)| id)
            .collect();
        for id in expired {
            self.settle_check(id, None, false)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::online::Player;

    fn player(id: i32) -> (Player, mpsc::Receiver<Vec<u8>>) {
        let (mailbox, inbox) = mpsc::channel(64);
        let player = Player {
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
            shields: Default::default(),
            mailbox,
            work_mailbox: mpsc::channel(1).0,
            avatar: Arc::default(),
            heading: 0,
            displayed: Default::default(),
            companion: None,
            displayed_companions: Default::default(),
            pending_despawns: Vec::new(),
            visible_npcs: Default::default(),
            damage_guard: Default::default(),
            reaction: None,
            skill_hit_invincibility: None,
            block: Default::default(),
            in_combat: false,
            pve_damaged_at: None,
            pve_cleared_at: None,
            recent_skills: Default::default(),
            duel: None,
        };
        (player, inbox)
    }

    /// The ends of ready checks `inbox` holds: number and result.
    fn ends(inbox: &mut mpsc::Receiver<Vec<u8>>) -> Vec<(i32, bool)> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .filter(|frame| field_u16(frame, 2).unwrap() == S_CHECK_TO_READY_PARTY_FIN::OPCODE)
            .map(|frame| S_CHECK_TO_READY_PARTY_FIN::decode(&frame).unwrap())
            .map(|end| (end.Check, end.Ready))
            .collect()
    }

    #[test]
    fn a_check_ends_after_a_minute_without_the_missing_answers() {
        let mut parties = Directory::default();
        let ((alice, mut inbox), (boris, _boris)) = (player(1), player(2));
        parties.gm_make_party(alice, vec![boris]).unwrap();
        let id = parties.group(1).unwrap();
        parties.start_check(id).unwrap();
        let now = Instant::now();
        parties.expire_checks(now + CHECK_TIME / 2).unwrap();
        assert!(ends(&mut inbox).is_empty());
        parties.expire_checks(now + CHECK_TIME).unwrap();
        assert_eq!(ends(&mut inbox), [(1, false)]);

        // An answer to the old check does not count for the next one.
        parties.start_check(id).unwrap();
        let answer = |check| {
            C_CHECK_TO_READY_PARTY_ANSWER {
                Check: check,
                Ready: true,
            }
            .encode()
            .unwrap()
        };
        parties.answer_check(2, &answer(0)).unwrap();
        assert!(ends(&mut inbox).is_empty());
        parties.answer_check(2, &answer(1)).unwrap();
        assert_eq!(ends(&mut inbox), [(2, true)]);
        parties.expire_checks(now + 2 * CHECK_TIME).unwrap();
        assert!(ends(&mut inbox).is_empty());
    }
}
