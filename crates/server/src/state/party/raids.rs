// SPDX-License-Identifier: AGPL-3.0-only
//! Raids, and who may invite. The leader of a party turns it into a raid of up to 30
//! (`C_EXTEND_PARTY`), in six groups of five, and moves members between the groups
//! (`C_SWAP_PARTY`). A raid stays one until it ends. What works on a party in a fight, such as its
//! buffs, reaches the group of five in a raid.
//!
//! The leader may let others invite as well (`C_CHANGE_PARTY_MEMBER_AUTHORITY`). An invitation can
//! ask a whole party (`/partyunitinvite`): its leader answers for everybody
//! (`S_MERGE_PARTY_TO_RAID`).

use std::{collections::HashSet, io};
use tokio::time::Instant;

use tera_protocol::{packets::*, wire::Packet};

use super::{Directory, LIMIT, invite_duration, rolls::notice, send};
use crate::{online::Player, social::system_message};

/// Members a raid holds.
pub(super) const RAID_LIMIT: usize = 30;
/// Members of a group within a raid.
const GROUP: usize = 5;

/// What a raid has besides its members.
pub(super) struct Raid {
    /// Who stands where: the first five places are the first group.
    places: [Option<i32>; RAID_LIMIT],
    /// The members whose clients know the state of all others.
    known: HashSet<i32>,
}

impl Default for Raid {
    fn default() -> Self {
        Self {
            places: [None; RAID_LIMIT],
            known: HashSet::new(),
        }
    }
}

impl Raid {
    /// Gives everybody a place, new members the first free one.
    fn seat(&mut self, members: &[Player]) {
        for place in &mut self.places {
            place.take_if(|one| members.iter().all(|member| member.id != *one));
        }
        for member in members {
            if self.place(member.id).is_none()
                && let Some(free) = self.places.iter_mut().find(|place| place.is_none())
            {
                *free = Some(member.id);
            }
        }
    }

    fn place(&self, player: i32) -> Option<usize> {
        self.places.iter().position(|one| *one == Some(player))
    }
}

/// A whole party that is invited.
pub(super) struct Merger {
    sender: Player,
    /// The party that is asked, and the leader who answers for it.
    party: u64,
    leader: i32,
    expires: Instant,
}

impl Directory {
    /// Members party `id` holds.
    pub(super) fn limit(&self, id: u64) -> usize {
        if self.raids.contains_key(&id) {
            RAID_LIMIT
        } else {
            LIMIT
        }
    }

    /// How many the raid of `player` has; `None` without one.
    pub fn raid_size(&self, player: i32) -> Option<usize> {
        let id = self.group(player)?;
        self.raids.contains_key(&id).then(|| self.groups[&id].len())
    }

    /// The members whom effects on the party of `player` reach: in a raid its group of five.
    pub fn squad(&self, player: i32) -> impl Iterator<Item = &Player> {
        let raid = self.group(player).and_then(|id| self.raids.get(&id));
        let group = move |one: i32| raid.and_then(|raid| Some(raid.place(one)? / GROUP));
        let own = group(player);
        let members = self.members(player).iter();
        members.filter(move |member| group(member.id) == own)
    }

    /// Gives the members of party `id` their places. Returns those of a raid, and whose clients
    /// have yet to hear of everybody.
    pub(super) fn seat(&mut self, id: u64) -> Option<(Vec<i32>, HashSet<i32>)> {
        let raid = self.raids.get_mut(&id)?;
        let members = &self.groups[&id];
        raid.seat(members);
        let places = members.iter().map(|member| raid.place(member.id));
        let places = places.map(|place| place.map_or(-1, |place| place as i32));
        let places = places.collect();
        let ids: HashSet<i32> = members.iter().map(|member| member.id).collect();
        let known = std::mem::replace(&mut raid.known, ids.clone());
        Some((places, ids.difference(&known).copied().collect()))
    }

    /// The client of `player` has started anew.
    pub(super) fn introduce_again(&mut self, player: i32) {
        let id = self.group(player);
        if let Some(raid) = id.and_then(|id| self.raids.get_mut(&id)) {
            raid.known.remove(&player);
        }
    }

    /// `player` turns its party into a raid, or begins one alone. Not from inside a dungeon.
    pub fn form_raid(&mut self, player: &Player, in_dungeon: bool) -> io::Result<()> {
        let id = self.group(player.id);
        if id.is_some_and(|id| self.raids.contains_key(&id)) {
            return Ok(());
        }
        let leads = id.is_none_or(|id| self.groups[&id][0].id == player.id);
        let refusal = if !leads {
            Some("SMT_PARTY_CANT_YOUR_NOT_PARTYMASTER")
        } else if id.is_some_and(|id| self.runs.contains_key(&id)) {
            Some("SMT_DUNGEONMATCHING_CANNOT")
        } else {
            in_dungeon.then_some("SMT_UNIONPARTY_CANT_GROUPMAKE_INDUNGEON")
        };
        if let Some(refusal) = refusal {
            return notice(player, refusal, &[]);
        }
        self.leave_queue(player.id, "SMT_DUNGEONMATCHING_CANCEL2")?;
        let id = id.unwrap_or_else(|| {
            let id = self.begin_alone(player);
            self.form_party(id, &[player.id]);
            id
        });
        self.raids.insert(id, Raid::default());
        self.publish(id)
    }

    /// Makes one party of `players`, the first one its leader, or a raid of more than five. They
    /// leave the parties they are in and wait for no dungeon any more.
    pub(crate) fn team_up(&mut self, players: Vec<Player>) -> io::Result<()> {
        if players.len() < 2 {
            return Ok(());
        }
        for player in &players {
            self.leave(player.id)?;
            self.leave_queue(player.id, "SMT_DUNGEONMATCHING_CANCEL2")?;
            self.board.joined(player.id);
        }
        self.next_id += 1;
        let id = u64::from(self.next_id) | (1 << 40);
        let ids: Vec<i32> = players.iter().map(|player| player.id).collect();
        self.form_party(id, &ids);
        if players.len() > LIMIT {
            self.raids.insert(id, Raid::default());
        }
        self.groups.insert(id, players);
        self.publish(id)
    }

    /// A party of `player` alone, which nobody has heard of yet.
    fn begin_alone(&mut self, player: &Player) -> u64 {
        self.next_id += 1;
        let id = u64::from(self.next_id) | (1 << 42);
        self.groups.insert(id, vec![player.clone()]);
        id
    }

    /// The leader `player` exchanges two places of its raid; one of them may be free.
    pub(super) fn swap_places(&mut self, id: u64, from: i32, to: i32) -> io::Result<()> {
        let place = |place: i32| usize::try_from(place).ok().filter(|&it| it < RAID_LIMIT);
        let (Some(raid), Some(from), Some(to)) = (self.raids.get_mut(&id), place(from), place(to))
        else {
            return Ok(());
        };
        if raid.places[from] == raid.places[to] {
            return Ok(());
        }
        raid.places.swap(from, to);
        self.publish(id)
    }

    /// Whether `player` may invite into party `id`.
    pub(super) fn may_invite(&self, id: u64, player: i32) -> bool {
        !self.runs.contains_key(&id)
            && (self.groups[&id][0].id == player || self.inviters.contains(&player))
    }

    /// The leader of party `id` lets `target` invite, or takes the right back.
    pub(super) fn authorize(&mut self, id: u64, target: i32, may: bool) -> io::Result<()> {
        let members = &self.groups[&id];
        let known = members[1..].iter().any(|member| member.id == target);
        if !known || self.runs.contains_key(&id) || self.inviters.contains(&target) == may {
            return Ok(());
        }
        if may {
            self.inviters.insert(target);
        } else {
            self.inviters.remove(&target);
        }
        let frame = S_CHANGE_PARTY_MEMBER_AUTHORITY {
            PlayerId: target as u32,
            CanInvite: may,
            ..Default::default()
        }
        .encode()?;
        for member in members {
            send(member, frame.clone());
        }
        Ok(())
    }

    /// Why `sender` cannot bring `more` members into its party.
    pub(super) fn bars_invitation(&self, sender: i32, more: usize) -> Option<&'static str> {
        let id = self.group(sender);
        if id.is_some_and(|id| !self.may_invite(id, sender)) {
            return Some("SMT_UNIONPARTY_HAVENOT_INVITE");
        }
        let (count, limit) = id.map_or((1, LIMIT), |id| (self.groups[&id].len(), self.limit(id)));
        (count + more > limit).then_some("SMT_CANNOT_INVITE_PARTY_FULL_PARTY")
    }

    /// `sender` invites the whole party of `target`, whose leader is asked. A player without a
    /// party is invited like anybody else.
    pub(crate) fn invite_party(
        &mut self,
        sender: Player,
        target: Player,
    ) -> io::Result<Vec<Vec<u8>>> {
        let Some(party) = self.group(target.id) else {
            return self.invite(sender, target);
        };
        if self.group(sender.id) == Some(party) {
            return system_message("SMT_QUICKMENU_ALREADY_IN_PARTY", &[]);
        }
        let now = Instant::now();
        self.expire_mergers(now)?;
        let leader = self.groups[&party][0].clone();
        let bound = self.runs.contains_key(&party) || self.raids.contains_key(&party);
        let asked = self.mergers.values().any(|merger| merger.party == party);
        if bound || asked || self.is_absent(leader.id) {
            let name = [("UserName", target.name.as_str())];
            return system_message("SMT_UNIONPARTY_HAVENOT_INVITE_CANCLE", &name);
        }
        if let Some(bar) = self.bars_invitation(sender.id, self.groups[&party].len()) {
            return system_message(bar, &[]);
        }
        self.next_id += 1;
        let id = i64::from(self.next_id);
        let question = S_MERGE_PARTY_TO_RAID {
            Invoker: sender.name.clone(),
            Id: id,
        };
        send(&leader, question.encode()?);
        let answer = system_message(
            "SMT_PARTY_WAITING_UI_MESSAGE",
            &[("UserName", &leader.name)],
        );
        // A second question takes the place of the first.
        self.mergers
            .retain(|_, merger| merger.sender.id != sender.id);
        let merger = Merger {
            sender,
            party,
            leader: leader.id,
            expires: now + invite_duration(),
        };
        self.mergers.insert(id, merger);
        answer
    }

    /// The leader `player` answers for its party whether it joins.
    pub(super) fn answer_merger(&mut self, player: i32, id: i64, yes: bool) -> io::Result<()> {
        let open = self.mergers.get(&id);
        if open.is_none_or(|merger| merger.leader != player) {
            return Ok(());
        }
        let Some(merger) = self.mergers.remove(&id) else {
            return Ok(());
        };
        let (sender, party) = (&merger.sender, merger.party);
        let joining = self.groups.get(&party).filter(|members| {
            // The question was to this leader, and a drop belongs to who rolls for it.
            members[0].id == player
                && !self.rolls.running(party)
                && !self.runs.contains_key(&party)
                && !self.raids.contains_key(&party)
        });
        let count = joining.map(|members| members.len());
        let fits = count.is_some_and(|count| self.bars_invitation(sender.id, count).is_none());
        let late = Instant::now() >= merger.expires || sender.mailbox.is_closed();
        if !yes || !fits || late {
            return self.decline_merger(&merger);
        }
        // Whoever is offline keeps the place it has in its party.
        let members = self.groups[&party].clone();
        let away: Vec<_> = members
            .iter()
            .filter_map(|member| Some((member.id, self.absent.remove(&member.id)?)))
            .collect();
        self.dissolve(party)?;
        for member in &members {
            self.board.joined(member.id);
        }
        self.absent.extend(away);
        self.leave_queue(sender.id, "SMT_DUNGEONMATCHING_CANCEL2")?;
        let joining = members.iter().map(|member| member.id);
        let id = match self.group(sender.id) {
            Some(id) => {
                joining.for_each(|member| self.join_party(id, member));
                id
            }
            None => {
                let everybody: Vec<i32> = std::iter::once(sender.id).chain(joining).collect();
                let id = self.begin_alone(sender);
                self.form_party(id, &everybody);
                id
            }
        };
        self.groups.get_mut(&id).unwrap().extend(members.clone());
        self.publish(id)?;
        for member in &members {
            self.show_markers(member)?;
        }
        Ok(())
    }

    /// `player` has left the world: nobody waits for its question or its answer.
    pub(super) fn forget_mergers(&mut self, player: i32) {
        self.mergers
            .retain(|_, merger| merger.sender.id != player && merger.leader != player);
    }

    fn decline_merger(&self, merger: &Merger) -> io::Result<()> {
        let mut asked = self.groups.get(&merger.party).into_iter().flatten();
        let leader = asked.find(|member| member.id == merger.leader);
        let name = leader.map_or("", |leader| leader.name.as_str());
        notice(
            &merger.sender,
            "SMT_PARTY_REJECT_OPPNENT",
            &[("Opponent", name)],
        )
    }

    /// Ends the questions to whole parties that nobody has answered in time.
    pub(super) fn expire_mergers(&mut self, now: Instant) -> io::Result<()> {
        let late = self.mergers.extract_if(|_, merger| merger.expires <= now);
        for (_, merger) in late.collect::<Vec<_>>() {
            self.decline_merger(&merger)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tera_protocol::field_u16;
    use tokio::sync::mpsc;

    use super::*;
    use crate::party::testing::player;

    type Inbox = mpsc::Receiver<Vec<u8>>;

    fn frames(inbox: &mut Inbox) -> Vec<Vec<u8>> {
        std::iter::from_fn(|| inbox.try_recv().ok()).collect()
    }

    fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
        let of_kind = frames
            .iter()
            .filter(|frame| field_u16(frame, 2).unwrap() == P::OPCODE);
        of_kind.map(|frame| P::decode(frame).unwrap()).collect()
    }

    /// Whether `inbox` holds the system message `name`.
    fn reads(inbox: &mut Inbox, name: &str) -> bool {
        let id = format!("@{}", tera_protocol::sysmsg::id(name).unwrap());
        let read = all::<S_SYSTEM_MESSAGE>(&frames(inbox));
        read.iter()
            .any(|one| one.Message.split('\x0b').next() == Some(&id))
    }

    fn ids(parties: &Directory, one: i32) -> Vec<i32> {
        parties
            .members(one)
            .iter()
            .map(|member| member.id)
            .collect()
    }

    fn join(parties: &mut Directory, sender: &Player, recipient: Player) {
        let id = recipient.id;
        parties.invite(sender.clone(), recipient).unwrap();
        let number = parties.next_id;
        parties.respond(id, number, true, false).unwrap();
    }

    /// A raid led by player 1, with the inboxes of its `count` members.
    fn raid(count: i32) -> (Directory, Player, Vec<Inbox>) {
        let mut parties = Directory::default();
        let (leader, inbox, _) = player(1);
        parties.form_raid(&leader, false).unwrap();
        let mut inboxes = vec![inbox];
        for id in 2..=count {
            let (member, inbox, _) = player(id);
            join(&mut parties, &leader, member);
            inboxes.push(inbox);
        }
        (parties, leader, inboxes)
    }

    #[test]
    fn a_raid_holds_thirty_in_groups_of_five() {
        let (mut parties, leader, mut inboxes) = raid(1);
        for id in 2..=30 {
            inboxes.iter_mut().for_each(|inbox| drop(frames(inbox)));
            let (member, mut inbox, _) = player(id);
            // The mailboxes of these tests hold 64 frames, those of the game 128.
            join(&mut parties, &leader, member);
            let told = frames(&mut inboxes[0]);
            let stats: Vec<S_PARTY_MEMBER_STAT_UPDATE> = all(&told);
            assert_eq!(stats.len(), 1, "only the new one is news");
            let told = frames(&mut inbox);
            let stats: Vec<S_PARTY_MEMBER_STAT_UPDATE> = all(&told);
            assert_eq!(stats.len(), id as usize, "a new one hears of all");
            let roster = all::<S_PARTY_MEMBER_LIST>(&told).pop().unwrap();
            assert!(roster.Raid && roster.MemberLimit == 30);
            let places: Vec<i32> = roster.Members.iter().map(|member| member.Order).collect();
            assert_eq!(places, (0..id).collect::<Vec<_>>());
            inboxes.push(inbox);
        }
        let (late, _late, _) = player(31);
        parties.invite(leader.clone(), late).unwrap();
        assert_eq!(ids(&parties, 1).len(), 30);
        assert!(parties.invites.is_empty());

        // Buffs of a party reach the group.
        let squad = |parties: &Directory, one| {
            let mut squad: Vec<i32> = parties.squad(one).map(|member| member.id).collect();
            squad.sort_unstable();
            squad
        };
        assert_eq!(squad(&parties, 7), [6, 7, 8, 9, 10]);
        let id = parties.group(1).unwrap();
        parties.swap_places(id, 6, 0).unwrap();
        assert_eq!(squad(&parties, 7), [2, 3, 4, 5, 7]);
        // Who leads does not depend on the place.
        assert_eq!(ids(&parties, 1)[0], 1);
        // Forged places change nothing.
        for (from, to) in [(-1, 2), (0, 30), (i32::MAX, i32::MIN), (3, 3)] {
            parties.swap_places(id, from, to).unwrap();
        }
        assert_eq!(squad(&parties, 7), [2, 3, 4, 5, 7]);

        // A free place goes to the next one, and the others keep theirs.
        parties.leave(3).unwrap();
        let (new, _new, _) = player(40);
        join(&mut parties, &leader, new);
        assert_eq!(squad(&parties, 7), [2, 4, 5, 7, 40]);
    }

    #[test]
    fn a_team_is_a_party_or_a_raid_and_leaves_the_old_one() {
        let mut parties = Directory::default();
        let (players, _inboxes): (Vec<_>, Vec<_>) = (1..=8)
            .map(|id| {
                let (player, inbox, work) = player(id);
                (player, (inbox, work))
            })
            .unzip();
        parties.team_up(players[..1].to_vec()).unwrap();
        assert!(ids(&parties, 1).is_empty());
        parties.team_up(players[..5].to_vec()).unwrap();
        assert_eq!(ids(&parties, 1), [1, 2, 3, 4, 5]);
        assert_eq!(parties.raid_size(1), None);
        parties.team_up(players[1..].to_vec()).unwrap();
        assert_eq!(ids(&parties, 2), [2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(parties.raid_size(2), Some(7));
        assert!(ids(&parties, 1).is_empty());
    }

    #[test]
    fn who_comes_back_into_a_raid_hears_of_everybody() {
        let (mut parties, _leader, mut inboxes) = raid(7);
        parties.disconnect(7);
        inboxes.iter_mut().for_each(|inbox| drop(frames(inbox)));
        let (back, mut inbox, _) = player(7);
        parties.rejoin(back).unwrap();
        let told: Vec<S_PARTY_MEMBER_STAT_UPDATE> = all(&frames(&mut inbox));
        assert_eq!(told.len(), 7);
        let told: Vec<S_PARTY_MEMBER_STAT_UPDATE> = all(&frames(&mut inboxes[1]));
        assert_eq!(told.len(), 1);
    }

    #[test]
    fn only_the_leader_forms_a_raid_and_not_in_a_dungeon() {
        let mut parties = Directory::default();
        let ((alice, mut to_alice, _), (boris, mut to_boris, _)) = (player(1), player(2));
        parties
            .gm_make_party(alice.clone(), vec![boris.clone()])
            .unwrap();
        parties.form_raid(&boris, false).unwrap();
        assert!(reads(&mut to_boris, "SMT_PARTY_CANT_YOUR_NOT_PARTYMASTER"));
        parties.form_raid(&alice, true).unwrap();
        assert!(reads(
            &mut to_alice,
            "SMT_UNIONPARTY_CANT_GROUPMAKE_INDUNGEON"
        ));
        assert_eq!(parties.raid_size(1), None);
        let id = parties.group(1).unwrap();
        parties.swap_places(id, 0, 1).unwrap();
        assert_eq!(parties.raid_size(2), None, "a party has no places");
        parties.form_raid(&alice, false).unwrap();
        assert_eq!(parties.raid_size(2), Some(2));
        parties.dissolve(id).unwrap();
        assert!(parties.raids.is_empty() && parties.raid_size(1).is_none());
    }

    #[test]
    fn the_leader_lets_others_invite_and_takes_that_back() {
        let mut parties = Directory::default();
        let ((alice, _alice, _), (boris, mut to_boris, _)) = (player(1), player(2));
        parties
            .gm_make_party(alice.clone(), vec![boris.clone()])
            .unwrap();
        let id = parties.group(1).unwrap();
        let (clara, _clara, _) = player(3);
        parties.invite(boris.clone(), clara.clone()).unwrap();
        assert!(parties.invites.is_empty());

        parties.authorize(id, 2, true).unwrap();
        parties.authorize(id, 2, true).unwrap();
        let told = frames(&mut to_boris);
        assert_eq!(all::<S_CHANGE_PARTY_MEMBER_AUTHORITY>(&told).len(), 1);
        join(&mut parties, &boris, clara);
        assert_eq!(ids(&parties, 3), [1, 2, 3]);
        let told: Vec<S_PARTY_MEMBER_LIST> = all(&frames(&mut to_boris));
        let may = told.last().unwrap().Members.iter();
        assert_eq!(
            may.map(|one| one.CanInvite).collect::<Vec<_>>(),
            [true, true, false]
        );

        // An invitation dies with the right to it.
        let (dora, _dora, _) = player(4);
        parties.invite(boris.clone(), dora.clone()).unwrap();
        parties.authorize(id, 2, false).unwrap();
        parties.respond(4, parties.next_id, true, false).unwrap();
        assert!(parties.members(4).is_empty());
        // And the right with the membership.
        parties.authorize(id, 2, true).unwrap();
        parties.leave(2).unwrap();
        join(&mut parties, &alice, boris.clone());
        assert!(!parties.may_invite(id, 2));
        // Neither the leader nor strangers are in the list.
        for stranger in [1, 9] {
            parties.authorize(id, stranger, true).unwrap();
        }
        assert!(parties.inviters.is_empty());
    }

    /// The number of the question whether a whole party joins, that `inbox` holds.
    fn merger(inbox: &mut Inbox) -> Option<i64> {
        let asked = all::<S_MERGE_PARTY_TO_RAID>(&frames(inbox));
        asked.last().map(|asked| asked.Id)
    }

    #[test]
    fn a_whole_party_joins_a_raid_when_its_leader_agrees() {
        let (mut parties, leader, mut inboxes) = raid(26);
        let four: Vec<_> = (31..=34).map(player).collect();
        let of = |index: usize| four[index].0.clone();
        parties
            .gm_make_party(of(0), vec![of(1), of(2), of(3)])
            .unwrap();
        parties.disconnect(34);
        let mut asked = four;
        // Any of its members can be named, and the leader answers.
        let boris = asked[1].0.clone();
        parties.invite_party(leader.clone(), boris.clone()).unwrap();
        assert_eq!(merger(&mut asked[1].1), None);
        let number = merger(&mut asked[0].1).unwrap();
        parties.answer_merger(32, number, true).unwrap();
        assert_eq!(ids(&parties, 1).len(), 26, "it is not his question");
        drop(frames(&mut inboxes[0]));
        parties.answer_merger(31, number, true).unwrap();
        assert_eq!(ids(&parties, 1).len(), 30);
        assert!(parties.is_absent(34), "who is offline keeps the place");
        assert_eq!(parties.groups.len(), 1);
        let told: Vec<S_PARTY_MEMBER_LIST> = all(&frames(&mut inboxes[0]));
        assert_eq!(told.last().unwrap().Members.len(), 30);

        // There is no room for another two.
        let ((emil, mut to_emil, _), (fred, _fred, _)) = (player(41), player(42));
        parties.gm_make_party(emil.clone(), vec![fred]).unwrap();
        parties.invite_party(leader, emil).unwrap();
        assert_eq!(merger(&mut to_emil), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_question_to_a_party_ends_with_a_no_its_time_or_its_people() {
        let pair = |parties: &mut Directory, first| {
            let ((one, inbox, _), (two, other, _)) = (player(first), player(first + 1));
            parties.gm_make_party(one.clone(), vec![two]).unwrap();
            (one, inbox, other)
        };
        let mut parties = Directory::default();
        let (alice, mut to_alice, _boris) = pair(&mut parties, 1);
        let (clara, mut to_clara, _dora) = pair(&mut parties, 3);
        let ask = |parties: &mut Directory, inbox: &mut Inbox| {
            parties.invite_party(alice.clone(), clara.clone()).unwrap();
            merger(inbox)
        };
        let refusal = "SMT_PARTY_REJECT_OPPNENT";
        let number = ask(&mut parties, &mut to_clara).unwrap();
        // One question at a time, whoever asks.
        assert_eq!(ask(&mut parties, &mut to_clara), None);
        parties.answer_merger(3, number, false).unwrap();
        assert!(reads(&mut to_alice, refusal));
        parties.answer_merger(3, number, true).unwrap();
        assert_eq!(ids(&parties, 1), [1, 2]);

        let number = ask(&mut parties, &mut to_clara).unwrap();
        tokio::time::advance(invite_duration() + Duration::from_secs(1)).await;
        parties.expire_invites(Instant::now()).unwrap();
        assert!(reads(&mut to_alice, refusal));
        parties.answer_merger(3, number, true).unwrap();
        assert_eq!(ids(&parties, 1), [1, 2]);

        // Another leader was not asked.
        let number = ask(&mut parties, &mut to_clara).unwrap();
        let id = parties.group(3).unwrap();
        parties.set_leader(id, 1).unwrap();
        parties.answer_merger(3, number, true).unwrap();
        assert_eq!(ids(&parties, 1), [1, 2]);
        parties.set_leader(id, 1).unwrap();

        // Whoever asked has gone.
        let number = ask(&mut parties, &mut to_clara).unwrap();
        parties.disconnect(1);
        parties.answer_merger(3, number, true).unwrap();
        assert_eq!(ids(&parties, 3), [3, 4]);
        assert!(parties.mergers.is_empty());
    }

    #[test]
    fn two_parties_become_one_of_five_at_most() {
        let mut parties = Directory::default();
        let people: Vec<_> = (1..=7).map(player).collect();
        let one = |id: usize| people[id - 1].0.clone();
        parties.gm_make_party(one(1), vec![one(2), one(3)]).unwrap();
        parties.gm_make_party(one(4), vec![one(5), one(6)]).unwrap();
        parties.invite_party(one(1), one(4)).unwrap();
        assert!(parties.mergers.is_empty(), "six are too many");
        parties.leave(6).unwrap();
        // Somebody alone can bring a party together as well, and leads it then.
        parties.invite_party(one(7), one(4)).unwrap();
        let number = *parties.mergers.keys().next().unwrap();
        parties.answer_merger(4, number, true).unwrap();
        assert_eq!(ids(&parties, 5), [7, 4, 5]);
    }
}
