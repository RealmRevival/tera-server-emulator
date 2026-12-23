// SPDX-License-Identifier: AGPL-3.0-only
//! Parties that go into a dungeon of the instance matching window. Every member is asked
//! (`S_FIN_INTER_PARTY_MATCH`) and enters on its own (`C_ENTER_DUNGEON`). The party has a copy
//! of the dungeon to itself; each member's entry counts once, however often it goes back in.
//! The run ends when nobody has been inside for [`answer_time`], after a clear at once.

use std::{
    collections::HashSet,
    io,
    time::{Duration, Instant},
};

use tera_datacenter::MatchRole;
use tera_protocol::{packets::*, wire::Packet};

use super::{Directory, send};
use crate::online::Player;

/// How long a member has to enter; the client counts down from the same number.
fn answer_time() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("matching_answer_sec"))
}

/// A dungeon of the window, with or without regard to roles.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct Content {
    pub dungeon: i32,
    pub free_roles: bool,
}

/// What a party is up to in a dungeon.
pub(super) struct Run {
    content: Content,
    /// Members of a full party.
    pub(super) seats: u32,
    roles: Vec<(i32, MatchRole)>,
    /// The number of its copy of the dungeon.
    copy: u64,
    /// Who has been on the run. What it costs and whether it is paid is in the store.
    been: HashSet<i32>,
    /// Somebody has been inside.
    begun: bool,
    cleared: bool,
    inside: HashSet<i32>,
    empty_since: Instant,
}

impl Directory {
    /// Sends the party of `members`, the leader first, to a dungeon with `seats` places: an
    /// existing party as it is, a lone player as a party of one. False when the party has
    /// changed in the meantime.
    pub fn start_run(
        &mut self,
        members: Vec<(Player, MatchRole)>,
        content: Content,
        seats: u32,
    ) -> io::Result<bool> {
        let Some((leader, _)) = members.first() else {
            return Ok(false);
        };
        let players: Vec<i32> = members.iter().map(|(player, _)| player.id).collect();
        let together = self.members(leader.id).iter().map(|member| member.id);
        if self.is_away(leader.id)
            || !(players.len() == 1 && self.group(leader.id).is_none())
                && !together.eq(players.iter().copied())
        {
            return Ok(false);
        }
        let id = match self.group(leader.id) {
            Some(id) => id,
            None => {
                self.next_id += 1;
                let id = u64::from(self.next_id) | (1 << 41);
                self.groups.insert(id, vec![leader.clone()]);
                id
            }
        };
        self.end_run(id);
        self.invites.retain(|_, invite| {
            !players.contains(&invite.sender.id) && !players.contains(&invite.recipient.id)
        });
        for &player in &players {
            self.board.joined(player);
        }
        self.next_copy += 1;
        self.runs.insert(
            id,
            Run {
                content,
                seats,
                roles: members
                    .iter()
                    .map(|(player, role)| (player.id, *role))
                    .collect(),
                copy: self.next_copy,
                been: HashSet::new(),
                begun: false,
                cleared: false,
                inside: HashSet::new(),
                empty_since: Instant::now(),
            },
        );
        self.publish(id)?;
        let question = S_FIN_INTER_PARTY_MATCH {
            Id: content.dungeon,
            FreeRoles: content.free_roles.into(),
            ..Default::default()
        }
        .encode()?;
        for (player, _) in &members {
            send(player, question.clone());
        }
        Ok(true)
    }

    /// The roles in party `id`, for its members' windows.
    pub(super) fn run_roles(&self, id: u64) -> io::Result<Option<Vec<u8>>> {
        self.runs
            .get(&id)
            .map(|run| {
                S_SYS_PARTY_INFO {
                    Members: run
                        .roles
                        .iter()
                        .map(|&(player, role)| SystemPartyMember {
                            PlayerId: player as u32,
                            Role: role as i32,
                            ..Default::default()
                        })
                        .collect(),
                }
                .encode()
            })
            .transpose()
    }

    fn run_of(&mut self, player: i32) -> Option<&mut Run> {
        let id = self.group(player)?;
        self.runs.get_mut(&id)
    }

    /// Whether `player`'s party is on its way to a dungeon or in one. Once all have come out
    /// again it may go somewhere else.
    pub fn is_away(&self, player: i32) -> bool {
        self.group(player)
            .and_then(|id| self.runs.get(&id))
            .is_some_and(|run| !run.begun || !run.inside.is_empty())
    }

    /// Whether `player`'s party may enter `dungeon` now.
    pub fn may_enter(&mut self, player: i32, dungeon: i32) -> bool {
        self.run_of(player)
            .is_some_and(|run| run.content.dungeon == dungeon)
    }

    /// `player` is about to be on continent `zone`. Returns the number of its party's copy of
    /// the dungeon there.
    pub fn moved(&mut self, player: i32, zone: i32) -> io::Result<Option<u64>> {
        let Some(run) = self.run_of(player) else {
            return Ok(None);
        };
        if run.content.dungeon == zone {
            run.inside.insert(player);
            run.begun = true;
            return Ok(Some(run.copy));
        }
        // Whoever comes out may go back in.
        if run.leave(player)
            && let Some(member) = self
                .members(player)
                .iter()
                .find(|member| member.id == player)
        {
            send(member, S_ENTER_DUNGEON_POP_UP_REOPEN {}.encode()?);
        }
        Ok(None)
    }

    /// The number of the copy of `dungeon` that `player`'s party has to itself, and whether the
    /// player has been on the run there before.
    pub fn copy_of(&mut self, player: i32, dungeon: i32) -> Option<(u64, bool)> {
        let run = self.run_of(player)?;
        (run.content.dungeon == dungeon).then(|| (run.copy, run.been.contains(&player)))
    }

    /// `player` is on the run in `dungeon` now.
    pub fn note_entry(&mut self, player: i32, dungeon: i32) {
        if let Some(run) = self.run_of(player)
            && run.content.dungeon == dungeon
        {
            run.been.insert(player);
        }
    }

    /// `player` has cleared `dungeon`.
    pub fn cleared(&mut self, player: i32, dungeon: i32) {
        if let Some(run) = self.run_of(player)
            && run.content.dungeon == dungeon
        {
            run.cleared = true;
        }
    }

    /// Whether the leader of party `id` may kick: in a matched party only inside the dungeon.
    pub(super) fn may_kick(&self, id: u64, leader: i32) -> bool {
        self.runs
            .get(&id)
            .is_none_or(|run| run.inside.contains(&leader))
    }

    /// `player` has left party `id`.
    pub(super) fn leave_run(&mut self, id: u64, player: i32) {
        if let Some(run) = self.runs.get_mut(&id) {
            run.roles.retain(|(member, _)| *member != player);
            run.leave(player);
        }
    }

    /// Ends the run of party `id` and its copy of the dungeon.
    pub(super) fn end_run(&mut self, id: u64) {
        if let Some(run) = self.runs.remove(&id) {
            self.ended_copies.push(run.copy);
        }
    }

    /// Ends the runs whose dungeon has been empty for too long, or is empty after a clear. The
    /// parties stay together.
    pub fn end_empty_runs(&mut self, now: Instant) -> io::Result<()> {
        let over: Vec<u64> = self
            .runs
            .iter()
            .filter(|(_, run)| {
                run.inside.is_empty() && (run.cleared || now >= run.empty_since + answer_time())
            })
            .map(|(&id, _)| id)
            .collect();
        for id in over {
            self.end_run(id);
            if self.groups[&id].len() == 1 {
                self.dissolve(id)?;
            } else {
                self.publish(id)?;
            }
        }
        Ok(())
    }

    /// The copies of dungeons whose runs have ended, except those that `occupied` still holds.
    pub fn take_ended_copies(&mut self, occupied: impl Fn(u64) -> bool) -> Vec<u64> {
        let (stay, over) = std::mem::take(&mut self.ended_copies)
            .into_iter()
            .partition(|&copy| occupied(copy));
        self.ended_copies = stay;
        over
    }
}

impl Run {
    /// Whether `player` was inside until now.
    fn leave(&mut self, player: i32) -> bool {
        let left = self.inside.remove(&player);
        if left && self.inside.is_empty() {
            self.empty_since = Instant::now();
        }
        left
    }
}

#[cfg(test)]
mod tests {
    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::party::testing::player;

    const DUNGEON: Content = Content {
        dungeon: 9087,
        free_roles: false,
    };

    /// The last roster `inbox` holds: whether it is of a matched party, its limit and members.
    fn roster(inbox: &mut mpsc::Receiver<Vec<u8>>) -> Option<(bool, u32, usize)> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .filter(|frame| field_u16(frame, 2).unwrap() == S_PARTY_MEMBER_LIST::OPCODE)
            .map(|frame| S_PARTY_MEMBER_LIST::decode(&frame).unwrap())
            .last()
            .map(|roster| {
                (
                    roster.InstanceMatching,
                    roster.MemberLimit,
                    roster.Members.len(),
                )
            })
    }

    #[test]
    fn a_run_ends_when_its_dungeon_has_been_empty_for_five_minutes() {
        let mut parties = Directory::default();
        let (alice, mut to_alice, _) = player(1);
        let (boris, _boris, _) = player(2);
        parties
            .gm_make_party(alice.clone(), vec![boris.clone()])
            .unwrap();
        let members = vec![(alice, MatchRole::Tank), (boris, MatchRole::Damage)];
        assert!(parties.start_run(members.clone(), DUNGEON, 3).unwrap());
        assert_eq!(roster(&mut to_alice), Some((true, 3, 2)));
        assert!(!parties.start_run(members.clone(), DUNGEON, 3).unwrap());
        assert!(!parties.may_enter(1, 9088) && parties.may_enter(1, 9087));

        // Both share a copy; going back in counts no second entry.
        let copy = parties.moved(1, 9087).unwrap();
        assert!(copy.is_some() && copy == parties.moved(2, 9087).unwrap());
        let known = |copy: Option<u64>, been| copy.map(|copy| (copy, been));
        assert_eq!(parties.copy_of(1, 9087), known(copy, false));
        parties.note_entry(1, 9087);
        assert_eq!(parties.copy_of(1, 9087), known(copy, true));
        assert_eq!(parties.copy_of(2, 9087), known(copy, false));
        assert_eq!(parties.copy_of(1, 9088), None);
        // Alice may go back in: her window can ask again.
        while to_alice.try_recv().is_ok() {}
        parties.moved(1, 7001).unwrap();
        let reopened = to_alice.try_recv().unwrap();
        assert_eq!(
            field_u16(&reopened, 2).unwrap(),
            S_ENTER_DUNGEON_POP_UP_REOPEN::OPCODE
        );
        let long_after = Instant::now() + 2 * answer_time();
        parties.end_empty_runs(long_after).unwrap();
        assert!(parties.is_away(1), "Boris is still inside");

        parties.moved(2, 7001).unwrap();
        let left = Instant::now();
        parties.end_empty_runs(left + answer_time() / 2).unwrap();
        assert!(parties.may_enter(1, 9087));
        parties.end_empty_runs(left + answer_time()).unwrap();
        assert!(!parties.may_enter(1, 9087));
        assert_eq!(roster(&mut to_alice), Some((false, 5, 2)));
        assert!(parties.take_ended_copies(|_| true).is_empty());
        assert_eq!(parties.take_ended_copies(|_| false), [copy.unwrap()]);

        // With everybody out the party need not wait to go again, to a new copy.
        parties.start_run(members.clone(), DUNGEON, 3).unwrap();
        let second = parties.moved(1, 9087).unwrap();
        assert_eq!(parties.copy_of(1, 9087), known(second, false));
        parties.note_entry(1, 9087);
        parties.moved(1, 7001).unwrap();
        assert!(!parties.is_away(1) && parties.start_run(members, DUNGEON, 3).unwrap());
        assert!(parties.moved(1, 9087).unwrap() != second);
        parties.cleared(1, 9087);
        parties.end_empty_runs(Instant::now()).unwrap();
        assert!(parties.may_enter(1, 9087), "Alice is still inside");
        let been = parties.copy_of(1, 9087).unwrap().1;
        assert!(!been, "a new run is a new entry");
        assert_eq!(parties.take_ended_copies(|_| false), [second.unwrap()]);
        parties.moved(1, 7001).unwrap();
        parties.end_empty_runs(Instant::now()).unwrap();
        assert!(!parties.may_enter(1, 9087));
    }

    #[test]
    fn a_party_that_has_changed_does_not_go() {
        let mut parties = Directory::default();
        let (alice, _alice, _) = player(1);
        let (boris, _boris, _) = player(2);
        let members = vec![(alice.clone(), MatchRole::Tank), (boris, MatchRole::Damage)];
        assert!(!parties.start_run(members, DUNGEON, 2).unwrap());
        let (clara, _clara, _) = player(3);
        parties.gm_make_party(alice.clone(), vec![clara]).unwrap();
        let alone = vec![(alice, MatchRole::Tank)];
        assert!(!parties.start_run(alone, DUNGEON, 2).unwrap());
    }

    #[test]
    fn a_party_of_one_and_its_copy_end_with_its_last_member() {
        let mut parties = Directory::default();
        let (alice, mut to_alice, _) = player(1);
        parties
            .start_run(vec![(alice, MatchRole::Damage)], DUNGEON, 3)
            .unwrap();
        assert_eq!(roster(&mut to_alice), Some((true, 3, 1)));
        let copy = parties.moved(1, 9087).unwrap().unwrap();
        parties.disconnect(1);
        assert!(parties.groups.is_empty() && parties.runs.is_empty());
        assert_eq!(parties.take_ended_copies(|_| false), [copy]);
    }
}
