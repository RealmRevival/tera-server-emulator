// SPDX-License-Identifier: AGPL-3.0-only
//! The copies of dungeons, and who may be in them. No party leads anybody among strangers.
//!
//! 1. **Right.** A player may be in a copy as a member of a party that has it, or by a right
//!    of its own: by making it alone, by paying in it, or by having been in it when the party
//!    ended. Whoever leaves a party loses the membership, never that right.
//! 2. **Which copy.** Whoever stands in one with a right stays in it, whatever changes. Whoever
//!    comes from outside gets that of its party, without a party the one it has a right in, or
//!    else a new one. To arrive in another copy ends the right in the older one.
//! 3. **Party.** It has one copy of a dungeon. It takes the one a member stands in, when it forms,
//!    when that member joins, or when somebody enters. If nobody stands in one when it forms, it
//!    takes the one its leader has a right in, unless somebody else is in there. Without any of
//!    these it takes the one in which a member has paid a run and not cleared it, unless somebody
//!    else is in there; that member gets back into it alone even then. So nobody pays twice for
//!    having joined a party that has no such dungeon. Two parties may
//!    have the same one, if somebody who has a right in it has changed the party: whichever comes
//!    first has it, and the other one gets a new one. Whoever of the other one is inside stays, and
//!    whoever has paid there comes back into it, so only these may meet another party.
//! 4. **Reset.** A player gives up its own rights, a party its claim and the rights of the members
//!    who are there. Nobody of them may stand inside. To give up a quest that leads there does the
//!    same for the player, a paid run included, since the quest would not find its scenes again.
//!    A quest that goes back by itself never costs a paid run.
//! 5. **End.** A copy ends when nobody stands in it and either nobody has a right in it or the
//!    time of its dungeon is over (`keep_min` in `services/dungeon_places.tsv`). Whoever loses the
//!    connection stands there for some minutes more ([`Departure::Lost`]).
//!
//! A full copy takes in nobody who has not paid in it: when parties change, those of the old one
//! may still stand there ([`Directory::is_full_for`]).
//!
//! A dungeon made for one player has a copy for each, also in a party. The run of a matched party
//! has a copy of its own (`matched.rs`). In a dungeon without `keep_min` everybody meets.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    time::Duration,
};

use tokio::time::Instant;

use super::{Directory, rolls::notice};
use crate::online::Online;

/// How long somebody may stay in a dungeon that belongs to it no longer.
const LOST: Duration = Duration::from_secs(4);
/// How often those who are still there are sent out.
const SEND_OUT_AGAIN: Duration = Duration::from_secs(10);

/// What a copy of a map was made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CopyKind {
    /// A party, or a player without one.
    Party,
    /// One player, also in a party.
    Private,
    /// The run of a matched party.
    Matched,
    /// A match in a battleground. Two teams stand in it, whatever parties they are, so none of the
    /// rules above holds for it: the match says who comes in, and ends it
    /// (`state/battlegrounds.rs`).
    Battleground,
}

/// A copy of a map. No two have the same number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CopyId {
    pub number: u64,
    pub kind: CopyKind,
}

impl CopyId {
    pub fn new(number: u64, kind: CopyKind) -> Self {
        Self { number, kind }
    }
}

#[cfg(test)]
impl CopyId {
    pub fn matched(number: u64) -> Self {
        Self::new(number, CopyKind::Matched)
    }

    pub fn private(number: u64) -> Self {
        Self::new(number, CopyKind::Private)
    }
}

struct Copy {
    id: CopyId,
    dungeon: i32,
    /// The parties whose members may be in it: more than one if somebody who has paid in it has
    /// changed the party.
    parties: BTreeSet<u64>,
    /// Those that got a new one because another party was playing here.
    former: BTreeSet<u64>,
    /// Who has a right of its own.
    rights: HashSet<i32>,
    /// Who has paid a run in it.
    paid: HashSet<i32>,
    /// Whose paid run there is cleared.
    cleared: HashSet<i32>,
    /// Who has had what a newcomer gets once.
    welcomed: HashSet<i32>,
    /// Whose right ends with the step out.
    lapsing: HashSet<i32>,
    /// Who has arrived in it and in no other one since.
    been: HashSet<i32>,
    /// Who is in it, or loads its map.
    inside: HashSet<i32>,
    /// Who has lost the connection in it, and until when that counts as inside.
    held: HashMap<i32, Instant>,
    /// When it ends if nobody is inside until then.
    ends_at: Instant,
}

impl Copy {
    /// Whether `player` is in it, or may be back in a moment.
    fn holds(&self, player: i32) -> bool {
        self.inside.contains(&player) || self.held.contains_key(&player)
    }

    fn is_empty(&self) -> bool {
        self.inside.is_empty() && self.held.is_empty()
    }

    /// Nothing connects `player` with it any more, but for its party.
    /// Whether nobody but these is in it.
    fn holds_only(&self, players: &[i32]) -> bool {
        let mut there = self.inside.iter().chain(self.held.keys());
        there.all(|one| players.contains(one))
    }

    fn forget(&mut self, player: i32) {
        self.rights.remove(&player);
        self.paid.remove(&player);
        self.cleared.remove(&player);
        self.lapsing.remove(&player);
        self.been.remove(&player);
    }
}

/// The copies that belong to parties and players. Those of matched parties are in their runs.
#[derive(Default)]
pub(super) struct Copies {
    all: Vec<Copy>,
    last: u64,
    /// Zones besides the dungeons of the table of which everybody has a copy.
    private: BTreeSet<i32>,
    /// GMs in the copy of somebody else, or on the way there, with its continent.
    guests: HashMap<i32, (i32, CopyId)>,
    /// Who has to leave its copy, and when it is sent out next.
    lost: HashMap<i32, Instant>,
    /// The copies in which players have left the world.
    left: HashMap<i32, CopyId>,
    /// Those of the battleground matches under way.
    matches: HashSet<CopyId>,
}

fn keep_time(dungeon: i32) -> Duration {
    let keep = tera_assets::dungeon_place(dungeon).and_then(|place| place.keep_min);
    Duration::from_secs(60 * keep.unwrap_or(0))
}

/// How long whoever loses the connection still counts as inside.
fn hold_time() -> Duration {
    Duration::from_secs_f64(tera_assets::constant("lost_connection_hold_sec"))
}

/// How a player leaves the place where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Departure {
    /// It travels or logs out.
    Meant,
    /// Its connection broke, and it may be back in a moment.
    Lost,
}

impl Copies {
    pub(super) fn next(&mut self, kind: CopyKind) -> CopyId {
        self.last += 1;
        CopyId::new(self.last, kind)
    }

    fn kind(&self, zone: i32) -> Option<CopyKind> {
        let place = tera_assets::dungeon_place(zone);
        if self.private.contains(&zone) || place.is_some_and(|place| place.private) {
            Some(CopyKind::Private)
        } else {
            place.and_then(|place| place.keep_min.map(|_| CopyKind::Party))
        }
    }

    fn get(&self, id: CopyId) -> Option<&Copy> {
        self.all.iter().find(|copy| copy.id == id)
    }

    /// `player` is in `copy` now, or in none of these. Returns the copies that end with that.
    fn step_into(
        &mut self,
        player: i32,
        new: Option<CopyId>,
        departure: Departure,
        now: Instant,
    ) -> Vec<CopyId> {
        self.lost.remove(&player);
        for copy in &mut self.all {
            copy.held.remove(&player);
            if Some(copy.id) == new {
                copy.inside.insert(player);
            } else if copy.inside.remove(&player) {
                match departure {
                    Departure::Lost => {
                        copy.held.insert(player, now + hold_time());
                    }
                    Departure::Meant if copy.lapsing.contains(&player) => copy.forget(player),
                    Departure::Meant => {}
                }
                if copy.inside.is_empty() {
                    copy.ends_at = now + keep_time(copy.dungeon);
                }
            }
        }
        self.end(now)
    }

    /// Ends the copies in which nobody is and nobody has a right, or whose time is over.
    fn end(&mut self, now: Instant) -> Vec<CopyId> {
        for copy in &mut self.all {
            let late: Vec<i32> = copy
                .held
                .extract_if(|_, until| now >= *until)
                .map(|(player, _)| player)
                .filter(|player| copy.lapsing.contains(player))
                .collect();
            late.into_iter().for_each(|player| copy.forget(player));
        }
        self.end_those(|copy| {
            let wanted = !copy.parties.is_empty() || !copy.rights.is_empty();
            copy.is_empty() && (!wanted || now >= copy.ends_at)
        })
    }

    fn end_those(&mut self, over: impl Fn(&Copy) -> bool) -> Vec<CopyId> {
        let (over, stay) = std::mem::take(&mut self.all).into_iter().partition(over);
        self.all = stay;
        Vec::into_iter(over).map(|copy: Copy| copy.id).collect()
    }
}

/// Who wants its dungeons to begin anew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asker {
    Player(i32),
    Party(u64),
}

/// What a request to begin all dungeons anew leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reset {
    /// There is no copy to end.
    Nothing,
    /// Somebody is inside one.
    Occupied,
    Done,
}

impl Directory {
    /// Everybody has a copy of its own of these zones, whether they are dungeons or not.
    pub fn make_private(&mut self, zones: impl IntoIterator<Item = i32>) {
        self.copies.private.extend(zones);
    }

    /// Whether everybody who comes to `zone` comes into some copy of it.
    pub fn is_copied(&self, zone: i32) -> bool {
        self.copies.kind(zone).is_some()
    }

    /// Whether `player` may be in `copy`.
    fn may_be_in(&self, player: i32, copy: &Copy) -> bool {
        let party = self.group(player);
        copy.rights.contains(&player) || party.is_some_and(|id| copy.parties.contains(&id))
    }

    /// The copy of `zone` in which `player` stands with a right, and whether it has arrived.
    pub(super) fn copy_around(&self, player: i32, zone: i32) -> Option<(CopyId, bool)> {
        let mut all = self.copies.all.iter();
        let here = all.find(|copy| {
            copy.dungeon == zone && copy.holds(player) && self.may_be_in(player, copy)
        })?;
        Some((here.id, here.been.contains(&player)))
    }

    /// The copy of `zone` that `player` comes into from outside, if there is one, and whether the
    /// player has been in it.
    pub(super) fn own_copy(&self, player: i32, zone: i32) -> Option<(CopyId, bool)> {
        let kind = self.copies.kind(zone)?;
        let mut all = self.copies.all.iter().filter(|copy| copy.dungeon == zone);
        let party = self.group(player).filter(|_| kind == CopyKind::Party);
        let copy = match party {
            None => all.find(|copy| copy.rights.contains(&player)),
            Some(id) => all
                .clone()
                .find(|copy| {
                    let had = copy.parties.contains(&id) || copy.former.contains(&id);
                    had && copy.paid.contains(&player)
                })
                .or_else(|| {
                    let mut all = all.clone();
                    all.find(|copy| copy.parties.contains(&id) && self.is_free_for(id, copy))
                })
                .or_else(|| {
                    let mut members = self.groups[&id].iter();
                    let free = |copy: &&Copy| self.is_free_for(id, copy);
                    let all = all.clone().filter(free);
                    members.find_map(|member| all.clone().find(|copy| brings(copy, member.id)))
                })
                .or_else(|| all.find(|copy| has_bought(copy, player))),
        }?;
        Some((copy.id, copy.been.contains(&player)))
    }

    /// Whether no other party that has `copy` stands in it.
    fn is_free_for(&self, party: u64, copy: &Copy) -> bool {
        let mut there = copy.inside.iter().chain(copy.held.keys());
        there.all(|&one| {
            let other = self.group(one).filter(|&other| other != party);
            other.is_none_or(|other| !copy.parties.contains(&other))
        })
    }

    /// The run of `player` in the copy with this number is paid, and `now` if it has cost
    /// something this moment.
    pub fn note_paid(&mut self, player: i32, number: u64, now: bool) {
        let mut all = self.copies.all.iter_mut();
        if let Some(copy) = all.find(|copy| copy.id.number == number) {
            copy.rights.insert(player);
            copy.paid.insert(player);
            // Whatever it had given up before, what it has just bought is its own.
            if now {
                copy.lapsing.remove(&player);
            }
        }
    }

    /// Whether `player` comes into the copy with this number for the first time.
    pub fn welcome(&mut self, player: i32, number: u64) -> bool {
        let mut all = self.copies.all.iter_mut();
        if let Some(copy) = all.find(|copy| copy.id.number == number) {
            return copy.welcomed.insert(player);
        }
        let run = self.runs.values_mut().find(|run| run.copy.number == number);
        run.is_some_and(|run| run.welcomed.insert(player))
    }

    /// The run of `player` in the copy with this number is cleared.
    pub fn note_cleared(&mut self, player: i32, number: u64) {
        let mut all = self.copies.all.iter_mut();
        if let Some(copy) = all.find(|copy| copy.id.number == number) {
            copy.cleared.insert(player);
        }
    }

    /// Whether the copy of `zone` that `player` comes into, or is in without having arrived, has
    /// as many players as may be there together. Whoever has paid in it gets in all the same (an
    /// emulator choice).
    pub fn is_full_for(&self, player: i32, zone: i32) -> bool {
        let copy = self.copy_of(player, zone);
        let copy = copy.and_then(|(copy, _)| self.copies.get(copy));
        let copy = copy.filter(|copy| copy.id.kind == CopyKind::Party);
        copy.is_some_and(|copy| {
            let there = copy.been.iter().filter(|&&one| copy.holds(one));
            let most = tera_assets::raid_dungeon(zone).unwrap_or(super::LIMIT);
            !copy.paid.contains(&player)
                && there.filter(|&&one| one != player).count() >= most.max(super::LIMIT)
        })
    }

    /// Whether `copy` is one of these or that of a match, and has not ended.
    pub(super) fn has_copy(&self, copy: CopyId) -> bool {
        self.copies.get(copy).is_some() || self.copies.matches.contains(&copy)
    }

    /// A GM goes to somebody who is in `copy` on continent `zone`: it comes into the same one.
    /// False when that has ended.
    pub fn visit_copy(&mut self, gm: i32, zone: i32, copy: CopyId) -> bool {
        let exists = self.exists(copy);
        if exists {
            self.copies.guests.insert(gm, (zone, copy));
        }
        exists
    }

    /// The GM visits nobody any more.
    pub fn cancel_visit(&mut self, gm: i32) {
        self.copies.guests.remove(&gm);
    }

    /// Whether `player` is a guest in the copy of somebody else on continent `zone`.
    pub fn is_guest(&self, player: i32, zone: i32) -> bool {
        self.guest_copy(player, zone).is_some()
    }

    /// The copy of a new match in a battleground, which says itself who comes into it.
    pub(crate) fn open_match(&mut self) -> CopyId {
        let copy = self.copies.next(CopyKind::Battleground);
        self.copies.matches.insert(copy);
        copy
    }

    /// The match in `copy` is over, and nobody comes into it any more.
    pub(crate) fn end_match(&mut self, copy: CopyId) {
        self.copies.matches.remove(&copy);
        self.forget_guests(&[copy]);
    }

    /// Whether `player`, who stands in `copy` of `zone`, has no right to be there.
    pub fn is_stranger(&self, player: i32, zone: i32, copy: CopyId) -> bool {
        if copy.kind == CopyKind::Battleground {
            return false;
        }
        let may = match self.copies.get(copy) {
            Some(copy) => self.may_be_in(player, copy),
            None => self.run_of_copy(player) == Some(copy),
        };
        !may && !self.is_guest(player, zone)
    }

    /// The copy of `zone` that `player` visits as a GM.
    pub(super) fn guest_copy(&self, player: i32, zone: i32) -> Option<CopyId> {
        let (at, copy) = *self.copies.guests.get(&player)?;
        (at == zone && self.exists(copy)).then_some(copy)
    }

    /// `player` goes to `zone`, and visits nobody anywhere else.
    pub(super) fn end_visit(&mut self, player: i32, zone: i32) {
        if self.guest_copy(player, zone).is_none() {
            self.copies.guests.remove(&player);
        }
    }

    /// Nobody can visit these copies any more.
    pub(super) fn forget_guests(&mut self, over: &[CopyId]) {
        let guests = &mut self.copies.guests;
        guests.retain(|_, (_, copy)| !over.contains(copy));
    }

    /// How the store tells the runs of `player` in the dungeon `zone` apart: the number of the
    /// copy it comes into, 0 for one that is not made yet.
    pub fn run_key(&self, player: i32, zone: i32) -> u64 {
        self.copy_of(player, zone)
            .map_or(0, |(copy, _)| copy.number)
    }

    /// The copy of `zone` for `player`, who comes from outside, made now if there is none. `None`
    /// where everybody is in the same world.
    pub(super) fn place(&mut self, player: i32, zone: i32) -> Option<CopyId> {
        let kind = self.copies.kind(zone)?;
        let party = self.group(player).filter(|_| kind == CopyKind::Party);
        if let Some((id, _)) = self.own_copy(player, zone) {
            let mut all = self.copies.all.iter_mut();
            if let Some(copy) = all.find(|copy| copy.id == id) {
                let party = party.filter(|party| !copy.former.contains(party));
                copy.parties.extend(party);
            }
            return Some(id);
        }
        // The party has no other one from now on.
        if let Some(party) = party {
            let given_up = self.end_claim(party, |copy| copy.dungeon == zone);
            for copy in &mut self.copies.all {
                if given_up.contains(&copy.id) {
                    copy.former.insert(party);
                }
            }
        }
        let id = self.copies.next(kind);
        self.copies.all.push(Copy {
            id,
            dungeon: zone,
            parties: party.into_iter().collect(),
            former: BTreeSet::new(),
            paid: HashSet::new(),
            cleared: HashSet::new(),
            welcomed: HashSet::new(),
            rights: party.is_none().then_some(player).into_iter().collect(),
            lapsing: HashSet::new(),
            been: HashSet::new(),
            inside: HashSet::new(),
            held: HashMap::new(),
            ends_at: Instant::now() + keep_time(zone),
        });
        Some(id)
    }

    /// `player` is in `copy` now, or loads its map; `None` for the world of everybody.
    pub(super) fn step_into(&mut self, player: i32, copy: Option<CopyId>) {
        let now = Instant::now();
        let over = self.copies.step_into(player, copy, Departure::Meant, now);
        self.ended_copies.extend(over);
    }

    /// `player` leaves the world.
    pub(super) fn step_out(&mut self, player: i32, departure: Departure) {
        let mut all = self.copies.all.iter();
        let here = all.find(|copy| copy.inside.contains(&player));
        let here = here.map(|copy| copy.id);
        let here = here.or_else(|| self.run_copy(player));
        match here {
            Some(copy) => self.copies.left.insert(player, copy),
            None => self.copies.left.remove(&player),
        };
        let over = self
            .copies
            .step_into(player, None, departure, Instant::now());
        self.ended_copies.extend(over);
    }

    /// The copy of `zone` in which `player` has left the world, if it may still be there and had
    /// arrived. It is asked once.
    pub(super) fn take_left(&mut self, player: i32, zone: i32) -> Option<CopyId> {
        let left = self.copies.left.remove(&player)?;
        let back = match self.copies.get(left) {
            Some(copy) => {
                copy.dungeon == zone && copy.been.contains(&player) && self.may_be_in(player, copy)
            }
            None => self.has_been_on_run(player, zone, left),
        };
        back.then_some(left)
    }

    /// `player` has arrived in the copy of `zone` it is in, or in that of its matched party: from
    /// now on it has been there, and has nothing more to do with older ones.
    pub(super) fn note_visit(&mut self, player: i32, zone: i32) {
        if self.is_guest(player, zone) {
            return;
        }
        let all = self.copies.all.iter_mut();
        for copy in all.filter(|copy| copy.dungeon == zone) {
            if copy.inside.contains(&player) {
                copy.been.insert(player);
            } else {
                copy.forget(player);
            }
        }
        self.end_copies(Instant::now());
    }

    /// The new party `id` of `members`, the leader first, takes over dungeons.
    pub(super) fn form_party(&mut self, id: u64, members: &[i32]) {
        let dungeons: BTreeSet<i32> = self.copies.all.iter().map(|copy| copy.dungeon).collect();
        for dungeon in dungeons {
            let all = self.copies.all.iter();
            let all = all.filter(|copy| copy.dungeon == dungeon);
            let mut order = members.iter();
            let stands = order.find_map(|&one| {
                let mut all = all.clone();
                all.find(|copy| brings(copy, one) && self.is_free_for(id, copy))
            });
            let leads = || {
                all.clone().find(|copy| {
                    copy.id.kind == CopyKind::Party
                        && members.first().is_some_and(|one| copy.rights.contains(one))
                        && copy.holds_only(members)
                })
            };
            let bought = || {
                members.iter().find_map(|&one| {
                    let mut all = all.clone();
                    all.find(|copy| has_bought(copy, one) && copy.holds_only(members))
                })
            };
            let taken = stands.or_else(leads).or_else(bought);
            let taken = taken.map(|copy| copy.id);
            let mut all = self.copies.all.iter_mut();
            if let Some(copy) = all.find(|copy| Some(copy.id) == taken) {
                copy.parties.insert(id);
            }
        }
    }

    /// `player` joins party `id` and brings the dungeon it stands in, or else the one in which it
    /// has paid a run and not cleared it, if the party has none.
    pub(super) fn join_party(&mut self, id: u64, player: i32) {
        let all = self.copies.all.iter();
        let known: HashSet<i32> = all
            .filter(|copy| copy.parties.contains(&id))
            .map(|copy| copy.dungeon)
            .collect();
        let mut members = vec![player];
        members.extend(self.groups.get(&id).into_iter().flatten().map(|one| one.id));
        let all = self.copies.all.iter();
        let all = all.filter(|copy| !known.contains(&copy.dungeon));
        let stands = all
            .clone()
            .filter(|copy| brings(copy, player) && self.is_free_for(id, copy));
        let bought = all.filter(|copy| has_bought(copy, player) && copy.holds_only(&members));
        // One of each dungeon, and the one it stands in before the other.
        let mut brought: HashMap<i32, CopyId> = HashMap::new();
        for copy in stands.chain(bought) {
            brought.entry(copy.dungeon).or_insert(copy.id);
        }
        for copy in &mut self.copies.all {
            if brought.get(&copy.dungeon) == Some(&copy.id) {
                copy.parties.insert(id);
            }
        }
    }

    /// Party `id` is no more, or not any more in `dungeon`: whoever of its members has been in
    /// its copies has a right of its own there.
    pub(super) fn end_claims(&mut self, id: u64, dungeon: Option<i32>) {
        self.end_claim(id, |copy| {
            dungeon.is_none_or(|dungeon| dungeon == copy.dungeon)
        });
        self.end_copies(Instant::now());
    }

    /// Party `id` has none of `those` copies any more, and whoever of its members has been in one, or
    /// is on the way in, may stay there. Returns which.
    fn end_claim(&mut self, id: u64, those: impl Fn(&Copy) -> bool) -> Vec<CopyId> {
        let members = self.groups.get(&id).into_iter().flatten();
        let members: Vec<i32> = members.map(|member| member.id).collect();
        let mut ended = Vec::new();
        for copy in &mut self.copies.all {
            if those(copy) && copy.parties.remove(&id) {
                let there = |one: &&i32| copy.been.contains(one) || copy.holds(**one);
                let there: Vec<i32> = members.iter().filter(there).copied().collect();
                copy.rights.extend(there);
                ended.push(copy.id);
            }
        }
        ended
    }

    /// A quest of `player` that leads into `dungeons` has gone back: for the player the copies it is
    /// not in are over, since their scenes have been played. Only a run it has paid stays its own.
    pub fn forget_visits(&mut self, player: i32, dungeons: &[i32]) {
        for copy in &mut self.copies.all {
            if dungeons.contains(&copy.dungeon) && !copy.holds(player) {
                copy.been.remove(&player);
                if !copy.paid.contains(&player) {
                    copy.forget(player);
                }
            }
        }
        self.end_copies(Instant::now());
    }

    /// `player` has given up a quest that leads into `dungeons`, and may take it again: it is done
    /// with their copies, with the one it is in at the step out.
    pub fn give_up(&mut self, player: i32, dungeons: &[i32]) {
        for copy in &mut self.copies.all {
            if !dungeons.contains(&copy.dungeon) {
                continue;
            }
            if copy.holds(player) {
                copy.lapsing.insert(player);
            } else {
                copy.forget(player);
            }
        }
        self.end_copies(Instant::now());
    }

    /// Ends the copies whose time is over.
    pub(super) fn end_copies(&mut self, now: Instant) {
        let over = self.copies.end(now);
        self.ended_copies.extend(over);
        let mut left = std::mem::take(&mut self.copies.left);
        left.retain(|_, copy| self.exists(*copy));
        self.copies.left = left;
    }

    /// Tells those who stand in a copy that has just stopped belonging to them, and returns who
    /// has to go now.
    pub fn strangers(&mut self, online: &Online, now: Instant) -> Vec<i32> {
        let mut out = Vec::new();
        let mut lost = std::mem::take(&mut self.copies.lost);
        lost.retain(|player, _| online.players.contains_key(player));
        for player in online.players.values() {
            let Some(copy) = player.instance.filter(|copy| copy.kind == CopyKind::Party) else {
                continue;
            };
            if !self.is_stranger(player.id, player.zone, copy) {
                lost.remove(&player.id);
                continue;
            }
            match lost.get_mut(&player.id) {
                None => {
                    if let Err(error) = notice(player, "SMT_LOST_DUNGEON_OWNERSHIP", &[]) {
                        tracing::warn!("Could not tell a player about its dungeon: {error}");
                    }
                    lost.insert(player.id, now + LOST);
                }
                Some(at) if now >= *at => {
                    out.push(player.id);
                    *at = now + SEND_OUT_AGAIN;
                }
                Some(_) => {}
            }
        }
        self.copies.lost = lost;
        out
    }

    /// Lets the dungeons of `asker` begin anew. Those of a matched party end by themselves.
    pub(super) fn reset_copies(&mut self, asker: Asker) -> Reset {
        let outcome = self.can_reset(asker);
        if outcome != Reset::Done {
            return outcome;
        }
        let there: Vec<i32> = match asker {
            Asker::Player(player) => vec![player],
            Asker::Party(id) => {
                let members = self.groups.get(&id).into_iter().flatten();
                let there = members.filter(|member| !self.is_absent(member.id));
                there.map(|member| member.id).collect()
            }
        };
        let own: Vec<CopyId> = self.copies_of(asker).map(|copy| copy.id).collect();
        for copy in &mut self.copies.all {
            if own.contains(&copy.id) {
                there.iter().for_each(|&player| copy.forget(player));
                if let Asker::Party(id) = asker {
                    copy.parties.remove(&id);
                }
            }
        }
        self.end_copies(Instant::now());
        outcome
    }

    /// The copies `asker` would give up: a party its own, a player those it has a right in,
    /// except that of its party.
    fn copies_of(&self, asker: Asker) -> impl Iterator<Item = &Copy> {
        self.copies.all.iter().filter(move |copy| match asker {
            Asker::Party(id) => copy.parties.contains(&id),
            Asker::Player(player) => {
                let shared = |id: u64| copy.parties.contains(&id);
                copy.rights.contains(&player) && !self.group(player).is_some_and(shared)
            }
        })
    }

    /// What [`Self::reset_copies`] would lead to. Only those who ask hinder it by being inside.
    pub(super) fn can_reset(&self, asker: Asker) -> Reset {
        let mut own = self.copies_of(asker).peekable();
        let mut occupied = |copy: &Copy| match asker {
            Asker::Player(player) => copy.holds(player),
            Asker::Party(id) => {
                let mut members = self.groups.get(&id).into_iter().flatten();
                members.any(|member| copy.holds(member.id))
            }
        };
        if own.peek().is_none() {
            Reset::Nothing
        } else if own.any(&mut occupied) {
            Reset::Occupied
        } else {
            Reset::Done
        }
    }
}

/// Whether `player` stands in `copy` with a right of its own, so that its party may take it.
fn brings(copy: &Copy, player: i32) -> bool {
    copy.id.kind == CopyKind::Party && copy.rights.contains(&player) && copy.holds(player)
}

/// Whether `player` has paid a run in `copy` that it can still finish.
fn has_bought(copy: &Copy, player: i32) -> bool {
    copy.id.kind == CopyKind::Party
        && copy.paid.contains(&player)
        && !copy.cleared.contains(&player)
}

#[cfg(test)]
mod tests;
