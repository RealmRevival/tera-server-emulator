// SPDX-License-Identifier: AGPL-3.0-only
//! Parties that go into a dungeon of the instance matching window. Every member is asked
//! (`S_FIN_INTER_PARTY_MATCH`) and enters on its own (`C_ENTER_DUNGEON`). The party has a copy
//! of the dungeon to itself; each member's entry counts once, however often it goes back in.
//! The run ends when nobody has been inside for [`answer_time`], after a clear at once.

use std::{
    collections::{HashMap, HashSet},
    io,
    time::Duration,
};
use tokio::time::Instant;

use tera_datacenter::{Composition, MatchRole};
use tera_protocol::{packets::*, wire::Packet};

use super::{CopyId, CopyKind, Directory, send};
use crate::online::Player;

/// How long a member has to enter; the client counts down from the same number.
pub(super) fn answer_time() -> Duration {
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
    pub(super) content: Content,
    /// Members of a full party.
    pub(super) seats: u32,
    pub(super) roles: Vec<(i32, MatchRole)>,
    /// Its copy of the dungeon.
    pub(super) copy: CopyId,
    /// Who has been on the run. What it costs and whether it is paid is in the store.
    been: HashSet<i32>,
    /// Who has had what a newcomer gets once in a copy.
    pub(super) welcomed: HashSet<i32>,
    /// Who has set out for it.
    entered: HashSet<i32>,
    pub(super) cleared: bool,
    /// The pool has made the party for this run, and it ends with it.
    pub(super) made: bool,
    /// Members from the pool: who leaves before the dungeon is cleared is a dropout.
    pub(super) strangers: HashSet<i32>,
    /// When a member from the pool is kicked unless it has entered.
    pub(super) deadlines: HashMap<i32, Instant>,
    /// The full party, while it looks for more members.
    pub(super) recruits: Option<Composition>,
    /// Who does not want to join.
    pub(super) refused: HashSet<i32>,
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
        if !self.are_all_there(&members) {
            return Ok(false);
        }
        self.begin_run(members, content, seats)
    }

    /// Whether none of `members` has left the world since they were looked up. Whoever is
    /// leaving has closed its mailbox and may still wait for this directory.
    pub(super) fn are_all_there(&self, members: &[(Player, MatchRole)]) -> bool {
        let mut members = members.iter();
        members.all(|(player, _)| !self.is_absent(player.id) && !player.mailbox.is_closed())
    }

    /// Starts the run of a party whose members are known to have been there. One who leaves now
    /// is away from it like anybody else.
    pub(super) fn begin_run(
        &mut self,
        members: Vec<(Player, MatchRole)>,
        content: Content,
        seats: u32,
    ) -> io::Result<bool> {
        let Some((leader, _)) = members.first() else {
            return Ok(false);
        };
        let players: Vec<i32> = members.iter().map(|(player, _)| player.id).collect();
        let raid = self.raid_size(leader.id).is_some();
        if raid || self.is_away(leader.id) || !self.are_a_party(&players) {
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
        self.end_run(id)?;
        for &player in &players {
            self.leave_queue(player, "SMT_DUNGEONMATCHING_CANCEL2")?;
        }
        self.invites.retain(|_, invite| {
            !players.contains(&invite.sender.id) && !players.contains(&invite.recipient.id)
        });
        for &player in &players {
            self.board.joined(player);
        }
        let copy = self.copies.next(CopyKind::Matched);
        self.runs.insert(
            id,
            Run {
                content,
                seats,
                roles: members
                    .iter()
                    .map(|(player, role)| (player.id, *role))
                    .collect(),
                copy,
                been: HashSet::new(),
                welcomed: HashSet::new(),
                entered: HashSet::new(),
                cleared: false,
                made: false,
                strangers: HashSet::new(),
                deadlines: HashMap::new(),
                recruits: None,
                refused: HashSet::new(),
                inside: HashSet::new(),
                empty_since: Instant::now(),
            },
        );
        self.publish(id)?;
        let question = self.runs[&id].question()?;
        for (player, _) in &members {
            send(player, question.clone());
        }
        Ok(true)
    }

    /// Whether `players`, the leader first, are a whole party, or one of them is in none.
    pub(super) fn are_a_party(&self, players: &[i32]) -> bool {
        let Some(&leader) = players.first() else {
            return false;
        };
        let members = self.members(leader).iter().map(|member| member.id);
        members.eq(players.iter().copied()) || (players.len() == 1 && self.group(leader).is_none())
    }

    /// The pool has made party `id` for its run.
    pub(super) fn bind_run(&mut self, id: u64) -> io::Result<()> {
        if let Some(run) = self.runs.get_mut(&id) {
            run.made = true;
            let deadline = Instant::now() + answer_time();
            run.strangers = run.roles.iter().map(|&(member, _)| member).collect();
            run.deadlines = run.strangers.iter().map(|&one| (one, deadline)).collect();
            for member in &self.groups[&id] {
                super::rolls::notice(member, "SMT_DUNGEONMATCHING_SECESSION_PENALTY", &[])?;
            }
        }
        Ok(())
    }

    /// `player` leaves its party of its own accord.
    pub(super) fn desert(&mut self, player: i32) {
        if self
            .run_of(player)
            .is_some_and(|run| run.strangers.contains(&player) && !run.cleared)
        {
            self.dropouts.insert(player);
        }
    }

    /// Whether `player` has become a dropout; asked once.
    pub fn take_dropout(&mut self, player: i32) -> bool {
        self.dropouts.remove(&player)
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

    /// Whether `player`'s party is on its way to a dungeon or in one. Friends may go somewhere
    /// else once all have come out again; those with members from the pool do not.
    pub fn is_away(&self, player: i32) -> bool {
        self.group(player)
            .and_then(|id| self.runs.get(&id))
            .is_some_and(|run| {
                run.has_strangers() || run.entered.is_empty() || !run.inside.is_empty()
            })
    }

    /// Whether `player`'s party may enter `dungeon` now.
    pub fn may_enter(&mut self, player: i32, dungeon: i32) -> bool {
        self.run_of(player)
            .is_some_and(|run| run.content.dungeon == dungeon)
    }

    /// Brings `player` onto the run of its party in the dungeon `zone`, if it has one. Returns
    /// its copy.
    pub(super) fn enter_copy(&mut self, player: i32, zone: i32) -> Option<CopyId> {
        let run = self.run_of(player)?;
        (run.content.dungeon == zone).then(|| {
            run.inside.insert(player);
            run.entered.insert(player);
            run.copy
        })
    }

    /// `player` is about to be on continent `zone`. Returns the copy of the dungeon there that it
    /// comes into: **the one place that decides that**, whatever way it came.
    pub fn moved(&mut self, player: i32, zone: i32) -> io::Result<Option<CopyId>> {
        // Nobody waits for a dungeon while it is in one.
        if tera_assets::dungeon_place(zone).is_some() {
            self.leave_queue(player, "SMT_DUNGEONMATCHING_CANCEL")?;
        }
        self.end_visit(player, zone);
        // Whoever stands in a copy with a right stays there.
        let around = self.guest_copy(player, zone);
        let around = around.or_else(|| self.copy_around(player, zone).map(|(copy, _)| copy));
        if around.is_none()
            && let Some(copy) = self.enter_copy(player, zone)
        {
            self.step_into(player, Some(copy));
            return Ok(Some(copy));
        }
        let copy = around.or_else(|| self.place(player, zone));
        self.step_into(player, copy);
        // Whoever comes out may go back in.
        if self.run_of(player).is_some_and(|run| run.leave(player))
            && let Some(member) = self
                .members(player)
                .iter()
                .find(|member| member.id == player)
        {
            send(member, S_ENTER_DUNGEON_POP_UP_REOPEN {}.encode()?);
        }
        Ok(copy)
    }

    /// The copy of `dungeon` that `player` would come into, if there is one, and whether the
    /// player has been in it before.
    pub fn copy_of(&self, player: i32, dungeon: i32) -> Option<(CopyId, bool)> {
        if let Some(copy) = self.guest_copy(player, dungeon) {
            return Some((copy, false));
        }
        let run = self.group(player).and_then(|id| self.runs.get(&id));
        let run = run.filter(|run| run.content.dungeon == dungeon);
        self.copy_around(player, dungeon)
            .or_else(|| run.map(|run| (run.copy, run.been.contains(&player))))
            .or_else(|| self.own_copy(player, dungeon))
    }

    /// The copy of the matched run that `player` is on, while it is inside.
    pub(super) fn run_copy(&self, player: i32) -> Option<CopyId> {
        let run = self.group(player).and_then(|id| self.runs.get(&id))?;
        run.is_inside(player).then_some(run.copy)
    }

    /// The copy of the matched run of `player`'s party.
    pub(super) fn run_of_copy(&self, player: i32) -> Option<CopyId> {
        let run = self.group(player).and_then(|id| self.runs.get(&id));
        run.map(|run| run.copy)
    }

    /// Whether `copy` is that of the run of `player`'s party in `dungeon`, and the player has
    /// arrived in it.
    pub(super) fn has_been_on_run(&self, player: i32, dungeon: i32, copy: CopyId) -> bool {
        let run = self.group(player).and_then(|id| self.runs.get(&id));
        run.is_some_and(|run| {
            run.copy == copy && run.content.dungeon == dungeon && run.been.contains(&player)
        })
    }

    /// Whether `copy` has not ended.
    pub(super) fn exists(&self, copy: CopyId) -> bool {
        self.has_copy(copy) || self.runs.values().any(|run| run.copy == copy)
    }

    /// `player` has arrived in its copy of `dungeon`.
    pub fn note_entry(&mut self, player: i32, dungeon: i32) {
        if self.copy_around(player, dungeon).is_none()
            && let Some(run) = self.run_of(player)
            && run.content.dungeon == dungeon
        {
            let first = run.been.is_empty();
            run.been.insert(player);
            // The party plays that one now, and not the one it had. Until somebody comes, it may
            // still go back there.
            if first && let Some(id) = self.group(player) {
                self.end_claims(id, Some(dungeon));
            }
        }
        self.note_visit(player, dungeon);
    }

    /// `player` has cleared `dungeon`; nobody else is wanted there.
    pub fn cleared(&mut self, player: i32, dungeon: i32) -> io::Result<()> {
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        if let Some(run) = self.runs.get_mut(&id)
            && run.content.dungeon == dungeon
        {
            run.cleared = true;
            self.stop_recruiting(id)?;
        }
        Ok(())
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
            run.strangers.remove(&player);
            run.deadlines.remove(&player);
            run.leave(player);
        }
    }

    /// Ends the run of party `id` and its copy of the dungeon.
    pub(super) fn end_run(&mut self, id: u64) -> io::Result<()> {
        self.stop_recruiting(id)?;
        if let Some(run) = self.runs.remove(&id) {
            self.ended_copies.push(run.copy);
        }
        Ok(())
    }

    /// Kicks those who have not entered in time from the parties the pool has made.
    fn kick_latecomers(&mut self, now: Instant) -> io::Result<()> {
        let mut late = Vec::new();
        let absent = &self.absent;
        let loads = |member: &i32| absent.get(member).is_some_and(|it| it.is_loading(now));
        for (&id, run) in &mut self.runs {
            run.deadlines.retain(|member, &mut deadline| {
                if loads(member) {
                    return true;
                }
                if now >= deadline && !run.entered.contains(member) {
                    late.push((id, *member));
                }
                now < deadline
            });
        }
        for (id, member) in late {
            self.dropouts.insert(member);
            if self.groups.contains_key(&id) {
                self.kick(id, member)?;
            }
        }
        Ok(())
    }

    /// Ends the runs whose dungeon has been empty for too long, or is empty after a clear and
    /// nobody may come back to it. A party stays together, unless the pool has made it.
    pub fn end_runs(&mut self, now: Instant) -> io::Result<()> {
        self.expire_questions(now)?;
        self.end_copies(now);
        self.ask_to_join()?;
        self.end_absences(now)?;
        self.kick_latecomers(now)?;
        let over: Vec<u64> = self
            .runs
            .iter()
            .filter(|(id, run)| {
                let cleared = run.cleared && !self.expects_somebody(**id);
                run.inside.is_empty() && (cleared || now >= run.empty_since + answer_time())
            })
            .map(|(&id, _)| id)
            .collect();
        for id in over {
            let made = self.runs[&id].made;
            self.end_run(id)?;
            if made || self.groups[&id].len() == 1 {
                self.dissolve(id)?;
            } else {
                self.publish(id)?;
            }
        }
        Ok(())
    }

    /// The copies of dungeons that have ended, except those that `occupied` still holds.
    pub fn take_ended_copies(&mut self, occupied: impl Fn(CopyId) -> bool) -> Vec<CopyId> {
        let (stay, over) = std::mem::take(&mut self.ended_copies)
            .into_iter()
            .partition(|&copy| occupied(copy));
        self.ended_copies = stay;
        self.forget_guests(&over);
        over
    }
}

impl Run {
    pub(super) fn is_inside(&self, player: i32) -> bool {
        self.inside.contains(&player)
    }

    /// Counts `player` as inside if it is in this copy: it may have loaded so long that nobody
    /// expected it any more. Whether it is.
    pub(super) fn stands_in(&mut self, player: &Player) -> bool {
        let here = player.instance == Some(self.copy);
        if here {
            self.inside.insert(player.id);
        }
        here
    }

    /// Whether somebody is in the party for this run alone, so that nobody may end it or lead
    /// it elsewhere.
    pub(super) fn has_strangers(&self) -> bool {
        self.made || !self.strangers.is_empty()
    }

    /// Gives `player` more time to enter.
    pub(super) fn wait_longer(&mut self, player: i32, time: Duration) {
        if let Some(deadline) = self.deadlines.get_mut(&player) {
            *deadline += time;
        }
    }

    /// Asks a member whether it enters now.
    pub(super) fn question(&self) -> io::Result<Vec<u8>> {
        S_FIN_INTER_PARTY_MATCH {
            Id: self.content.dungeon,
            FreeRoles: self.content.free_roles.into(),
            ..Default::default()
        }
        .encode()
    }

    /// Whether `player` was inside until now.
    pub(super) fn leave(&mut self, player: i32) -> bool {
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
        let known = |copy: Option<CopyId>, been| copy.map(|copy| (copy, been));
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
        parties.end_runs(long_after).unwrap();
        assert!(parties.is_away(1), "Boris is still inside");

        parties.moved(2, 7001).unwrap();
        let left = Instant::now();
        parties.end_runs(left + answer_time() / 2).unwrap();
        assert!(parties.may_enter(1, 9087));
        parties.end_runs(left + answer_time()).unwrap();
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
        parties.cleared(1, 9087).unwrap();
        parties.end_runs(Instant::now()).unwrap();
        assert!(parties.may_enter(1, 9087), "Alice is still inside");
        let been = parties.copy_of(1, 9087).unwrap().1;
        assert!(!been, "a new run is a new entry");
        assert_eq!(parties.take_ended_copies(|_| false), [second.unwrap()]);
        parties.moved(1, 7001).unwrap();
        parties.end_runs(Instant::now()).unwrap();
        assert!(!parties.may_enter(1, 9087));
    }

    /// Alice, Boris and Clara, whom the pool has brought together.
    fn strangers() -> (Directory, Vec<mpsc::Receiver<Vec<u8>>>) {
        let mut parties = Directory::default();
        let trio = |_| {
            Some(tera_datacenter::Composition {
                members: 3,
                most: [3; 3],
                ..Default::default()
            })
        };
        let mut inboxes = Vec::new();
        for id in 1..=3 {
            let (stranger, inbox, _) = player(id);
            inboxes.push(inbox);
            let alone = vec![(stranger, MatchRole::Damage)];
            parties.enqueue(alone, vec![DUNGEON], false, trio).unwrap();
        }
        assert_eq!(parties.members(1).len(), 3);
        (parties, inboxes)
    }

    #[test]
    fn who_does_not_enter_in_time_is_kicked_and_a_dropout() {
        let (mut parties, _inboxes) = strangers();
        parties.moved(1, 9087).unwrap();
        parties.moved(2, 9087).unwrap();
        parties.end_runs(Instant::now()).unwrap();
        assert_eq!(parties.members(1).len(), 3);
        parties.end_runs(Instant::now() + answer_time()).unwrap();
        assert_eq!(parties.members(1).len(), 2);
        assert!(parties.take_dropout(3) && !parties.take_dropout(3));
        assert!(!parties.take_dropout(1));
        // Later nobody is kicked any more.
        parties.moved(2, 7001).unwrap();
        parties
            .end_runs(Instant::now() + 9 * answer_time())
            .unwrap();
        assert_eq!(parties.members(1).len(), 2);
    }

    #[test]
    fn leaving_a_matched_party_before_the_clear_makes_a_dropout() {
        let leave = |parties: &mut Directory, player| {
            let request = C_LEAVE_PARTY {}.encode().unwrap();
            parties
                .manage(C_LEAVE_PARTY::OPCODE, player, &request)
                .unwrap();
            parties.take_dropout(player)
        };
        let (mut parties, _inboxes) = strangers();
        // The leader cannot end it for everybody.
        let dismiss = C_DISMISS_PARTY {}.encode().unwrap();
        parties
            .manage(C_DISMISS_PARTY::OPCODE, 1, &dismiss)
            .unwrap();
        assert_eq!(parties.members(1).len(), 3);
        assert!(leave(&mut parties, 3));
        parties.moved(1, 9087).unwrap();
        parties.cleared(1, 9087).unwrap();
        assert!(!leave(&mut parties, 2));
        // A party the pool has made ends with its run.
        parties.moved(1, 7001).unwrap();
        parties.end_runs(Instant::now()).unwrap();
        assert!(parties.members(1).is_empty());

        // Friends who went together may leave as they like.
        let (alice, _alice, _) = player(1);
        parties
            .start_run(vec![(alice, MatchRole::Damage)], DUNGEON, 3)
            .unwrap();
        assert!(!leave(&mut parties, 1));
    }

    #[test]
    fn a_leader_cannot_take_strangers_elsewhere() {
        let (mut parties, _inboxes) = strangers();
        parties.moved(1, 9087).unwrap();
        parties.moved(1, 7001).unwrap();
        assert!(parties.is_away(1), "though nobody is inside");
        let members = parties.members(1).iter().cloned();
        let members: Vec<_> = members.map(|one| (one, MatchRole::Damage)).collect();
        let other = Content {
            dungeon: 9088,
            free_roles: false,
        };
        assert!(!parties.start_run(members.clone(), other, 3).unwrap());
        let trio = |_| {
            Some(tera_datacenter::Composition {
                members: 4,
                ..Default::default()
            })
        };
        assert!(!parties.enqueue(members, vec![other], false, trio).unwrap());
        assert!(!parties.may_enter(3, 9088) && parties.may_enter(3, 9087));
        // Nor does logging out let anybody off, once the others have waited long enough.
        let gone = Instant::now() + super::super::absence::patience();
        parties.disconnect(1);
        parties.end_runs(gone - answer_time() / 2).unwrap();
        assert_eq!(parties.members(2).len(), 3);
        assert!(!parties.take_dropout(1));
        parties.moved(2, 9087).unwrap();
        parties.end_runs(gone + answer_time() / 2).unwrap();
        assert!(parties.take_dropout(1) && parties.members(1).is_empty());
        parties.cleared(2, 9087).unwrap();
        parties.disconnect(2);
        parties.end_runs(gone + answer_time()).unwrap();
        assert!(!parties.take_dropout(2));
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
        parties.end_runs(Instant::now()).unwrap();
        assert!(parties.take_ended_copies(|_| false).is_empty());
        parties.end_runs(Instant::now() + answer_time()).unwrap();
        assert!(parties.groups.is_empty() && parties.runs.is_empty() && parties.absent.is_empty());
        assert_eq!(parties.take_ended_copies(|_| false), [copy]);
    }
}
