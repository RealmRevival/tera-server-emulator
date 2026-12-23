// SPDX-License-Identifier: AGPL-3.0-only
//! Members who have lost the connection or logged out. They keep their place, with everything
//! that belongs to the party: its lead passes to the next member online, its loot rules and its
//! copy of a dungeon stay. In a party of friends that lasts as long as somebody is online. In
//! one of the matching pool the others wait [`patience`] for them, and a party with nobody online
//! ends after the same time (both emulator choices).

use std::{
    io,
    time::{Duration, Instant},
};

use tera_protocol::{packets::*, wire::Packet};

use super::{Directory, send};
use crate::online::Player;

/// How long a place is kept that does not last.
pub(super) fn patience() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("party_absence_sec"))
}

/// A member who is not in the world.
pub(super) struct Absence {
    since: Instant,
    /// It has been selected in the lobby and loads the world: nothing runs out for it now.
    returning: bool,
}

impl Directory {
    pub(super) fn is_absent(&self, player: i32) -> bool {
        self.absent.contains_key(&player)
    }

    /// Whether somebody of party `id` may still come back into its dungeon.
    pub(super) fn expects_somebody(&self, id: u64) -> bool {
        let members = self.groups.get(&id).into_iter().flatten();
        members.into_iter().any(|member| self.is_absent(member.id))
    }

    /// Whether a member of `player`'s party is away.
    pub fn misses_somebody(&self, player: i32) -> bool {
        self.group(player)
            .is_some_and(|id| self.expects_somebody(id))
    }

    /// `player` leaves the world, but not its party.
    pub fn disconnect(&mut self, player: i32) {
        self.positions_sent.remove(&player);
        self.heirs.remove(&player);
        self.board.forget(player);
        self.leave_rolls(player);
        self.invites
            .retain(|_, invite| invite.sender.id != player && invite.recipient.id != player);
        self.remove_quest_shares(player);
        if let Err(error) = self.go_absent(player) {
            tracing::warn!("Could not publish party update: {error}");
        }
    }

    fn go_absent(&mut self, player: i32) -> io::Result<()> {
        self.leave_queue(player, "SMT_DUNGEONMATCHING_CANCEL2")?;
        let Some(id) = self.group(player) else {
            return Ok(());
        };
        let absence = Absence {
            since: Instant::now(),
            returning: false,
        };
        self.absent.insert(player, absence);
        if let Some(run) = self.runs.get_mut(&id) {
            run.leave(player);
        }
        self.leave_check(id, player)?;
        let gone = S_LOGOUT_PARTY_MEMBER {
            PlayerId: player as u32,
            ..Default::default()
        }
        .encode()?;
        self.tell_others(player, &gone);
        if self.pass_lead_on(id)? {
            self.publish(id)?;
        }
        Ok(())
    }

    /// Lets the first member online lead party `id` if its leader is not. Whether it does now.
    pub(super) fn pass_lead_on(&mut self, id: u64) -> io::Result<bool> {
        let members = &self.groups[&id];
        let online = |one: &Player| !self.is_absent(one.id);
        match members.iter().position(online).filter(|&next| next != 0) {
            Some(next) => self.set_leader(id, next).map(|()| true),
            None => Ok(false),
        }
    }

    /// `player` is about to load the world on continent `zone`. Returns the copy of the dungeon
    /// there that its party still has: then it stands where it was.
    pub fn returns(&mut self, player: i32, zone: i32) -> Option<u64> {
        let absence = self.absent.get_mut(&player)?;
        absence.returning = true;
        self.enter_copy(player, zone)
    }

    /// `player` has not come back after all.
    pub fn stays_away(&mut self, player: i32) {
        if let Some(absence) = self.absent.get_mut(&player) {
            absence.returning = false;
            absence.since = Instant::now();
            let id = self.group(player);
            if let Some(run) = id.and_then(|id| self.runs.get_mut(&id)) {
                run.leave(player);
            }
        }
    }

    /// `player` is in the world again and takes its place. Returns how many its party has, 0
    /// without one.
    pub fn rejoin(&mut self, player: Player) -> io::Result<usize> {
        let one = player.id;
        let Some(id) = self.group(one).filter(|_| self.is_absent(one)) else {
            return Ok(0);
        };
        self.absent.remove(&one);
        let members = self.groups.get_mut(&id).unwrap();
        let count = members.len();
        if let Some(place) = members.iter_mut().find(|member| member.id == one) {
            *place = player.clone();
        }
        // It leads if nobody else is there.
        self.pass_lead_on(id)?;
        self.publish(id)?;
        // Its client asks for the dungeon anew.
        if let Some(run) = self.runs.get(&id)
            && !run.is_inside(one)
        {
            send(&player, run.question()?);
        }
        Ok(count)
    }

    /// Gives up the places nobody came back to.
    pub(super) fn end_absences(&mut self, now: Instant) -> io::Result<()> {
        let lasts = |absence: &Absence| absence.returning || now < absence.since + patience();
        let ended = |members: &Vec<Player>| {
            let mut absences = members.iter().map(|one| self.absent.get(&one.id));
            absences.all(|absence| absence.is_some_and(|absence| !lasts(absence)))
        };
        let deserted = self.groups.iter().filter(|(_, members)| ended(members));
        let deserted: Vec<u64> = deserted.map(|(&id, _)| id).collect();
        let given_up = self.absent.iter().filter(|&(&player, absence)| {
            let run = self.group(player).and_then(|id| self.runs.get(&id));
            !lasts(absence) && run.is_some_and(|run| run.strangers.contains(&player))
        });
        let given_up: Vec<i32> = given_up.map(|(&player, _)| player).collect();
        for player in given_up {
            self.desert(player);
            self.leave(player)?;
        }
        for id in deserted {
            if self.groups.contains_key(&id) {
                self.dissolve(id)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use tera_datacenter::MatchRole;
    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::party::{Content, testing::player};

    fn frames<P: Packet>(inbox: &mut mpsc::Receiver<Vec<u8>>) -> Vec<P> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .filter(|frame| field_u16(frame, 2).unwrap() == P::OPCODE)
            .map(|frame| P::decode(&frame).unwrap())
            .collect()
    }

    /// The members of `player`'s party and whether they are online, the leader first.
    fn roster(parties: &Directory, player: i32) -> Vec<(i32, bool)> {
        let members = parties.members(player).iter();
        members
            .map(|one| (one.id, !parties.is_absent(one.id)))
            .collect()
    }

    #[test]
    fn friends_keep_a_place_as_long_as_somebody_is_online() {
        let mut parties = Directory::default();
        let (alice, _alice, _) = player(1);
        let (boris, mut to_boris, _) = player(2);
        parties
            .gm_make_party(alice.clone(), vec![boris.clone()])
            .unwrap();
        let rule = C_PARTY_LOOTING_METHOD {
            MethodLoot: 1,
            ..Default::default()
        };
        let set = rule.encode().unwrap();
        parties
            .manage(C_PARTY_LOOTING_METHOD::OPCODE, 1, &set)
            .unwrap();
        while to_boris.try_recv().is_ok() {}

        parties.disconnect(1);
        assert_eq!(roster(&parties, 1), [(2, true), (1, false)]);
        let told: Vec<S_LOGOUT_PARTY_MEMBER> = frames(&mut to_boris);
        assert_eq!((told.len(), told[0].PlayerId), (1, 1));
        // The lead cannot go to somebody who is not there.
        let lead = C_CHANGE_PARTY_MANAGER {
            PlayerId: 1,
            ..Default::default()
        };
        let lead = lead.encode().unwrap();
        parties
            .manage(C_CHANGE_PARTY_MANAGER::OPCODE, 2, &lead)
            .unwrap();
        let much_later = Instant::now() + 99 * patience();
        parties.end_runs(much_later).unwrap();
        assert_eq!(roster(&parties, 2), [(2, true), (1, false)]);

        // Back again, with a new mailbox; the lead stays where it is.
        let (alice, mut to_alice, _) = player(1);
        assert_eq!(parties.returns(1, 5), None);
        assert_eq!(parties.rejoin(alice).unwrap(), 2);
        assert_eq!(roster(&parties, 1), [(2, true), (1, true)]);
        let shown: Vec<S_PARTY_MEMBER_LIST> = frames(&mut to_alice);
        let shown = shown.last().unwrap();
        assert!(shown.Members.iter().all(|member| member.Online));
        assert_eq!((shown.LeaderPlayerId, shown.LootMethod), (2, 1));

        // Who is away can be kicked.
        parties.disconnect(1);
        assert!(parties.gm_manage(2, 1, true).unwrap());
        assert!(parties.groups.is_empty() && parties.absent.is_empty());
    }

    #[test]
    fn a_party_with_nobody_online_ends_unless_one_comes_back_in_time() {
        let mut parties = Directory::default();
        let (alice, _alice, _) = player(1);
        let (boris, _boris, _) = player(2);
        let pair = |parties: &mut Directory| {
            parties
                .gm_make_party(alice.clone(), vec![boris.clone()])
                .unwrap();
            parties.disconnect(1);
            parties.disconnect(2);
        };
        pair(&mut parties);
        parties.end_runs(Instant::now() + patience() / 2).unwrap();
        // While she loads nothing runs out.
        parties.returns(1, 5);
        let later = Instant::now() + 2 * patience();
        parties.end_runs(later).unwrap();
        parties.rejoin(alice.clone()).unwrap();
        assert_eq!(roster(&parties, 1), [(1, true), (2, false)]);
        parties.end_runs(later).unwrap();
        assert_eq!(parties.members(1).len(), 2);

        parties.leave(1).unwrap();
        assert!(parties.members(2).is_empty());
        pair(&mut parties);
        // She selects the character and goes away again.
        parties.returns(1, 5);
        parties.stays_away(1);
        parties.end_runs(later).unwrap();
        assert!(parties.members(1).is_empty() && parties.absent.is_empty());
        assert_eq!(parties.rejoin(alice.clone()).unwrap(), 0);
    }

    #[test]
    fn the_lead_does_not_go_to_somebody_who_is_away() {
        let mut parties = Directory::default();
        let ((alice, ..), (boris, ..), (clara, ..)) = (player(1), player(2), player(3));
        parties.gm_make_party(alice, vec![boris, clara]).unwrap();
        parties.disconnect(2);
        parties.leave(1).unwrap();
        assert_eq!(roster(&parties, 3), [(3, true), (2, false)]);
        parties.leave(3).unwrap();
        assert!(parties.groups.is_empty() && parties.absent.is_empty());
    }

    #[test]
    fn the_copy_of_a_dungeon_waits_for_who_was_in_it() {
        let mut parties = Directory::default();
        let (alice, _alice, _) = player(1);
        let content = Content {
            dungeon: 9087,
            free_roles: false,
        };
        let alone = vec![(alice.clone(), MatchRole::Damage)];
        parties.start_run(alone, content, 3).unwrap();
        let copy = parties.moved(1, 9087).unwrap();
        parties.note_entry(1, 9087);
        // Cleared it would end at once, but she may come back.
        parties.cleared(1, 9087).unwrap();
        parties.disconnect(1);
        parties.end_runs(Instant::now()).unwrap();
        assert_eq!(parties.returns(1, 9087), copy);
        parties.rejoin(alice.clone()).unwrap();
        assert_eq!(parties.copy_of(1, 9087), copy.map(|copy| (copy, true)));
        // Somewhere else she is asked again whether to enter.
        parties.moved(1, 7001).unwrap();
        parties.end_runs(Instant::now()).unwrap();
        assert_eq!(parties.copy_of(1, 9087), None);

        let alone = vec![(alice, MatchRole::Damage)];
        parties.start_run(alone, content, 3).unwrap();
        parties.disconnect(1);
        assert_eq!(parties.returns(1, 7001), None);
        let (alice, mut to_alice, _) = player(1);
        parties.rejoin(alice).unwrap();
        let asked: Vec<S_FIN_INTER_PARTY_MATCH> = frames(&mut to_alice);
        assert_eq!((asked.len(), asked[0].Id), (1, 9087));
    }
}
