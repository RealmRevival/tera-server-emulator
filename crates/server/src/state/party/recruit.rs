// SPDX-License-Identifier: AGPL-3.0-only
//! Matched parties that look for more members for their dungeon. Whoever waits for the same
//! dungeon and fits is asked (`S_ASK_INTER_PARTY_MAKE`) and joins with a yes of all its
//! members (`C_REPLY_INTER_PARTY_MAKE`). It is asked before the pool makes new parties, and
//! nobody else can match it meanwhile.

use std::{collections::HashSet, io, time::Duration};
use tokio::time::Instant;

use tera_datacenter::{Composition, RoleCounts};
use tera_protocol::{packets::*, wire::Packet};

use super::{Content, Directory, matched::answer_time, rolls::notice, send};
use crate::matching::Unit;

/// How long somebody has to answer; the client counts down from the same number.
fn ask_time() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("matching_join_sec"))
}

/// The question to a unit of the pool whether it joins a party.
pub(super) struct JoinQuestion {
    party: u64,
    /// Those who have not answered yet.
    open: HashSet<i32>,
    /// A member of the unit.
    unit: i32,
    until: Instant,
}

impl Directory {
    /// The party that `player` leads looks for more members for `dungeon`, with the rules of
    /// its run: `needed` has the full party for them. Returns why it cannot.
    pub fn recruit(
        &mut self,
        player: i32,
        dungeon: i32,
        needed: impl Fn(Content) -> Option<Composition>,
    ) -> io::Result<Option<&'static str>> {
        let Some(id) = self.group(player) else {
            return Ok(Some("SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION"));
        };
        let members = &self.groups[&id];
        if members[0].id != player {
            return Ok(Some("SMT_CANT_DUNGEONMATCHING_PARTY_MEMBER"));
        }
        let count = members.len();
        let Some(run) = self.runs.get_mut(&id) else {
            return Ok(Some("SMT_CANT_DUNGEONMATCHING_CURRENT_SITUATION"));
        };
        let needed = needed(run.content).filter(|_| run.content.dungeon == dungeon);
        let Some(needed) = needed else {
            return Ok(Some("SMT_CANT_DUNGEON_PLUS_RECRUIT"));
        };
        if run.cleared {
            return Ok(Some("SMT_CANT_DUNGEONMATCHING_SYSPARTY_CLEAR"));
        }
        if run.recruits.is_some() {
            return Ok(Some("SMT_DUNGEONMATCHING_ALREADYREQUEST"));
        }
        if count >= run.seats as usize {
            return Ok(Some("SMT_DUNGEONMATCHING_CANT_REQUEST2"));
        }
        run.recruits = Some(needed);
        self.show_recruiting(id)?;
        self.ask_to_join()?;
        Ok(None)
    }

    /// Tells party `id` what it recruits for.
    fn show_recruiting(&self, id: u64) -> io::Result<()> {
        let shown = self.recruiting(id)?;
        for member in &self.groups[&id] {
            send(member, shown.clone());
        }
        Ok(())
    }

    /// What the window of a member of party `id` shows about its recruiting.
    pub(super) fn recruiting(&self, id: u64) -> io::Result<Vec<u8>> {
        let run = &self.runs[&id];
        S_ADD_INTER_PARTY_MATCH_POOL {
            Contents: vec![MatchPoolContent {
                Members: run
                    .roles
                    .iter()
                    .map(|&(player, role)| MatchPoolMember {
                        PlayerId: player as u32,
                        Role: role as i32,
                        ..Default::default()
                    })
                    .collect(),
                Id: run.content.dungeon,
                FreeRoles: run.content.free_roles.into(),
                ..Default::default()
            }],
            ..Default::default()
        }
        .encode()
    }

    /// Party `id` looks for nobody any more.
    pub(super) fn stop_recruiting(&mut self, id: u64) -> io::Result<()> {
        let Some(run) = self.runs.get_mut(&id) else {
            return Ok(());
        };
        if run.recruits.take().is_none() {
            return Ok(());
        }
        let gone = S_DEL_INTER_PARTY_MATCH_POOL {
            Contents: vec![MatchContent {
                Id: run.content.dungeon,
                FreeRoles: run.content.free_roles.into(),
                ..Default::default()
            }],
        }
        .encode()?;
        for member in self.groups.get(&id).into_iter().flatten() {
            send(member, gone.clone());
        }
        let open = self.questions.iter();
        let open = open.filter(|(_, question)| question.party == id);
        for number in open.map(|(&number, _)| number).collect::<Vec<_>>() {
            self.drop_question(number);
        }
        Ok(())
    }

    /// The leader `player` stops recruiting. False when its party does not recruit.
    pub fn cancel_recruiting(&mut self, player: i32) -> io::Result<bool> {
        let Some(id) = self.group(player) else {
            return Ok(false);
        };
        if self.groups[&id][0].id != player
            || self.runs.get(&id).is_none_or(|run| run.recruits.is_none())
        {
            return Ok(false);
        }
        self.stop_recruiting(id)?;
        for member in &self.groups[&id] {
            notice(member, "SMT_DUNGEONMATCHING_CANCEL", &[])?;
        }
        Ok(true)
    }

    /// Asks those in the pool who fit into a party that recruits. A party asks one at a time.
    pub(super) fn ask_to_join(&mut self) -> io::Result<()> {
        let recruiting: Vec<u64> = self
            .runs
            .iter()
            .filter(|(_, run)| run.recruits.is_some())
            .map(|(&id, _)| id)
            .filter(|&id| self.questions.values().all(|question| question.party != id))
            .collect();
        for id in recruiting {
            let run = &self.runs[&id];
            let Some(needed) = run.recruits else {
                continue;
            };
            let mut counts = RoleCounts::default();
            for &(_, role) in &run.roles {
                counts[role as usize] += 1;
            }
            let (content, refused) = (run.content, &run.refused);
            let fits = |unit: &Unit<Content>, theirs: RoleCounts| {
                !unit.members.iter().any(|member| refused.contains(member))
                    && needed.admits(std::array::from_fn(|role| counts[role] + theirs[role]))
            };
            let Some(unit) = self.pool.hold_first(content, fits) else {
                continue;
            };
            self.next_id += 1;
            let number = self.next_id;
            let question = S_ASK_INTER_PARTY_MAKE {
                Id: content.dungeon,
                Question: number as i32,
                ..Default::default()
            }
            .encode()?;
            let members: HashSet<i32> = unit.members.iter().copied().collect();
            for player in members.iter().filter_map(|member| self.waiting.get(member)) {
                send(player, question.clone());
            }
            self.questions.insert(
                number,
                JoinQuestion {
                    party: id,
                    unit: unit.members[0],
                    open: members,
                    until: Instant::now() + ask_time(),
                },
            );
        }
        Ok(())
    }

    /// `C_REPLY_INTER_PARTY_MAKE`: one no is enough to stay out, and the party does not ask
    /// this unit again.
    pub fn answer_join(&mut self, player: i32, number: u32, yes: bool) -> io::Result<()> {
        let Some(question) = self.questions.get_mut(&number) else {
            return Ok(());
        };
        if !question.open.remove(&player) {
            return Ok(());
        }
        if yes && !question.open.is_empty() {
            return Ok(());
        }
        let (party, unit) = (question.party, question.unit);
        self.drop_question(number);
        if yes {
            self.join_run(party, unit)?;
        } else {
            self.refuse_join(party, unit);
        }
        self.match_waiting()
    }

    fn refuse_join(&mut self, party: u64, unit: i32) {
        let members = self.pool.unit(unit).map(|unit| unit.members.clone());
        if let (Some(run), Some(members)) = (self.runs.get_mut(&party), members) {
            run.refused.extend(members);
        }
    }

    /// Withdraws a question; its unit can be matched again.
    fn drop_question(&mut self, number: u32) {
        if let Some(question) = self.questions.remove(&number) {
            self.pool.release(question.unit);
        }
    }

    /// `player`'s unit no longer waits for `contents`. A question about one of them is void,
    /// and the unit can be matched for the others.
    pub(super) fn withdraw_question(
        &mut self,
        player: i32,
        contents: &[Content],
    ) -> io::Result<()> {
        let about = |party| self.runs.get(&party).map(|run| run.content);
        let asked = self.questions.iter().find(|(_, question)| {
            question.unit == player
                && about(question.party).is_some_and(|it| contents.contains(&it))
        });
        let Some((&number, _)) = asked else {
            return Ok(());
        };
        self.drop_question(number);
        self.match_waiting()
    }

    /// `player`'s unit has left the pool, and the question to it is void.
    pub(super) fn forget_question(&mut self, player: i32) {
        self.questions.retain(|_, question| question.unit != player);
    }

    /// Takes the questions nobody answered in time as a no.
    pub(super) fn expire_questions(&mut self, now: Instant) -> io::Result<()> {
        let over: Vec<(u32, u64, i32)> = self
            .questions
            .iter()
            .filter(|(_, question)| now >= question.until)
            .map(|(&number, question)| (number, question.party, question.unit))
            .collect();
        for &(number, party, unit) in &over {
            self.drop_question(number);
            self.refuse_join(party, unit);
        }
        if over.is_empty() {
            return Ok(());
        }
        self.match_waiting()
    }

    /// Brings the unit of `player` into party `id` and asks its members to enter.
    fn join_run(&mut self, id: u64, player: i32) -> io::Result<()> {
        let Some(unit) = self.pool.remove(player) else {
            return Ok(());
        };
        self.tell_unit_gone(&unit, &unit.contents())?;
        if let Some(party) = self.group(player) {
            self.dissolve(party)?;
        }
        let (Some(members), Some(run)) = (self.groups.get_mut(&id), self.runs.get_mut(&id)) else {
            return Ok(());
        };
        let roles = unit.wish(run.content).map_or(&[][..], |wish| &wish.roles);
        let known = unit.members.iter().zip(roles);
        let joined: Vec<_> = known
            .filter_map(|(member, &role)| Some((self.waiting.remove(member)?, role)))
            .collect();
        let deadline = Instant::now() + answer_time();
        for (player, role) in &joined {
            members.push(player.clone());
            run.roles.push((player.id, *role));
            run.strangers.insert(player.id);
            run.deadlines.insert(player.id, deadline);
        }
        let full = members.len() >= run.seats as usize;
        let question = run.question()?;
        self.pass_lead_on(id)?;
        self.publish(id)?;
        for (player, _) in &joined {
            send(player, question.clone());
            notice(player, "SMT_DUNGEONMATCHING_SECESSION_PENALTY", &[])?;
        }
        if full {
            self.stop_recruiting(id)
        } else {
            self.show_recruiting(id)
        }
    }
}

#[cfg(test)]
mod tests {
    use tera_datacenter::MatchRole::{self, Damage, Healer, Tank};
    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::party::testing::player;

    const HIDEOUT: Content = Content {
        dungeon: 9087,
        free_roles: false,
    };
    const TRIO: Composition = Composition {
        id: 1,
        members: 3,
        least: [1, 1, 1],
        most: [1, 1, 1],
        free: 0,
    };

    /// Any three without regard to roles.
    fn rules(content: Content) -> Option<Composition> {
        let any = Composition {
            members: 3,
            most: [3; 3],
            ..Default::default()
        };
        Some(if content.free_roles { any } else { TRIO })
    }

    /// The number of the question whether to join that `inbox` holds.
    fn question(inbox: &mut mpsc::Receiver<Vec<u8>>) -> Option<u32> {
        std::iter::from_fn(|| inbox.try_recv().ok())
            .filter(|frame| field_u16(frame, 2).unwrap() == S_ASK_INTER_PARTY_MAKE::OPCODE)
            .map(|frame| S_ASK_INTER_PARTY_MAKE::decode(&frame).unwrap())
            .last()
            .map(|asked| {
                assert_eq!((asked.Id, asked.Type), (9087, 0));
                asked.Question as u32
            })
    }

    /// Player `id` waits for the hideout.
    fn wait(parties: &mut Directory, id: i32, role: MatchRole) -> mpsc::Receiver<Vec<u8>> {
        let (one, inbox, _) = player(id);
        let alone = vec![(one, role)];
        assert!(
            parties
                .enqueue(alone, vec![HIDEOUT], false, |_| Some(TRIO))
                .unwrap()
        );
        inbox
    }

    /// Alice tanks in the hideout and looks for the two others.
    fn recruiting() -> (Directory, mpsc::Receiver<Vec<u8>>) {
        let mut parties = Directory::default();
        let (alice, inbox, _) = player(1);
        parties.start_run(vec![(alice, Tank)], HIDEOUT, 3).unwrap();
        parties.moved(1, 9087).unwrap();
        assert_eq!(parties.recruit(1, 9087, rules).unwrap(), None);
        assert_eq!(
            parties.recruit(1, 9087, rules).unwrap(),
            Some("SMT_DUNGEONMATCHING_ALREADYREQUEST")
        );
        (parties, inbox)
    }

    #[test]
    fn a_party_fills_up_with_those_who_fit_and_say_yes() {
        let (mut parties, _alice) = recruiting();
        let mut tank = wait(&mut parties, 2, Tank);
        assert_eq!(question(&mut tank), None, "the party has a tank");
        let mut boris = wait(&mut parties, 3, Damage);
        let asked = question(&mut boris).unwrap();
        parties.answer_join(2, asked, true).unwrap();
        assert_eq!(parties.members(1).len(), 1, "somebody else's question");
        parties.answer_join(3, asked, true).unwrap();
        assert_eq!(parties.members(1).len(), 2);
        assert!(parties.may_enter(3, 9087));
        assert_eq!(
            parties.moved(3, 9087).unwrap(),
            parties.moved(1, 9087).unwrap()
        );

        let mut clara = wait(&mut parties, 4, Healer);
        let asked = question(&mut clara).unwrap();
        parties.answer_join(4, asked, true).unwrap();
        assert_eq!(parties.members(1).len(), 3);
        assert_eq!(
            parties.recruit(1, 9087, rules).unwrap(),
            Some("SMT_DUNGEONMATCHING_CANT_REQUEST2")
        );
        // Who joined from the pool is bound to the run, the one who began it is not.
        parties.end_runs(Instant::now() + answer_time()).unwrap();
        assert!(parties.take_dropout(4), "Clara has not entered");
        parties.desert(1);
        parties.desert(3);
        assert!(!parties.take_dropout(1) && parties.take_dropout(3));
    }

    #[test]
    fn nobody_joins_a_party_without_anybody_online() {
        let (mut parties, _alice) = recruiting();
        let mut boris = wait(&mut parties, 2, Damage);
        let asked = question(&mut boris).unwrap();
        parties.disconnect(1);
        parties.answer_join(2, asked, true).unwrap();
        assert_eq!(parties.members(1).len(), 1);
        assert_eq!(parties.waits_for(2), [HIDEOUT]);
        // Even if somebody came in just then, the lead would be with who is there.
        let id = parties.group(1).unwrap();
        parties.join_run(id, 2).unwrap();
        assert_eq!(parties.members(1)[0].id, 2);
    }

    #[test]
    fn who_comes_back_sees_that_the_party_recruits() {
        let (mut parties, _alice) = recruiting();
        let mut boris = wait(&mut parties, 2, Damage);
        let asked = question(&mut boris).unwrap();
        parties.answer_join(2, asked, true).unwrap();
        parties.disconnect(1);
        let (alice, mut to_alice, _) = player(1);
        parties.rejoin(alice).unwrap();
        let frames = std::iter::from_fn(|| to_alice.try_recv().ok());
        let shown = frames
            .filter(|frame| field_u16(frame, 2).unwrap() == S_ADD_INTER_PARTY_MATCH_POOL::OPCODE)
            .map(|frame| S_ADD_INTER_PARTY_MATCH_POOL::decode(&frame).unwrap());
        let shown: Vec<_> = shown.collect();
        assert_eq!((shown.len(), shown[0].Contents[0].Id), (1, 9087));
        assert_eq!(shown[0].Contents[0].Members.len(), 2);
    }

    #[test]
    fn a_no_or_silence_leaves_a_player_in_the_pool_for_others() {
        let (mut parties, _alice) = recruiting();
        let mut boris = wait(&mut parties, 2, Damage);
        let asked = question(&mut boris).unwrap();
        // While he is asked, nobody else gets him.
        let _tank = wait(&mut parties, 3, Tank);
        let mut healer = wait(&mut parties, 4, Healer);
        assert!(parties.members(2).is_empty());
        parties.answer_join(2, asked, false).unwrap();
        assert_eq!(question(&mut boris), None, "he is not asked twice");
        // The party that recruits comes first: now it asks the healer.
        assert!(parties.members(2).is_empty());
        let asked = question(&mut healer).unwrap();
        parties.answer_join(4, asked, false).unwrap();
        assert_eq!(parties.members(2).len(), 3, "a party of its own");

        let mut doran = wait(&mut parties, 5, Damage);
        assert!(question(&mut doran).is_some());
        parties.end_runs(Instant::now() + ask_time()).unwrap();
        assert_eq!(parties.waits_for(5), [HIDEOUT]);
        assert_eq!(parties.members(1).len(), 1);
        // The next one is asked, until the leader has enough.
        let mut emil = wait(&mut parties, 6, Damage);
        let asked = question(&mut emil).unwrap();
        assert!(parties.cancel_recruiting(1).unwrap());
        parties.answer_join(6, asked, true).unwrap();
        assert_eq!(parties.members(1).len(), 1);
        assert_eq!(parties.waits_for(6), [HIDEOUT]);
    }

    #[test]
    fn who_has_refused_or_withdrawn_does_not_join() {
        let (mut parties, _alice) = recruiting();
        let mut boris = wait(&mut parties, 2, Damage);
        let asked = question(&mut boris).unwrap();
        parties.answer_join(2, asked, false).unwrap();
        // Looking for members anew does not ask him anew.
        parties.cancel_recruiting(1).unwrap();
        assert_eq!(parties.recruit(1, 9087, rules).unwrap(), None);
        assert_eq!(question(&mut boris), None);

        // Clara waits for something else as well; her yes comes too late.
        let free = Content {
            free_roles: true,
            ..HIDEOUT
        };
        let (clara, mut to_clara, _) = player(3);
        let wishes = vec![HIDEOUT, free];
        parties
            .enqueue(vec![(clara, Healer)], wishes, false, rules)
            .unwrap();
        let asked = question(&mut to_clara).unwrap();
        assert!(parties.withdraw(3, &[HIDEOUT]).unwrap());
        parties.answer_join(3, asked, true).unwrap();
        assert_eq!(parties.members(1).len(), 1);
        assert_eq!(parties.waits_for(3), [free]);
        // She can be matched for what is left.
        for id in [4, 5] {
            let (one, _inbox, _) = player(id);
            parties
                .enqueue(vec![(one, Tank)], vec![free], false, rules)
                .unwrap();
        }
        assert_eq!(parties.members(3).len(), 3);
    }

    #[test]
    fn friends_with_somebody_from_the_pool_stay_with_their_dungeon() {
        let (mut parties, _alice) = recruiting();
        parties.moved(1, 7001).unwrap();
        assert!(!parties.is_away(1), "alone she may go elsewhere");
        let mut boris = wait(&mut parties, 2, Damage);
        let asked = question(&mut boris).unwrap();
        parties.answer_join(2, asked, true).unwrap();
        assert!(parties.is_away(1));
        let dismiss = C_DISMISS_PARTY {}.encode().unwrap();
        parties
            .manage(C_DISMISS_PARTY::OPCODE, 1, &dismiss)
            .unwrap();
        assert_eq!(parties.members(1).len(), 2);
        parties.disconnect(2);
        assert!(parties.is_away(1), "he may come back");
        let gone = Instant::now() + super::super::absence::patience();
        parties.end_runs(gone).unwrap();
        assert!(parties.take_dropout(2) && !parties.is_away(1));
    }
}
