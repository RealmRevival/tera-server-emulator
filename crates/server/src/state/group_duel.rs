// SPDX-License-Identifier: AGPL-3.0-only
//! Duels between two teams of up to ten players, which the client calls deathmatches.
//!
//! One player opens the duel and is its master. Others come by its invitation or, where it is
//! open to everybody, by the name of one of those inside. Once all are ready the master starts
//! it. Who loses all HP keeps one and is out; so is who leaves in any other way. A team wins
//! when as many of the other one are out as was agreed, or all of them.
//!
//! The duel lives in the online registry, so everything that removes a player or its HP sees it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    time::Duration,
};
use tokio::time::Instant;

use tera_protocol::{packets::*, sysmsg, wire::Packet};

use crate::{
    duel::{RELATION_DUEL, RELATION_NEUTRAL, RELATION_PARTY},
    online::{Online, Player, WorkEvent, game_id},
};

/// The contract that invites to a duel between groups.
pub(crate) const CONTRACT: i32 = 18;
const SLOTS: usize = 10;
/// How far from the master everybody has to be to join and to start.
const RANGE: f32 = 1_500.0;
/// The longest fight.
const LIMIT: Duration = Duration::from_secs(360);
const COUNTDOWN: Duration = Duration::from_secs(5);
/// Time left when the client is warned.
const ALERT: Duration = Duration::from_secs(10);
/// How often each team hears of the HP of the other.
const HP_BEAT: Duration = Duration::from_secs(1);
const INVITATION: Duration = Duration::from_secs(30);
/// The longest advertisement (`RESTRICTION_GROUPDUEL_PR_MESSAGE`).
const LONGEST_MESSAGE: usize = 100;

#[derive(Clone, Copy, Debug, Default)]
struct Slot {
    player: Option<i32>,
    closed: bool,
    ready: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Gathering,
    /// Until when it counts down.
    Counting(Instant),
    /// Since when they fight.
    Fighting(Instant),
}

/// Where somebody stands: the team and the slot.
type Place = (usize, usize);

#[derive(Debug)]
struct GroupDuel {
    message: String,
    /// How many of a team have to be out; 0 for all.
    goal: i32,
    /// Whoever wants to may join.
    open: bool,
    master: i32,
    teams: [[Slot; SLOTS]; 2],
    /// How many of each team are out.
    out: [i32; 2],
    stage: Stage,
    alerted: bool,
    /// When the teams heard of each other's HP last, and what they heard.
    told: Option<Instant>,
    hp: HashMap<i32, i64>,
    /// Debuffs each player has from its rivals; they end with its part in the duel.
    debuffs: HashMap<i32, BTreeSet<u32>>,
    /// Everybody who began the fight, for its record: name, level and class.
    began: [Vec<(String, i32, i32)>; 2],
    /// Who is out but still in the game, and its team: the result is theirs as well.
    fallen: Vec<(i32, usize)>,
}

/// How a duel ended for one player.
#[derive(Clone, Debug)]
struct Record {
    began: [Vec<(String, i32, i32)>; 2],
    goal: i32,
    team: usize,
    won: [bool; 2],
}

#[derive(Debug)]
struct Invitation {
    duel: i32,
    sender: i32,
    recipient: i32,
    expires: Instant,
}

/// All duels between groups.
#[derive(Default)]
pub struct GroupDuels {
    next_id: i32,
    all: BTreeMap<i32, GroupDuel>,
    /// The duel each player is in.
    of: HashMap<i32, i32>,
    invitations: BTreeMap<i32, Invitation>,
    records: HashMap<i32, Record>,
    /// Teams whose fight is over: their party ends.
    disbanded: Vec<i32>,
}

/// Why somebody leaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exit {
    /// It wants to.
    Asked,
    /// A blow took all its HP.
    Beaten,
    /// It left the place or the game.
    Gone,
}

/// The client's system message that tells why something is refused.
type Refusal = &'static str;

fn text(name: &str, values: &[(&str, &str)]) -> io::Result<Vec<u8>> {
    S_SYSTEM_MESSAGE {
        Message: sysmsg::format(name, values),
    }
    .encode()
}

impl GroupDuel {
    fn places(&self) -> impl Iterator<Item = (Place, &Slot)> {
        self.teams.iter().enumerate().flat_map(|(team, slots)| {
            let slots = slots.iter().enumerate();
            slots.map(move |(slot, one)| ((team, slot), one))
        })
    }

    fn players(&self) -> impl Iterator<Item = i32> {
        self.places().filter_map(|(_, slot)| slot.player)
    }

    fn team(&self, team: usize) -> impl Iterator<Item = i32> {
        self.teams[team].iter().filter_map(|slot| slot.player)
    }

    fn place(&self, player: i32) -> Option<Place> {
        let mut places = self.places();
        let found = places.find(|(_, slot)| slot.player == Some(player));
        found.map(|(place, _)| place)
    }

    fn slot(&mut self, (team, slot): Place) -> Option<&mut Slot> {
        self.teams.get_mut(team)?.get_mut(slot)
    }

    /// The first free slot of the smaller team.
    fn free(&self) -> Option<Place> {
        let first = usize::from(self.team(1).count() < self.team(0).count());
        [first, 1 - first].into_iter().find_map(|team| {
            let mut slots = self.teams[team].iter();
            let slot = slots.position(|slot| slot.player.is_none() && !slot.closed)?;
            Some((team, slot))
        })
    }

    fn fights(&self) -> bool {
        matches!(self.stage, Stage::Fighting(_))
    }

    /// Whether the other team of each has reached the goal, or is gone.
    fn decided(&self) -> [bool; 2] {
        [0, 1].map(|team| {
            let rivals = 1 - team;
            let reached = self.goal > 0 && self.out[rivals] >= self.goal;
            reached || self.team(rivals).next().is_none()
        })
    }
}

impl Online {
    pub(crate) fn in_group_duel(&self, player: i32) -> bool {
        self.group_duels.of.contains_key(&player)
    }

    fn group_duel(&self, player: i32) -> Option<&GroupDuel> {
        let duels = &self.group_duels;
        duels.all.get(duels.of.get(&player)?)
    }

    /// The duel the player is in while it counts down or fights.
    fn started_group_duel(&self, player: i32) -> Option<&GroupDuel> {
        self.group_duel(player)
            .filter(|duel| duel.stage != Stage::Gathering)
    }

    /// Whether the player cannot leave its party, travel or join anything else.
    pub(crate) fn bound_by_group_duel(&self, player: i32) -> bool {
        self.started_group_duel(player).is_some()
    }

    /// Whether the player is in the fight of two groups.
    pub(crate) fn fights_in_group(&self, player: i32) -> bool {
        self.group_duel(player).is_some_and(GroupDuel::fights)
    }

    /// The team of a player whose duel has started, itself among them.
    pub(crate) fn duel_team(&self, player: i32) -> Option<Vec<i32>> {
        let duel = self.started_group_duel(player)?;
        Some(duel.team(duel.place(player)?.0).collect())
    }

    /// The other team of the player's fight, as far as it is in the same place.
    pub(crate) fn group_rivals(&self, player: i32) -> Vec<&Player> {
        let fight = self.group_duel(player).filter(|duel| duel.fights());
        let Some((duel, own)) = fight.zip(self.players.get(&player)) else {
            return Vec::new();
        };
        let Some((team, _)) = duel.place(player) else {
            return Vec::new();
        };
        // Who has gone somewhere else is out with the next tick.
        duel.team(1 - team)
            .filter_map(|id| self.players.get(&id))
            .filter(|rival| self.same_space(own, rival))
            .collect()
    }

    /// Whether the two fight for different teams.
    pub(crate) fn are_group_rivals(&self, player: i32, other: i32) -> bool {
        let fight = self.group_duel(player).filter(|duel| duel.fights());
        fight.is_some_and(|duel| {
            let teams = duel.place(player).zip(duel.place(other));
            teams.is_some_and(|((own, _), (its, _))| own != its)
        })
    }

    /// Whether `helper` may heal, strengthen or shelter `other`. Nobody helps a rival, and
    /// nobody from outside helps those who fight in groups.
    pub(crate) fn may_help(&self, helper: i32, other: i32) -> bool {
        if helper == other {
            return true;
        }
        if self.are_rivals(helper, other) {
            return false;
        }
        !self.fights_in_group(other)
            || self
                .duel_team(other)
                .is_some_and(|team| team.contains(&helper))
    }

    fn tell_all(&self, players: impl IntoIterator<Item = i32>, frame: &[u8]) {
        for player in players {
            self.tell(player, frame);
        }
    }

    /// Why `player` cannot be in a duel between groups now.
    fn group_duel_bar(&self, player: i32, party: bool, bars: [Refusal; 3]) -> Option<Refusal> {
        let [dueling, teamed, grouped] = bars;
        if self.in_group_duel(player) {
            return Some(teamed);
        }
        if self
            .players
            .get(&player)
            .is_none_or(|one| one.duel.is_some())
            || self.has_duel_request(player)
        {
            return Some(dueling);
        }
        let field = &self.battlegrounds;
        if field.plays(player) || !field.waits_for(player).is_empty() {
            return Some("SMT_GROUP_DUEL_CANT_MAKE_IS_BATTLEFIELD_TEAM");
        }
        party.then_some(grouped)
    }

    /// Opens a duel with `player` as its master. `party` tells whether it is in one.
    pub(crate) fn create_group_duel(
        &mut self,
        player: i32,
        party: bool,
        (message, goal, open): (&str, i32, bool),
    ) -> io::Result<Option<Refusal>> {
        let bars = [
            "SMT_GROUP_DUEL_CANT_MAKE_IS_DUEL",
            "SMT_GROUP_DUEL_CANT_MAKE_IS_TEAM",
            "SMT_GROUP_DUEL_CANT_MAKE_IS_PARTY",
        ];
        if let Some(refusal) = self.group_duel_bar(player, party, bars) {
            return Ok(Some(refusal));
        }
        let mut duel = GroupDuel {
            message: String::new(),
            goal: 0,
            open,
            master: player,
            teams: Default::default(),
            out: [0; 2],
            stage: Stage::Gathering,
            alerted: false,
            told: None,
            hp: HashMap::new(),
            debuffs: HashMap::new(),
            began: Default::default(),
            fallen: Vec::new(),
        };
        duel.set(message, goal, open);
        duel.teams[0][0].player = Some(player);
        let duels = &mut self.group_duels;
        duels.next_id += 1;
        let id = duels.next_id;
        duels.all.insert(id, duel);
        duels.of.insert(player, id);
        self.show_group_duel(id)?;
        self.tell_group_duel_message(player)?;
        Ok(None)
    }

    /// The master changes what was agreed.
    pub(crate) fn set_group_duel(
        &mut self,
        player: i32,
        (message, goal, open): (&str, i32, bool),
    ) -> io::Result<()> {
        let Some(id) = self.gathering_of_master(player) else {
            return Ok(());
        };
        let duel = self.group_duels.all.get_mut(&id).unwrap();
        let before = duel.goal;
        duel.set(message, goal, open);
        if duel.goal != before {
            // Nobody is ready for what it has not seen.
            for slot in duel.teams.iter_mut().flatten() {
                slot.ready = false;
            }
            let (goal, players): (_, Vec<_>) = (duel.goal, duel.players().collect());
            let changed = match goal {
                0 => text("SMT_GROUP_DUEL_CHANGE_GROUP_SETTING_ALL", &[])?,
                _ => text(
                    "SMT_GROUP_DUEL_CHANGE_GROUP_SETTING",
                    &[("Point", &goal.to_string())],
                )?,
            };
            self.tell_all(players, &changed);
        }
        self.show_group_duel(id)?;
        self.tell_group_duel_message(player)
    }

    /// The setting window shows the advertisement of its master.
    fn tell_group_duel_message(&self, player: i32) -> io::Result<()> {
        if let Some(duel) = self.group_duel(player) {
            let message = S_RESULT_GROUP_DUEL_MSG {
                Message: duel.message.clone(),
            };
            self.tell(player, &message.encode()?);
        }
        Ok(())
    }

    /// The duel that `player` is the master of, before it starts.
    fn gathering_of_master(&self, player: i32) -> Option<i32> {
        let id = *self.group_duels.of.get(&player)?;
        let duel = self.group_duels.all.get(&id)?;
        (duel.master == player && duel.stage == Stage::Gathering).then_some(id)
    }

    /// The master asks `recipient`. `party` tells whether that one is in a party.
    pub(crate) fn invite_to_group_duel(
        &mut self,
        sender: i32,
        recipient: i32,
        party: bool,
        now: Instant,
    ) -> io::Result<Option<Refusal>> {
        let Some(id) = self
            .gathering_of_master(sender)
            .filter(|_| sender != recipient)
        else {
            return Ok(None);
        };
        let bars = [
            "SMT_GROUP_DUEL_CANT_INVITE_IS_DUEL",
            "SMT_GROUP_DUEL_CANT_INVITE_IS_TEAM",
            "SMT_GROUP_DUEL_CANT_INVITE_IS_PARTY",
        ];
        if let Some(refusal) = self.group_duel_bar(recipient, party, bars) {
            return Ok(Some(refusal));
        }
        if self.players[&recipient].hp <= 0 {
            return Ok(Some("SMT_GROUP_DUEL_CANT_INVITE_IS_DEATH"));
        }
        if self.group_duels.all[&id].free().is_none() {
            return Ok(Some("SMT_GROUP_DUEL_CANT_INVITE_IS_FULL"));
        }
        self.expire_group_duel_invitations(now)?;
        let mut open = self.group_duels.invitations.values();
        if open.any(|one| one.recipient == recipient) || self.is_trading(recipient) {
            return Ok(Some("SMT_CANNOT_CONTINUE_CONTRACT"));
        }
        let contract = self.next_contract();
        let frame = S_REQUEST_CONTRACT {
            SenderName: self.players[&sender].name.clone(),
            RecipientName: self.players[&recipient].name.clone(),
            SenderId: game_id(sender),
            RecipientId: game_id(recipient),
            Type: CONTRACT,
            Id: contract,
            ServerId: 2800,
            Time: INVITATION.as_millis() as i32,
            ..Default::default()
        }
        .encode()?;
        let invitation = Invitation {
            duel: id,
            sender,
            recipient,
            expires: now + INVITATION,
        };
        self.group_duels.invitations.insert(contract, invitation);
        self.tell_all([sender, recipient], &frame);
        Ok(None)
    }

    /// The answer to invitation `contract`. `party` tells whether `player` is in one by now.
    pub(crate) fn answer_group_duel(
        &mut self,
        player: i32,
        contract: i32,
        accept: bool,
        party: bool,
        now: Instant,
    ) -> io::Result<Option<Refusal>> {
        let open = self.group_duels.invitations.get(&contract);
        if open.is_none_or(|one| one.recipient != player || one.expires <= now) {
            return Ok(None);
        }
        let Some(invitation) = self.group_duels.invitations.remove(&contract) else {
            return Ok(None);
        };
        let (sender, recipient) = (game_id(invitation.sender), game_id(player));
        let answer = if accept {
            S_ACCEPT_CONTRACT {
                SenderId: sender,
                RecipientId: recipient,
                Type: CONTRACT,
                Id: contract,
            }
            .encode()?
        } else {
            S_REJECT_CONTRACT {
                SenderId: sender,
                RecipientId: recipient,
                Type: CONTRACT,
                Id: contract,
            }
            .encode()?
        };
        self.tell_all([invitation.sender, player], &answer);
        if accept {
            return self.enter_group_duel(invitation.duel, player, party, true);
        }
        let name = self.players.get(&player).map(|one| one.name.clone());
        let declined = text(
            "SMT_GROUP_DUEL_CANT_INVITE_REJECT_OPPONENT",
            &[("UserName", &name.unwrap_or_default())],
        )?;
        self.tell(invitation.sender, &declined);
        Ok(None)
    }

    /// `player` joins the duel in which `other` is.
    pub(crate) fn join_group_duel(
        &mut self,
        player: i32,
        other: i32,
        party: bool,
    ) -> io::Result<Option<Refusal>> {
        let Some(&id) = self.group_duels.of.get(&other) else {
            return Ok(None);
        };
        self.enter_group_duel(id, player, party, false)
    }

    fn enter_group_duel(
        &mut self,
        id: i32,
        player: i32,
        party: bool,
        invited: bool,
    ) -> io::Result<Option<Refusal>> {
        let bars = [
            "SMT_GROUP_DUEL_CANT_JOIN_IS_DUEL",
            "SMT_GROUP_DUEL_CANT_JOIN_IS_TEAM",
            "SMT_GROUP_DUEL_CANT_JOIN_IS_PARTY",
        ];
        if let Some(refusal) = self.group_duel_bar(player, party, bars) {
            return Ok(Some(refusal));
        }
        let duel = self.group_duels.all.get(&id);
        let Some(duel) = duel.filter(|duel| duel.stage == Stage::Gathering) else {
            return Ok(None);
        };
        if !duel.open && !invited {
            return Ok(Some("SMT_GROUP_DUEL_CANT_JOIN_IS_NOT_PERMIT"));
        }
        if self.players[&player].hp <= 0 || !self.near(duel.master, player) {
            return Ok(Some("SMT_GROUP_DUEL_CANT_START_IS_DISTANCE"));
        }
        let Some((team, slot)) = duel.free() else {
            return Ok(Some("SMT_GROUP_DUEL_CANT_JOIN_IS_FULL"));
        };
        let others: Vec<_> = duel.players().collect();
        let joined = text(
            "SMT_GROUP_DUEL_JOIN_USER",
            &[("UserName", &self.players[&player].name)],
        )?;
        self.tell_all(others, &joined);
        let duel = self.group_duels.all.get_mut(&id).unwrap();
        duel.teams[team][slot].player = Some(player);
        self.group_duels.of.insert(player, id);
        self.show_group_duel(id)?;
        Ok(None)
    }

    /// Whether `player` is in the same place as `master` and near enough.
    fn near(&self, master: i32, player: i32) -> bool {
        let (Some(a), Some(b)) = (self.players.get(&master), self.players.get(&player)) else {
            return false;
        };
        let away = (a.x - b.x).hypot(a.y - b.y).hypot(a.z - b.z);
        self.same_space(a, b) && away <= RANGE
    }

    /// The master opens or closes a slot nobody stands in.
    pub(crate) fn open_group_duel_slot(
        &mut self,
        player: i32,
        place: Place,
        open: bool,
    ) -> io::Result<()> {
        let Some(id) = self.gathering_of_master(player) else {
            return Ok(());
        };
        let duel = self.group_duels.all.get_mut(&id).unwrap();
        match duel.slot(place) {
            Some(slot) if slot.player.is_none() => slot.closed = !open,
            _ => return Ok(()),
        }
        self.show_group_duel(id)
    }

    /// Somebody changes its place, or the master that of others. Two who stand there swap.
    pub(crate) fn move_in_group_duel(
        &mut self,
        player: i32,
        from: Place,
        to: Place,
    ) -> io::Result<()> {
        let Some(&id) = self.group_duels.of.get(&player) else {
            return Ok(());
        };
        let duel = self.group_duels.all.get_mut(&id).unwrap();
        if duel.stage != Stage::Gathering {
            return Ok(());
        }
        let standing = |(team, slot): Place| duel.teams.get(team)?.get(slot).copied();
        let (Some(one), Some(other)) = (standing(from), standing(to)) else {
            return Ok(());
        };
        let master = duel.master == player;
        let allowed = master || (one.player == Some(player) && other.player.is_none());
        if !allowed || one.player.is_none() || other.closed || from == to {
            return Ok(());
        }
        *duel.slot(from).unwrap() = other;
        *duel.slot(to).unwrap() = one;
        self.show_group_duel(id)
    }

    /// The master sends somebody out before the start.
    pub(crate) fn ban_from_group_duel(&mut self, player: i32, place: Place) -> io::Result<()> {
        let Some(id) = self.gathering_of_master(player) else {
            return Ok(());
        };
        let slot = self.group_duels.all.get_mut(&id).unwrap().slot(place);
        let banned = slot.and_then(|slot| slot.player);
        if let Some(banned) = banned.filter(|&banned| banned != player) {
            self.tell(banned, &text("SMT_GROUP_DUEL_OUT_USER", &[])?);
            self.drop_from_group_duel(banned, Exit::Gone)?;
        }
        Ok(())
    }

    /// Somebody is ready or not. The word of the master starts the countdown, and the teams
    /// that now belong together are returned.
    pub(crate) fn ready_for_group_duel(
        &mut self,
        player: i32,
        ready: bool,
        now: Instant,
    ) -> io::Result<Option<[Vec<i32>; 2]>> {
        let Some(&id) = self.group_duels.of.get(&player) else {
            return Ok(None);
        };
        let duel = self.group_duels.all.get_mut(&id).unwrap();
        if duel.stage != Stage::Gathering {
            return Ok(None);
        }
        let master = duel.master;
        if player != master {
            let place = duel.place(player).unwrap();
            duel.teams[place.0][place.1].ready = ready;
            let all = |slot: &Slot| slot.ready || slot.player.is_none_or(|one| one == master);
            let everybody = duel.teams.iter().flatten().all(all);
            self.show_group_duel(id)?;
            if everybody {
                self.tell(master, &text("SMT_GROUP_DUEL_READY_ALL", &[])?);
            }
            return Ok(None);
        }
        if let Some(refusal) = self.group_duel_start_bar(id) {
            self.tell(player, &text(refusal, &[])?);
            return Ok(None);
        }
        let duel = self.group_duels.all.get_mut(&id).unwrap();
        duel.stage = Stage::Counting(now + COUNTDOWN);
        let teams = [0, 1].map(|team| duel.team(team).collect::<Vec<_>>());
        let everybody: Vec<_> = duel.players().collect();
        let asked = self.group_duels.invitations.iter();
        let asked: Vec<_> = asked
            .filter(|(_, one)| one.duel == id)
            .map(|(&contract, _)| contract)
            .collect();
        for contract in asked {
            self.close_group_duel_invitation(contract)?;
        }
        let count = S_COUNTDOWN_GROUP_DUEL {
            Starts: true,
            Seconds: COUNTDOWN.as_secs() as i32,
        };
        self.tell_all(everybody, &count.encode()?);
        self.show_group_duel(id)?;
        Ok(Some(teams))
    }

    /// Why the duel cannot start.
    fn group_duel_start_bar(&self, id: i32) -> Option<Refusal> {
        let duel = &self.group_duels.all[&id];
        let ready = |slot: &Slot| {
            let waits = |one| one != duel.master && !slot.ready;
            !slot.player.is_some_and(waits)
        };
        let sizes = [0, 1].map(|team| duel.team(team).count() as i32);
        if sizes.contains(&0) || !duel.teams.iter().flatten().all(ready) {
            return Some("SMT_GROUP_DUEL_CANT_START_NO_READY");
        }
        if sizes.iter().any(|&size| size < duel.goal) {
            return Some("SMT_GROUP_DUEL_CANT_START_IS_OVER_POINT");
        }
        if !duel.players().all(|one| self.near(duel.master, one)) {
            return Some("SMT_GROUP_DUEL_CANT_START_IS_DISTANCE");
        }
        let alive = |one| self.players.get(&one).is_some_and(|one| one.hp > 0);
        (!duel.players().all(alive)).then_some("SMT_GROUP_DUEL_CANNOT_START_IS_DEATH")
    }

    /// `player` leaves the duel by itself. Who has said that it is ready cannot before the start.
    pub(crate) fn leave_group_duel(&mut self, player: i32) -> io::Result<()> {
        let Some(duel) = self.group_duel(player) else {
            return Ok(());
        };
        let gathers = duel.stage == Stage::Gathering;
        let ready = duel.teams.iter().flatten();
        let ready = ready.filter(|slot| slot.player == Some(player));
        if gathers && ready.into_iter().any(|slot| slot.ready) {
            let refusal = text("SMT_GROUP_DUEL_CANNOT_EXIT_IS_READY", &[])?;
            self.tell(player, &refusal);
            return Ok(());
        }
        let word = if gathers {
            "SMT_GROUP_DUEL_LEAVE_ME"
        } else {
            "SMT_GROUP_DUEL_GIVE_UP"
        };
        self.tell(player, &text(word, &[])?);
        self.drop_from_group_duel(player, Exit::Asked)
    }

    /// `player` leaves this place or the game: its invitations close and it is out.
    pub(crate) fn depart_from_group_duel(&mut self, player: i32) -> io::Result<()> {
        let invitations = self.group_duels.invitations.iter();
        let own: Vec<_> = invitations
            .filter(|(_, one)| one.sender == player || one.recipient == player)
            .map(|(&contract, _)| contract)
            .collect();
        for contract in own {
            self.close_group_duel_invitation(contract)?;
        }
        self.group_duels.records.remove(&player);
        self.drop_from_group_duel(player, Exit::Gone)
    }

    /// Takes `player` out of its duel, whatever the reason, and ends the duel if that decides
    /// it.
    pub(crate) fn drop_from_group_duel(&mut self, player: i32, exit: Exit) -> io::Result<()> {
        let Some(id) = self.group_duels.of.remove(&player) else {
            return Ok(());
        };
        let Some(duel) = self.group_duels.all.get_mut(&id) else {
            return Ok(());
        };
        let Some((team, slot)) = duel.place(player) else {
            return Ok(());
        };
        duel.teams[team][slot] = Slot::default();
        let (fought, stage) = (duel.fights(), duel.stage);
        if stage != Stage::Gathering {
            duel.out[team] += 1;
            if exit != Exit::Gone {
                duel.fallen.push((player, team));
            }
        }
        let left: Vec<_> = duel.players().collect();
        let (allies, rivals): (Vec<_>, Vec<_>) =
            (duel.team(team).collect(), duel.team(1 - team).collect());
        let debuffs = duel.debuffs.remove(&player).unwrap_or_default();
        if duel.master == player && stage == Stage::Gathering {
            // Whoever stands first goes on with it.
            duel.master = left.first().copied().unwrap_or(0);
            let master = duel.master;
            if let Some(place) = duel.place(master) {
                duel.teams[place.0][place.1].ready = false;
            }
        }
        if fought {
            self.part_group_duelists(player, &allies, &rivals, debuffs)?;
        }
        if let Some(one) = self.players.get(&player) {
            let who = [("UserName", one.name.as_str())];
            self.tell_all(
                left.iter().copied(),
                &text("SMT_GROUP_DUEL_LEAVE_USER", &who)?,
            );
        }
        if stage != Stage::Gathering {
            self.group_duels.disbanded.push(player);
            tracing::debug!(player, ?exit, "Out of a duel between groups");
        }
        self.tell(player, &S_GROUP_DUEL_FIN {}.encode()?);
        if left.is_empty() {
            self.group_duels.all.remove(&id);
            return Ok(());
        }
        self.show_group_duel(id)?;
        let duel = &self.group_duels.all[&id];
        if stage != Stage::Gathering && duel.decided().contains(&true) {
            let won = duel.decided();
            return self.finish_group_duel(id, won);
        }
        Ok(())
    }

    /// `player` and its former `rivals` are neutral to each other again.
    fn part_group_duelists(
        &mut self,
        player: i32,
        allies: &[i32],
        rivals: &[i32],
        debuffs: BTreeSet<u32>,
    ) -> io::Result<()> {
        for &rival in rivals {
            self.part_rivals(player, rival)?;
            self.part_rivals(rival, player)?;
        }
        for &ally in allies {
            let relation = |target| S_CHANGE_RELATION {
                Target: game_id(target),
                Relation: RELATION_NEUTRAL,
            };
            self.tell(player, &relation(ally).encode()?);
            self.tell(ally, &relation(player).encode()?);
        }
        if let Some(one) = self.players.get(&player) {
            let _ = one.work_mailbox.try_send(WorkEvent::DuelEnded);
            for debuff in debuffs {
                let _ = one.work_mailbox.try_send(WorkEvent::EndAbnormality(debuff));
            }
        }
        Ok(())
    }

    fn part_rivals(&self, viewer: i32, other: i32) -> io::Result<()> {
        let hide = S_HIDE_HP {
            GameId: game_id(other),
        };
        self.tell(viewer, &hide.encode()?);
        let neutral = S_CHANGE_RELATION {
            Target: game_id(other),
            Relation: self.relation_at_rest(viewer, other, RELATION_NEUTRAL),
        };
        self.tell(viewer, &neutral.encode()?);
        Ok(())
    }

    /// A blow took all HP of `player`, who keeps one. `true` when that was in a duel.
    pub(crate) fn beaten_in_duel(&mut self, player: i32) -> io::Result<()> {
        if self.fights_in_group(player) {
            self.drop_from_group_duel(player, Exit::Beaten)
        } else {
            self.lose_duel(player)
        }
    }

    /// Remembers a debuff that a rival put on `player`.
    pub(crate) fn note_group_duel_debuff(&mut self, player: i32, abnormality: u32) {
        let duels = &mut self.group_duels;
        let duel = duels.of.get(&player).and_then(|id| duels.all.get_mut(id));
        if let Some(duel) = duel.filter(|duel| duel.fights()) {
            duel.debuffs.entry(player).or_default().insert(abnormality);
        }
    }

    fn remember_group_duel(&mut self, players: &[i32], id: i32, team: usize, won: [bool; 2]) {
        let duel = &self.group_duels.all[&id];
        let record = Record {
            began: duel.began.clone(),
            goal: duel.goal,
            team,
            won,
        };
        for &player in players {
            self.group_duels.records.insert(player, record.clone());
        }
    }

    /// The fight is over; both teams have `won` in a draw.
    fn finish_group_duel(&mut self, id: i32, won: [bool; 2]) -> io::Result<()> {
        let duel = &self.group_duels.all[&id];
        let teams = [0, 1].map(|team| duel.team(team).collect::<Vec<_>>());
        let fallen = duel.fallen.clone();
        for team in [0, 1] {
            self.remember_group_duel(&teams[team], id, team, won);
        }
        for (player, team) in fallen {
            if self.players.contains_key(&player) {
                self.remember_group_duel(&[player], id, team, won);
            }
        }
        let duel = self.group_duels.all.remove(&id).unwrap();
        let everybody: Vec<_> = duel.players().collect();
        self.tell_all(
            everybody.iter().copied(),
            &text("SMT_GROUP_DUEL_DUEL_FINISH", &[])?,
        );
        for (team, players) in teams.iter().enumerate() {
            let word = match (won[team], won[1 - team]) {
                (true, true) => "SMT_GROUP_DUEL_DRAW",
                (true, false) => "SMT_GROUP_DUEL_WIN",
                _ => "SMT_GROUP_DUEL_LOSE",
            };
            self.tell_all(players.iter().copied(), &text(word, &[])?);
        }
        let mut debuffs = duel.debuffs;
        for (team, players) in teams.iter().enumerate() {
            for (at, &player) in players.iter().enumerate() {
                self.group_duels.of.remove(&player);
                if matches!(duel.stage, Stage::Fighting(_)) {
                    // Each pair parts once.
                    let rivals = if team == 0 { &teams[1][..] } else { &[] };
                    let own = debuffs.remove(&player).unwrap_or_default();
                    self.part_group_duelists(player, &players[at + 1..], rivals, own)?;
                }
            }
        }
        self.tell_all(everybody.iter().copied(), &S_GROUP_DUEL_FIN {}.encode()?);
        self.group_duels.disbanded.extend(everybody);
        Ok(())
    }

    /// Players whose party was a team of a duel that is over for them.
    pub(crate) fn take_disbanded_duelists(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.group_duels.disbanded)
    }

    /// Starts, times and ends the duels between groups.
    pub(crate) fn tick_group_duels(&mut self, now: Instant) -> io::Result<()> {
        if self.group_duels.all.is_empty() && self.group_duels.invitations.is_empty() {
            return Ok(());
        }
        self.expire_group_duel_invitations(now)?;
        let ids: Vec<_> = self.group_duels.all.keys().copied().collect();
        for id in ids {
            let duel = &self.group_duels.all[&id];
            let (stage, master) = (duel.stage, duel.master);
            match stage {
                Stage::Gathering => {}
                Stage::Counting(until) if now >= until => self.begin_group_duel(id, now)?,
                Stage::Counting(_) => {}
                Stage::Fighting(since) => {
                    // Whoever died of something else, or is somewhere else, is out.
                    let anchor = duel.players().find_map(|one| self.players.get(&one));
                    let out = |one: &i32| {
                        let player = self.players.get(one);
                        player.is_none_or(|player| {
                            player.hp <= 0
                                || anchor.is_some_and(|anchor| !self.same_space(anchor, player))
                        })
                    };
                    let out: Vec<_> = duel.players().filter(out).collect();
                    for player in out {
                        self.drop_from_group_duel(player, Exit::Beaten)?;
                    }
                    self.time_group_duel(id, since, now)?;
                }
            }
            tracing::trace!(id, master, "Duel between groups");
        }
        Ok(())
    }

    /// The countdown is over. If somebody has died meanwhile, the duel gathers again.
    fn begin_group_duel(&mut self, id: i32, now: Instant) -> io::Result<()> {
        let duel = &self.group_duels.all[&id];
        let teams = [0, 1].map(|team| duel.team(team).collect::<Vec<_>>());
        let everybody: Vec<_> = duel.players().collect();
        let alive = |one: &i32| self.players.get(one).is_some_and(|one| one.hp > 0);
        if !everybody.iter().all(alive) {
            let reset = text("SMT_GROUP_DUEL_CANT_START_BECAUSE_DEAD", &[])?;
            self.tell_all(everybody.iter().copied(), &reset);
            self.group_duels.disbanded.extend(everybody);
            let duel = self.group_duels.all.get_mut(&id).unwrap();
            (duel.stage, duel.out) = (Stage::Gathering, [0; 2]);
            duel.fallen.clear();
            for slot in duel.teams.iter_mut().flatten() {
                slot.ready = false;
            }
            return self.show_group_duel(id);
        }
        let began = [0, 1].map(|team| {
            let players = teams[team].iter().filter_map(|one| self.players.get(one));
            let known = players.map(|one| (one.name.clone(), one.level, one.class));
            known.collect::<Vec<_>>()
        });
        for (team, players) in teams.iter().enumerate() {
            for &player in players {
                for &rival in &teams[1 - team] {
                    let hostile = S_CHANGE_RELATION {
                        Target: game_id(rival),
                        Relation: RELATION_DUEL,
                    };
                    self.tell(player, &hostile.encode()?);
                }
                for &ally in players.iter().filter(|&&ally| ally != player) {
                    let friendly = S_CHANGE_RELATION {
                        Target: game_id(ally),
                        Relation: RELATION_PARTY,
                    };
                    self.tell(player, &friendly.encode()?);
                }
            }
        }
        let duel = self.group_duels.all.get_mut(&id).unwrap();
        (duel.stage, duel.began) = (Stage::Fighting(now), began);
        self.show_group_duel(id)?;
        self.show_rival_hp(id, now)
    }

    fn time_group_duel(&mut self, id: i32, since: Instant, now: Instant) -> io::Result<()> {
        let Some(duel) = self.group_duels.all.get_mut(&id) else {
            return Ok(());
        };
        let age = now.saturating_duration_since(since);
        if age >= LIMIT {
            // The team that has lost fewer wins.
            let [a, b] = duel.out;
            return self.finish_group_duel(id, [a <= b, b <= a]);
        }
        if !duel.alerted && age >= LIMIT - ALERT {
            duel.alerted = true;
            let everybody: Vec<_> = duel.players().collect();
            let count = S_COUNTDOWN_GROUP_DUEL {
                Starts: false,
                Seconds: ALERT.as_secs() as i32,
            };
            self.tell_all(everybody, &count.encode()?);
        }
        self.show_rival_hp(id, now)
    }

    /// Tells each team the HP of the other where they have changed.
    fn show_rival_hp(&mut self, id: i32, now: Instant) -> io::Result<()> {
        let duel = &self.group_duels.all[&id];
        if duel.told.is_some_and(|told| now < told + HP_BEAT) {
            return Ok(());
        }
        let mut changed = Vec::new();
        for (team, player) in [0, 1]
            .into_iter()
            .flat_map(|team| duel.team(team).map(move |player| (team, player)))
        {
            let Some(one) = self.players.get(&player) else {
                continue;
            };
            if duel.hp.get(&player) == Some(&one.hp) {
                continue;
            }
            let show = S_SHOW_HP {
                GameId: one.game_id(),
                CurHp: one.hp,
                MaxHp: one.max_hp,
                Enemy: true,
                ..Default::default()
            };
            self.tell_all(duel.team(1 - team), &show.encode()?);
            changed.push((player, one.hp));
        }
        let duel = self.group_duels.all.get_mut(&id).unwrap();
        duel.told = Some(now);
        duel.hp.extend(changed);
        Ok(())
    }

    fn expire_group_duel_invitations(&mut self, now: Instant) -> io::Result<()> {
        let open = self.group_duels.invitations.iter();
        let late: Vec<_> = open
            .filter(|(_, one)| one.expires <= now)
            .map(|(&contract, _)| contract)
            .collect();
        for contract in late {
            self.close_group_duel_invitation(contract)?;
        }
        Ok(())
    }

    /// One of the two takes invitation `contract` back.
    pub(crate) fn cancel_group_duel_invitation(
        &mut self,
        player: i32,
        contract: i32,
    ) -> io::Result<()> {
        let open = self.group_duels.invitations.get(&contract);
        if open.is_some_and(|one| one.sender == player || one.recipient == player) {
            self.close_group_duel_invitation(contract)?;
        }
        Ok(())
    }

    fn close_group_duel_invitation(&mut self, contract: i32) -> io::Result<()> {
        let Some(one) = self.group_duels.invitations.remove(&contract) else {
            return Ok(());
        };
        let closed = S_CANCEL_CONTRACT {
            SenderId: game_id(one.sender),
            RecipientId: game_id(one.recipient),
            Type: CONTRACT,
            Id: contract,
        };
        self.tell_all([one.sender, one.recipient], &closed.encode()?);
        Ok(())
    }

    /// Shows the duel to everybody in it, each from its own place.
    fn show_group_duel(&self, id: i32) -> io::Result<()> {
        let Some(duel) = self.group_duels.all.get(&id) else {
            return Ok(());
        };
        let [first, second] = [0, 1].map(|team| {
            let slots = duel.teams[team].iter().map(|slot| {
                let player = slot.player.and_then(|one| self.players.get(&one));
                GroupDuelSlot {
                    Name: player.map(|one| one.name.clone()).unwrap_or_default(),
                    Empty: player.is_none(),
                    Ready: slot.ready,
                    GameId: player.map_or(u64::MAX, Player::game_id),
                    Level: player.map_or(-1, |one| one.level),
                    Class: player.map_or(-1, |one| one.class),
                    Open: !slot.closed,
                    ..Default::default()
                }
            });
            slots.collect::<Vec<_>>()
        });
        let master = duel.place(duel.master);
        let (master_team, master_slot) = master.map_or((0, -1), |(team, slot)| (team, slot as i32));
        for (place, slot) in duel.places() {
            let Some(player) = slot.player else {
                continue;
            };
            let window = S_GROUP_DUEL_INIT {
                First: first.clone(),
                Second: second.clone(),
                Message: duel.message.clone(),
                Goal: duel.goal,
                AnybodyMayJoin: duel.open,
                LimitSeconds: LIMIT.as_secs() as i32,
                OwnTeam: place.0 as u8,
                OwnSlot: place.1 as i32,
                MasterTeam: master_team as u8,
                MasterSlot: master_slot,
                Started: duel.stage != Stage::Gathering,
                ..Default::default()
            };
            self.tell(player, &window.encode()?);
        }
        Ok(())
    }

    /// What the window shows a player who is in no duel: how its last one ended.
    pub(crate) fn show_group_duel_record(&self, player: i32) -> io::Result<()> {
        if let Some(&id) = self.group_duels.of.get(&player) {
            return self.show_group_duel(id);
        }
        let Some(record) = self.group_duels.records.get(&player) else {
            return Ok(());
        };
        let [first, second] = [0, 1].map(|team: usize| {
            let known = record.began[team].iter().map(Some);
            let slots = known.chain(std::iter::repeat(None)).take(SLOTS);
            let slots = slots.map(|one| match one {
                Some((name, level, class)) => GroupDuelRecordSlot {
                    Name: name.clone(),
                    Empty: false,
                    Level: *level,
                    Class: *class,
                },
                None => GroupDuelRecordSlot {
                    Empty: true,
                    ..Default::default()
                },
            });
            slots.collect::<Vec<_>>()
        });
        let window = S_GROUP_DUEL_RECORD {
            First: first,
            Second: second,
            Goal: record.goal,
            LimitSeconds: LIMIT.as_secs() as i32,
            OwnTeam: record.team as u8,
            OwnSlot: 0,
            Finished: true,
            FirstWon: record.won[0],
            SecondWon: record.won[1],
            ..Default::default()
        };
        self.tell(player, &window.encode()?);
        Ok(())
    }
}

impl GroupDuel {
    fn set(&mut self, message: &str, goal: i32, open: bool) {
        self.message = message.chars().take(LONGEST_MESSAGE).collect();
        self.goal = goal.clamp(0, SLOTS as i32);
        self.open = open;
    }
}
