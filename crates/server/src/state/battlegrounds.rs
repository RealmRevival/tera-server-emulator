// SPDX-License-Identifier: AGPL-3.0-only
//! Battlegrounds: who waits for one, and the matches. A match is a copy of its continent with two
//! teams. It lives in the online registry, as duels and trades do: a player in a match carries
//! its [`Side`], which says whom it can hurt. The match itself looks once a second who still
//! stands ([`Online::tick_battlegrounds`]), and whoever leaves its continent leaves the match.

mod monsters;
pub mod queue;
mod sites;

use std::{
    collections::{BTreeMap, HashMap},
    io,
    time::Duration,
};

use tera_assets::{Battleground, MatchResult, TeamEntry};
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    npcs::WorldSpace,
    online::{Online, Player, WorkEvent, game_id},
    party::{CopyId, Directory},
    social::system_message,
};
pub use monsters::Arrival;
use monsters::Expected;
use queue::{Patience, Unit};
use sites::Hold;

/// `MatchRequest@Type` of battlegrounds.
pub const BATTLEGROUND: i32 = 1;
/// `S_CHANGE_RELATION` and `S_SPAWN_USER` value of somebody from the other team.
pub const RELATION_RIVAL: i32 = 8;
/// Whoever is in while the other team is not hears after this time that the match will close.
const WARN_OF_ABSENCE: Duration = Duration::from_secs(60);
/// And then it does.
const ABSENCE: Duration = Duration::from_secs(120);
/// From giving up until the player is out.
const GIVE_UP: Duration = Duration::from_secs(4);
/// The time left at which the teams hear when the battle begins, in seconds.
const COUNTDOWN: [u64; 8] = [60, 30, 10, 5, 4, 3, 2, 1];
/// Kills that follow each other so soon are announced together.
const STREAK: Duration = Duration::from_secs(10);
/// Whoever has hurt a player so shortly before its death has helped (an emulator choice).
const ASSIST: Duration = Duration::from_secs(10);
/// The scoreboard goes out every so many seconds, besides after each change.
const BOARD_EVERY: u64 = 5;
/// An idle player is warned so long before it has to go.
const IDLE_WARNING: Duration = Duration::from_secs(60);
/// So long a party that a match has parted waits for members who are still on their way.
const REUNION: Duration = Duration::from_secs(60);
/// The winner of a round or a match that nobody has won.
const DRAW: i32 = 3;

/// The team a player fights for in a match.
#[derive(Clone, Debug)]
pub struct Side {
    pub copy: CopyId,
    /// 1 or 2.
    pub team: i32,
    /// The rivals who have hurt it in this round, the last one at the end.
    hurt_by: Vec<(i32, Instant)>,
}

/// What a match wants from the session of a player.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    /// Get up, if need be, and go back to the base: the next round is about to begin, or the wait
    /// of the dead is over.
    ToBase,
    /// Take this abnormality, for its whole time.
    Bless(u32),
    /// The match is over.
    Over(Outcome),
    /// Go back to where you came from.
    Leave,
}

/// How a match ended for a player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub battleground: i32,
    /// Winning teams, none after a draw.
    pub winners: Vec<i32>,
    pub won: bool,
    /// No round was fought, so nobody is paid.
    pub void: bool,
    /// The other team, when the match had fewer players than the battleground is made for.
    pub small_against: Vec<i32>,
    /// What it changes on the player's rating.
    pub rating_change: i32,
}

/// A match that somebody has left too early, which counts as lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Desertion {
    pub battleground: i32,
    pub rating_change: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Presence {
    /// Has not come in yet.
    Invited,
    Here,
    /// Its connection is gone since then; it may come back.
    Away(Instant),
    Gone,
}

struct Member {
    id: i32,
    name: String,
    guild: String,
    class: i32,
    race: i32,
    gender: i32,
    team: i32,
    /// Its rating before the match, once it has come in.
    rating: Option<i32>,
    presence: Presence,
    dead: bool,
    kills: i32,
    assists: i32,
    deaths: i32,
    /// Sites it has helped to take.
    captures: i32,
    /// When it gets up at its base, where the dead need not wait for the next round.
    gets_up_at: Option<Instant>,
    /// It has got up and is on its way to the base.
    returns: bool,
    /// Kills in a row, and when the last one was.
    streak: (i32, Option<Instant>),
    /// Where it stood when it last moved.
    place: Option<[f32; 3]>,
    moved_at: Instant,
    warned: bool,
    /// When it is out after giving up.
    leaves_at: Option<Instant>,
    /// What its session has yet to do. A player who is loading a map hears it afterwards.
    calls: Vec<Call>,
}

impl Member {
    fn new(player: &Player, team: i32, now: Instant) -> Self {
        Self {
            id: player.id,
            name: player.name.clone(),
            guild: player.avatar.GuildName.clone(),
            class: player.class,
            race: player.race,
            gender: player.gender,
            team,
            rating: None,
            presence: Presence::Invited,
            dead: false,
            kills: 0,
            assists: 0,
            deaths: 0,
            captures: 0,
            gets_up_at: None,
            returns: false,
            streak: (0, None),
            place: None,
            moved_at: now,
            warned: false,
            leaves_at: None,
            calls: Vec::new(),
        }
    }

    fn ask(&mut self, call: Call) {
        if !self.calls.contains(&call) {
            self.calls.push(call);
        }
    }

    fn is_here(&self) -> bool {
        self.presence == Presence::Here
    }

    fn stands(&self) -> bool {
        self.is_here() && !self.dead
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Until both teams have somebody inside.
    Gathering {
        warned: bool,
    },
    /// The doors are closed; `left` is the last number of the countdown the teams have heard.
    Preparing {
        until: Instant,
        left: u64,
    },
    Fighting {
        since: Instant,
    },
    RoundOver {
        until: Instant,
    },
    Over {
        since: Instant,
        winner: i32,
    },
}

struct Match {
    copy: CopyId,
    field: &'static Battleground,
    members: Vec<Member>,
    phase: Phase,
    created: Instant,
    /// When the first round began.
    begun: Option<Instant>,
    /// The winners of the rounds so far.
    rounds: Vec<i32>,
    ticks: u64,
    /// Which teams the server has made, to take them apart again.
    made_teams: [bool; 2],
    /// The parties that have become part of such a team, to put them together again.
    parties: Vec<Vec<i32>>,
    /// The sites the teams fight for, if any.
    hold: Option<Hold>,
    monsters: Vec<Expected>,
}

impl Match {
    fn member(&mut self, id: i32) -> Option<&mut Member> {
        self.members.iter_mut().find(|member| member.id == id)
    }

    fn team(&self, team: i32) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(move |it| it.team == team)
    }

    /// How many of each team pass `test`.
    fn count(&self, test: impl Fn(&Member) -> bool) -> [usize; 2] {
        [1, 2].map(|team| self.team(team).filter(|member| test(member)).count())
    }

    fn round(&self) -> i32 {
        self.rounds.len() as i32 + 1
    }

    /// Who has won the match by its rounds; `None` while that is open.
    fn decided(&self) -> Option<i32> {
        let won = |team| self.rounds.iter().filter(|&&winner| winner == team).count() as i32;
        let (first, second) = (won(1), won(2));
        if first >= self.field.rounds_to_win {
            Some(1)
        } else if second >= self.field.rounds_to_win {
            Some(2)
        } else if self.rounds.len() as i32 >= self.field.rounds {
            Some(more(first, second))
        } else {
            None
        }
    }

    /// What `result` changes on the rating of `id`, by the average of its rivals.
    fn rating_change(&self, id: i32, result: MatchResult) -> i32 {
        let member = self.members.iter().find(|member| member.id == id);
        let Some((team, own)) = member.and_then(|member| Some((member.team, member.rating?)))
        else {
            return 0;
        };
        let rivals: Vec<i32> = self.team(3 - team).filter_map(|it| it.rating).collect();
        let theirs = match rivals.len() {
            0 => own,
            count => rivals.iter().sum::<i32>() / count as i32,
        };
        tera_assets::rating_change(result, own, theirs).max(-own)
    }

    fn desertion(&self, id: i32) -> Desertion {
        Desertion {
            battleground: self.field.id,
            rating_change: self.rating_change(id, MatchResult::Lost),
        }
    }

    fn rounds_begun(&self, team: i32) -> S_INIT_ROUND_PVP_BATTLE_FIELD {
        let enemy = self.team(3 - team).find(|member| member.is_here());
        let leader = enemy.or_else(|| self.team(3 - team).next());
        S_INIT_ROUND_PVP_BATTLE_FIELD {
            EnemyLeader: leader
                .map(|leader| BattlegroundLeader {
                    PlayerId: leader.id as u32,
                    GameId: game_id(leader.id),
                })
                .into_iter()
                .collect(),
            Rounds: (1..)
                .zip(&self.rounds)
                .map(|(round, &winner)| BattlegroundRound {
                    Round: round,
                    Winner: winner,
                })
                .collect(),
            Id: self.field.id,
            Team: team,
            RoundSeconds: self.field.round.as_secs() as i32,
        }
    }

    /// `id` does not go back into the party it came with.
    fn part(&mut self, id: i32) {
        for party in &mut self.parties {
            party.retain(|&member| member != id);
        }
    }

    fn is_made(&self, team: i32) -> bool {
        self.made_teams[team as usize - 1]
    }

    /// The state the packets call it by.
    fn state(&self) -> i32 {
        match self.phase {
            Phase::Gathering { .. } | Phase::Preparing { .. } => 0,
            Phase::Fighting { .. } | Phase::RoundOver { .. } => 1,
            Phase::Over { .. } => 2,
        }
    }

    /// Seconds the match has gone on, and those until everybody has to leave, or -1.
    fn clock(&self, now: Instant) -> (i32, i32) {
        let seconds = |time: Duration| time.as_secs() as i32;
        let (end, closes) = match self.phase {
            Phase::Over { since, .. } => {
                let left = self.field.exit.saturating_sub(now - since);
                (since, seconds(left))
            }
            _ => (now, -1),
        };
        let elapsed = self.begun.map_or(0, |begun| seconds(end - begun));
        (elapsed, closes)
    }

    fn board(&self, now: Instant) -> io::Result<Vec<u8>> {
        let (elapsed, closes_in) = self.clock(now);
        let winner = match self.phase {
            Phase::Over { winner, .. } if winner != DRAW => winner,
            _ => 0,
        };
        let points = |member: &Member| {
            let captures = self
                .hold
                .as_ref()
                .map_or(0, |hold| hold.rules.capture_points);
            member.kills * self.field.kill_points
                + member.assists * self.field.assist_points
                + member.captures * captures
        };
        let leads = |member: &Member| {
            let mut there = self.team(member.team);
            there.find(|it| it.is_here()).map(|first| first.id) == Some(member.id)
        };
        if self.hold.is_some() {
            let players = self.members.iter().map(|member| SiteFighter {
                Name: member.name.clone(),
                Team: member.team,
                Class: member.class,
                Race: member.race,
                Gender: member.gender,
                Kills: member.kills,
                Assists: member.assists,
                Deaths: member.deaths,
                Captures: member.captures,
                Points: points(member),
                Rating: member.rating.unwrap_or(0),
                Alive: !member.dead,
                Here: member.is_here(),
                Leader: leads(member),
            });
            return S_STRONGHOLD_OCCUPATION_BATTLE_FIELD_BOARD {
                Players: players.collect(),
                Elapsed: elapsed,
                ClosesIn: closes_in,
                Winner: winner,
                Over: closes_in >= 0,
                ..Default::default()
            }
            .encode();
        }
        S_ROUND_PVP_BATTLE_FIELD_BOARD {
            Players: self
                .members
                .iter()
                .map(|member| BattlegroundPlayer {
                    Guild: member.guild.clone(),
                    Name: member.name.clone(),
                    Team: member.team,
                    Class: member.class,
                    Race: member.race,
                    Gender: member.gender,
                    Kills: member.kills,
                    Assists: member.assists,
                    Deaths: member.deaths,
                    Points: points(member),
                    Rating: member.rating.unwrap_or(0),
                    Alive: !member.dead,
                    Here: member.is_here(),
                    Leader: leads(member),
                    ..Default::default()
                })
                .collect(),
            Elapsed: elapsed,
            ClosesIn: closes_in,
            Winner: winner,
            Over: closes_in >= 0,
            Round: self.round().min(self.field.rounds),
        }
        .encode()
    }

    fn score(&self, now: Instant) -> io::Result<Vec<u8>> {
        let (elapsed, closes_in) = self.clock(now);
        let hold = self.hold.as_ref();
        let [first, second] = hold.map_or([0; 2], |hold| hold.points);
        S_BATTLE_FIELD_SCORE {
            First: first,
            Second: second,
            Target: hold.map_or(0, |hold| hold.rules.target),
            ClosesIn: closes_in,
            Elapsed: elapsed,
        }
        .encode()
    }
}

/// The team with more of something, or a draw.
fn more(first: i32, second: i32) -> i32 {
    match first.cmp(&second) {
        std::cmp::Ordering::Greater => 1,
        std::cmp::Ordering::Less => 2,
        std::cmp::Ordering::Equal => DRAW,
    }
}

/// A door of a match that opens or closes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoorMove {
    pub space: WorldSpace,
    pub door: u32,
    pub open: bool,
}

/// Everybody who waits, and all matches.
#[derive(Default)]
pub struct Battlegrounds {
    queue: Vec<Unit>,
    matches: BTreeMap<CopyId, Match>,
    /// Until when those who have been in a match may not ask for another one.
    resting: HashMap<i32, Instant>,
    /// Who has left a match too early, until its session labels it.
    deserters: HashMap<i32, Desertion>,
    /// Members of teams the server has made who are out of their match.
    parted: Vec<i32>,
    /// Parties to put together again, as soon as everybody is back or this time has come.
    reunions: Vec<(Vec<i32>, Instant)>,
    doors: Vec<DoorMove>,
    arrivals: Vec<Arrival>,
    ended: Vec<CopyId>,
}

impl Battlegrounds {
    /// Whether nothing has to be looked after.
    pub fn is_idle(&self) -> bool {
        self.queue.is_empty()
            && self.matches.is_empty()
            && self.parted.is_empty()
            && self.reunions.is_empty()
            && self.doors.is_empty()
            && self.arrivals.is_empty()
            && self.ended.is_empty()
    }

    /// What `player` or its party waits for.
    pub fn waits_for(&self, player: i32) -> Vec<i32> {
        let units = self.queue.iter().filter(|unit| unit.has(player));
        units.map(|unit| unit.battleground).collect()
    }

    /// How many players wait for `battleground`.
    pub fn waiting(&self, battleground: i32) -> usize {
        let units = self.queue.iter();
        let units = units.filter(|unit| unit.battleground == battleground);
        units.map(|unit| unit.members.len()).sum()
    }

    /// How long `player` still has to rest after its last match.
    pub fn rest(&self, player: i32, now: Instant) -> Option<Duration> {
        let until = self.resting.get(&player)?;
        until.checked_duration_since(now).filter(|it| !it.is_zero())
    }

    fn match_of(&self, player: i32) -> Option<&Match> {
        self.matches.values().find(|it| {
            let mut members = it.members.iter();
            members.any(|member| member.id == player && member.presence != Presence::Gone)
        })
    }

    /// The match `player` may enter: its battleground and the team.
    pub fn invited(&self, player: i32) -> Option<(&'static Battleground, i32)> {
        let found = self.match_of(player)?;
        if matches!(found.phase, Phase::Over { .. }) {
            return None;
        }
        let member = found.members.iter().find(|member| member.id == player)?;
        Some((found.field, member.team))
    }

    /// Whether `player` has come into a match, and not left it.
    pub fn fights_somewhere(&self, player: i32) -> bool {
        self.match_of(player).is_some_and(|it| {
            let mut members = it.members.iter();
            members.any(|member| member.id == player && member.is_here())
        })
    }

    /// Whether `player` has a place in a match, wherever it is now.
    pub fn plays(&self, player: i32) -> bool {
        self.match_of(player).is_some()
    }

    /// Whether the match `player` is in is over, `None` without one.
    pub fn is_over(&self, player: i32) -> Option<bool> {
        let found = self.match_of(player)?;
        Some(matches!(found.phase, Phase::Over { .. }))
    }

    /// The copy `player` comes to on the continent `zone`.
    pub fn copy_for(&self, player: i32, zone: i32) -> Option<CopyId> {
        let found = self.match_of(player)?;
        (found.field.continent == zone).then_some(found.copy)
    }

    /// The side of `player` once it stands on the continent `zone`.
    pub fn side(&self, player: i32, zone: i32) -> Option<Side> {
        let found = self.match_of(player)?;
        let member = found.members.iter().find(|member| member.id == player)?;
        (found.field.continent == zone).then(|| Side {
            copy: found.copy,
            team: member.team,
            hurt_by: Vec::new(),
        })
    }

    fn is_fought(&self, copy: CopyId) -> bool {
        let found = self.matches.get(&copy);
        found.is_some_and(|it| matches!(it.phase, Phase::Fighting { .. }))
    }

    /// Notes the rating `player` comes into its match with.
    pub fn rate(&mut self, player: i32, rating: i32) {
        let found = self.match_of(player).map(|it| it.copy);
        let found = found.and_then(|copy| self.matches.get_mut(&copy));
        if let Some(member) = found.and_then(|it| it.member(player)) {
            member.rating = Some(rating);
        }
    }

    /// The match `player` has deserted since the last time somebody asked.
    pub fn take_deserter(&mut self, player: i32) -> Option<Desertion> {
        self.deserters.remove(&player)
    }

    /// Doors to move, in their order.
    pub fn take_doors(&mut self) -> Vec<DoorMove> {
        std::mem::take(&mut self.doors)
    }

    /// Monsters that come into their matches now.
    pub fn take_arrivals(&mut self) -> Vec<Arrival> {
        std::mem::take(&mut self.arrivals)
    }

    /// Copies whose matches have ended and which nobody is in any more.
    pub fn take_ended(&mut self, occupied: impl Fn(CopyId) -> bool) -> Vec<CopyId> {
        let (still, free) = self.ended.drain(..).partition(|&copy| occupied(copy));
        self.ended = still;
        free
    }
}

/// Tells a player that it is taken out of the queue for `gone`.
fn no_longer_waiting(gone: &[i32]) -> io::Result<Vec<u8>> {
    S_DEL_INTER_PARTY_MATCH_POOL {
        Contents: gone
            .iter()
            .map(|&id| MatchContent {
                Id: id,
                Type: BATTLEGROUND,
                ..Default::default()
            })
            .collect(),
    }
    .encode()
}

impl Online {
    /// Those `id` can hurt now: the opponent of its running duel, the other team of its duel
    /// between groups, that of its match while a round is fought, or the members of guilds at war
    /// with its own.
    pub(crate) fn rivals(&self, id: i32) -> Vec<&Player> {
        if let Some(opponent) = self.duel_opponent(id) {
            return vec![opponent];
        }
        if self.fights_in_group(id) {
            return self.group_rivals(id);
        }
        let Some(own) = self.players.get(&id) else {
            return Vec::new();
        };
        let Some(side) = &own.side else {
            return self.war_foes(own);
        };
        if !self.battlegrounds.is_fought(side.copy) {
            return Vec::new();
        }
        let there = self.players.within(WorldSpace::Copy(own.zone, side.copy));
        there.filter(|other| is_other_side(own, other)).collect()
    }

    /// Whether `id` and `other` are no allies: they fight a duel, for different teams or in a war
    /// of their guilds. Between the rounds they still are not.
    pub(crate) fn are_rivals(&self, id: i32, other: i32) -> bool {
        if self
            .duel_opponent(id)
            .is_some_and(|rival| rival.id == other)
            || self.are_group_rivals(id, other)
            || self.are_war_foes(id, other)
        {
            return true;
        }
        let players = self.players.get(&id).zip(self.players.get(&other));
        players.is_some_and(|(own, other)| is_other_side(own, other))
    }

    /// Remembers who has hurt `victim`, and that both are fighting.
    pub(crate) fn note_rival_hit(&mut self, victim: i32, by: i32) {
        // Matches and wars let go sooner than duels.
        let duel = !self.can_kill(by, victim);
        let rest = tera_assets::constant(if duel {
            "combat_timeout_pvp_ms"
        } else {
            "combat_timeout_rivals_ms"
        });
        let until = Instant::now() + Duration::from_millis(rest as u64);
        for id in [victim, by] {
            let Some(player) = self.players.get_mut(&id).filter(|player| player.hp > 0) else {
                continue;
            };
            if player.rivals_until.replace(until).is_none() {
                let _ = player.work_mailbox.try_send(WorkEvent::PveDamaged);
            }
        }
        let victim = self.players.get_mut(&victim);
        if let Some(side) = victim.and_then(|player| player.side.as_mut()) {
            side.hurt_by.retain(|&(id, _)| id != by);
            side.hurt_by.push((by, Instant::now()));
        }
    }

    /// Lets `unit` wait, for the sake of its members only once for the same battleground.
    pub(crate) fn wait_for_battleground(&mut self, unit: Unit) -> io::Result<()> {
        let added = S_ADD_INTER_PARTY_MATCH_POOL {
            Contents: vec![MatchPoolContent {
                Members: unit
                    .members
                    .iter()
                    .map(|&(id, role)| MatchPoolMember {
                        PlayerId: id as u32,
                        Role: role as i32,
                        ..Default::default()
                    })
                    .collect(),
                Id: unit.battleground,
                Type: BATTLEGROUND,
                ..Default::default()
            }],
            ..Default::default()
        }
        .encode()?;
        let notice = system_message("SMT_BATTLEFIELDMATCHING_REQUEST", &[])?;
        for &(id, _) in &unit.members {
            self.tell(id, &added);
            self.tell_all_of(id, &notice);
        }
        self.battlegrounds.queue.push(unit);
        Ok(())
    }

    /// Takes the unit of `player` out of the queue for `fields`, or for everything. False when it
    /// waited for none of them.
    pub(crate) fn withdraw_from_battlegrounds(
        &mut self,
        player: i32,
        fields: Option<&[i32]>,
    ) -> io::Result<bool> {
        let goes = |unit: &Unit| {
            unit.has(player) && fields.is_none_or(|fields| fields.contains(&unit.battleground))
        };
        let queue = std::mem::take(&mut self.battlegrounds.queue);
        let (gone, stay): (Vec<_>, Vec<_>) = queue.into_iter().partition(goes);
        self.battlegrounds.queue = stay;
        let notice = system_message("SMT_BATTLEFIELDMATCHING_CANCEL", &[])?;
        for unit in &gone {
            let frame = no_longer_waiting(&[unit.battleground])?;
            for &(id, _) in &unit.members {
                self.tell(id, &frame);
                self.tell_all_of(id, &notice);
            }
        }
        Ok(!gone.is_empty())
    }

    fn tell_all_of(&self, id: i32, frames: &[Vec<u8>]) {
        for frame in frames {
            self.tell(id, frame);
        }
    }

    /// Those who stand in the match, or load it.
    fn tell_match(&self, it: &Match, frame: &[u8]) {
        for member in it.members.iter().filter(|member| member.is_here()) {
            self.tell(member.id, frame);
        }
    }

    fn announce(&self, it: &Match, name: &str, params: &[(&str, &str)]) -> io::Result<()> {
        for frame in system_message(name, params)? {
            self.tell_match(it, &frame);
        }
        Ok(())
    }

    /// Passes on what the sessions of a match have to do, to those who are not loading a map.
    fn pass_calls_on(&self, it: &mut Match) {
        for member in it.members.iter_mut().filter(|member| member.is_here()) {
            let Some(player) = self.players.get(&member.id) else {
                continue;
            };
            while let Some(call) = member.calls.first() {
                let event = WorkEvent::Battleground(call.clone());
                if player.work_mailbox.try_send(event).is_err() {
                    break;
                }
                member.calls.remove(0);
            }
        }
    }

    /// `id` stands in its match now. Returns what its client has to know.
    pub(crate) fn enter_battleground(
        &mut self,
        id: i32,
        now: Instant,
    ) -> io::Result<Option<Vec<Vec<u8>>>> {
        let found = self.battlegrounds.match_of(id).map(|it| it.copy);
        let Some(it) = found.and_then(|copy| self.battlegrounds.matches.get_mut(&copy)) else {
            return Ok(None);
        };
        let state = it.state();
        let preparing = matches!(it.phase, Phase::Preparing { .. });
        let fighting = matches!(it.phase, Phase::Fighting { .. });
        let dead = self.players.get(&id).is_some_and(|player| player.hp <= 0);
        let hold = it.hold.as_ref().map(|hold| hold.rules);
        let Some(member) = it.member(id) else {
            return Ok(None);
        };
        let first = member.presence != Presence::Here;
        member.presence = Presence::Here;
        if first && dead && (preparing || member.gets_up_at.take().is_some()) {
            // It has come back dead, from an earlier round or from before its revival.
            member.ask(Call::ToBase);
        }
        member.moved_at = now;
        // Its client has loaded the map anew.
        member.place = None;
        let returns = std::mem::take(&mut member.returns);
        if let Some(hold) = hold.filter(|_| returns) {
            for &effect in &hold.protection {
                member.ask(Call::Bless(effect));
            }
        }
        let team = member.team;
        let mut frames = vec![S_BATTLE_FIELD_STATE { State: state }.encode()?];
        if it.hold.is_some() {
            frames.push(sites::begun(it, team).encode()?);
            frames.extend(it.site_info(team)?);
        } else {
            frames.push(it.rounds_begun(team).encode()?);
        }
        frames.extend([it.score(now)?, it.board(now)?]);
        if first {
            frames.extend(system_message("SMT_BF_ENTER_BATTLEFIELD", &[])?);
        }
        if dead && fighting && it.hold.is_none() {
            frames.push(crate::combat::watch_prompt().encode()?);
        }
        Ok(Some(frames))
    }

    /// Whether `id` belongs to a match, also while it is away from it.
    pub(crate) fn is_in_battleground(&self, id: i32) -> bool {
        self.battlegrounds.match_of(id).is_some()
    }

    /// The scoreboard of the match `id` is in.
    pub(crate) fn battleground_board(&self, id: i32, now: Instant) -> io::Result<Option<Vec<u8>>> {
        let found = self.battlegrounds.match_of(id);
        found.map(|it| it.board(now)).transpose()
    }

    /// `id` gives up its match and is out of it in a moment. False without a match under way.
    pub(crate) fn give_battleground_up(&mut self, id: i32, now: Instant) -> bool {
        let found = self.battlegrounds.match_of(id).map(|it| it.copy);
        let Some(it) = found.and_then(|copy| self.battlegrounds.matches.get_mut(&copy)) else {
            return false;
        };
        let Some(member) = it.member(id).filter(|member| member.is_here()) else {
            return false;
        };
        member.leaves_at.get_or_insert(now + GIVE_UP);
        true
    }

    /// The connection of `id` is gone, or `id` does not play any more. A match under way keeps
    /// its place for a while.
    pub(crate) fn lose_battleground_player(&mut self, id: i32, now: Instant) -> io::Result<()> {
        self.withdraw_from_battlegrounds(id, None)?;
        let found = self.battlegrounds.match_of(id).map(|it| it.copy);
        let Some(it) = found.and_then(|copy| self.battlegrounds.matches.get_mut(&copy)) else {
            return Ok(());
        };
        let over = matches!(it.phase, Phase::Over { .. });
        if let Some(member) = it.member(id) {
            match member.presence {
                Presence::Here if !over => member.presence = Presence::Away(now),
                Presence::Here | Presence::Invited => return self.leave_battleground(id, now),
                _ => {}
            }
        }
        Ok(())
    }

    /// `id` has left the continent of its match, for good. Too early is desertion.
    pub(crate) fn leave_battleground(&mut self, id: i32, now: Instant) -> io::Result<()> {
        let found = self.battlegrounds.match_of(id).map(|it| it.copy);
        let Some(mut it) = found.and_then(|copy| self.battlegrounds.matches.remove(&copy)) else {
            return Ok(());
        };
        let over = matches!(it.phase, Phase::Over { .. });
        let cooldown = it.field.cooldown;
        let desertion = it.desertion(id);
        if let Some(member) = it.member(id) {
            let was_in = member.presence != Presence::Invited;
            member.presence = Presence::Gone;
            let (name, team) = (member.name.clone(), member.team);
            if !over {
                // Whoever leaves its team leaves its party as well.
                it.part(id);
            }
            if was_in {
                self.battlegrounds.resting.insert(id, now + cooldown);
                if !over {
                    self.battlegrounds.deserters.insert(id, desertion);
                    let left = system_message("SMT_BF_CHATMSG_LEAVE_TEAM", &[("player", &name)])?;
                    for mate in it.team(team).filter(|mate| mate.is_here()) {
                        self.tell_all_of(mate.id, &left);
                    }
                }
            }
            if it.is_made(team) {
                self.battlegrounds.parted.push(id);
            }
        }
        self.battlegrounds.matches.insert(it.copy, it);
        Ok(())
    }

    /// Makes matches of those who wait, and looks after all that are under way. Once a second.
    pub(crate) fn tick_battlegrounds(
        &mut self,
        parties: &mut Directory,
        patience: Patience,
        now: Instant,
    ) -> io::Result<()> {
        for id in std::mem::take(&mut self.battlegrounds.parted) {
            parties.gm_leave(id)?;
        }
        self.reunite(parties, now)?;
        self.battlegrounds.resting.retain(|_, until| *until > now);
        self.look_at_queue(parties)?;
        for field in tera_assets::battlegrounds() {
            while let Some(teams) =
                queue::take_teams(&mut self.battlegrounds.queue, field, patience, now)
            {
                self.open_match(parties, field, teams, now)?;
            }
        }
        // Each match is out of the registry while it looks at its players there.
        for (copy, mut it) in std::mem::take(&mut self.battlegrounds.matches) {
            // What goes wrong in one match is no end of it, nor of the others.
            let goes_on = self.tick_match(&mut it, now).unwrap_or_else(|error| {
                tracing::warn!("Battleground match {}: {error}", copy.number);
                true
            });
            if goes_on {
                self.battlegrounds.matches.insert(copy, it);
            } else {
                parties.end_match(copy);
                self.battlegrounds.ended.push(copy);
                let parted = it.parties.into_iter().filter(|party| party.len() > 1);
                let parted = parted.map(|party| (party, now + REUNION));
                self.battlegrounds.reunions.extend(parted);
            }
        }
        Ok(())
    }

    /// Puts the parties together again that have become part of a team, when everybody is back.
    fn reunite(&mut self, parties: &mut Directory, now: Instant) -> io::Result<()> {
        for (party, until) in std::mem::take(&mut self.battlegrounds.reunions) {
            let back = party.iter().filter_map(|id| self.players.get(id));
            let back: Vec<Player> = back.cloned().collect();
            if back.len() < party.len() && now < until {
                self.battlegrounds.reunions.push((party, until));
                continue;
            }
            // Somebody may have found other company.
            let alone = back
                .into_iter()
                .filter(|it| parties.members(it.id).is_empty());
            parties.team_up(alone.collect())?;
        }
        Ok(())
    }

    /// Takes those out of the queue who have gone into a dungeon or whose party has changed.
    fn look_at_queue(&mut self, parties: &Directory) -> io::Result<()> {
        let waits = |unit: &Unit| {
            let leader = unit.members[0].0;
            let party = parties.members(leader);
            let same = match party.len() {
                0 => unit.members.len() == 1,
                size => {
                    party[0].id == leader
                        && size == unit.members.len()
                        && party.iter().all(|member| unit.has(member.id))
                }
            };
            same && unit.members.iter().all(|&(id, _)| {
                // Somebody who loads a map is in no place at all.
                let player = self.players.get(&id);
                player.is_none_or(|it| tera_assets::dungeon_place(it.zone).is_none())
            })
        };
        let gone: Vec<_> = self
            .battlegrounds
            .queue
            .iter()
            .filter(|unit| !waits(unit))
            .map(|unit| unit.members[0].0)
            .collect();
        for leader in gone {
            self.withdraw_from_battlegrounds(leader, None)?;
        }
        Ok(())
    }

    fn open_match(
        &mut self,
        parties: &mut Directory,
        field: &'static Battleground,
        teams: [Vec<i32>; 2],
        now: Instant,
    ) -> io::Result<()> {
        let mut members = Vec::new();
        let (mut made_teams, mut earlier) = ([false; 2], Vec::new());
        for (team, ids) in (1..).zip(&teams) {
            let players = ids.iter().filter_map(|id| self.players.get(id));
            let players: Vec<Player> = players.cloned().collect();
            members.extend(players.iter().map(|player| Member::new(player, team, now)));
            for player in &players {
                parties.stop_waiting(player.id)?;
            }
            let party: Vec<i32> = ids.first().map_or_else(Vec::new, |&first| {
                parties
                    .members(first)
                    .iter()
                    .map(|member| member.id)
                    .collect()
            });
            if field.entry == TeamEntry::Party || party.len() == ids.len() {
                continue;
            }
            made_teams[team as usize - 1] = true;
            for player in &players {
                let party = parties.members(player.id);
                let party: Vec<i32> = party.iter().map(|member| member.id).collect();
                if party.first() == Some(&player.id) {
                    earlier.push(party);
                }
            }
            parties.team_up(players)?;
        }
        let copy = parties.open_match();
        let out = no_longer_waiting(&[field.id])?;
        let ready = S_BATTLE_FIELD_ENTRANCE_INFO { Id: field.id }.encode()?;
        for &id in teams.iter().flatten() {
            self.tell(id, &out);
            self.tell(id, &ready);
        }
        let opened = Match {
            copy,
            field,
            members,
            phase: Phase::Gathering { warned: false },
            created: now,
            begun: None,
            rounds: Vec::new(),
            ticks: 0,
            made_teams,
            parties: earlier,
            hold: field.sites.as_ref().map(Hold::new),
            monsters: monsters::expected(field.id, now),
        };
        self.battlegrounds.matches.insert(copy, opened);
        Ok(())
    }

    /// One second of a match. False when nothing is left of it.
    fn tick_match(&mut self, it: &mut Match, now: Instant) -> io::Result<bool> {
        it.ticks += 1;
        self.battlegrounds.arrivals.extend(it.arrivals(now));
        let fell = self.look_at_players(it, now)?;
        // Nobody who has a place comes in any more once a side has only lost it.
        let there = it.count(|member| member.presence != Presence::Gone);
        let here = it.count(Member::is_here);
        let inside = here[0] + here[1] > 0;
        let lacking = there.contains(&0);
        match it.phase {
            Phase::Gathering { warned } => {
                let waited = now - it.created;
                if lacking || waited >= ABSENCE {
                    if !inside {
                        return Ok(false);
                    }
                    self.finish(it, more(here[0] as i32, here[1] as i32), true, now)?;
                } else if !here.contains(&0) {
                    self.prepare(it, now)?;
                } else if inside && !warned && waited >= WARN_OF_ABSENCE {
                    it.phase = Phase::Gathering { warned: true };
                    self.announce(it, "SMT_BF_ENEMY_NOTENTER_BFEND", &[])?;
                }
            }
            Phase::Over { since, .. } => {
                if !inside {
                    return Ok(false);
                }
                if now >= since + it.field.exit {
                    for member in &mut it.members {
                        member.ask(Call::Leave);
                    }
                }
            }
            _ if lacking => {
                let winner = more(there[0] as i32, there[1] as i32);
                self.finish(it, winner, it.begun.is_none(), now)?;
            }
            Phase::Preparing { until, left } => {
                if now >= until {
                    self.begin_round(it, now)?;
                } else {
                    let seconds = (until - now).as_secs_f32().ceil() as u64;
                    let next = COUNTDOWN.into_iter().find(|&step| step == seconds);
                    if let Some(step) = next.filter(|&step| step < left) {
                        it.phase = Phase::Preparing { until, left: step };
                        let step = step.to_string();
                        self.announce(it, "SMT_BF_CHATMSG_PRE_START", &[("sec", &step)])?;
                    }
                }
            }
            Phase::Fighting { .. } if it.hold.is_some() => {
                if let Some(winner) = self.tick_sites(it, now)? {
                    self.finish(it, winner, false, now)?;
                }
            }
            Phase::Fighting { since } => {
                let standing = it.count(Member::stands);
                if standing.contains(&0) || now >= since + it.field.round {
                    let winner = more(standing[0] as i32, standing[1] as i32);
                    self.end_round(it, winner, now)?;
                }
            }
            Phase::RoundOver { until } if now >= until => match it.decided() {
                Some(winner) => self.finish(it, winner, false, now)?,
                None => self.prepare(it, now)?,
            },
            Phase::RoundOver { .. } => {}
        }
        self.pass_calls_on(it);
        self.tell_match(it, &it.score(now)?);
        if fell || it.ticks.is_multiple_of(BOARD_EVERY) {
            self.tell_match(it, &it.board(now)?);
        }
        Ok(true)
    }

    /// Sees who has died, stands still, has given up or does not come back. Returns whether
    /// somebody has died.
    fn look_at_players(&mut self, it: &mut Match, now: Instant) -> io::Result<bool> {
        let fighting = matches!(it.phase, Phase::Fighting { .. });
        let running = !matches!(it.phase, Phase::Over { .. });
        let idle = it.field.idle;
        let made = it.made_teams;
        let (mut fallen, mut lost, mut arrived) = (Vec::new(), Vec::new(), Vec::new());
        for member in &mut it.members {
            match member.presence {
                Presence::Away(since) if now >= since + idle => {
                    member.presence = Presence::Gone;
                    lost.push(member.id);
                    if made[member.team as usize - 1] {
                        self.battlegrounds.parted.push(member.id);
                    }
                    continue;
                }
                Presence::Here => {}
                _ => continue,
            }
            if member.leaves_at.is_some_and(|at| now >= at) {
                member.leaves_at = None;
                member.ask(Call::Leave);
            }
            // Somebody who goes back to its base is loading the map.
            let Some(player) = self.players.get(&member.id) else {
                continue;
            };
            if fighting && member.place.is_none() {
                arrived.push(member.id);
            }
            let place = [player.x, player.y, player.z];
            if member.place != Some(place) {
                if member.place.is_some() {
                    member.moved_at = now;
                    member.warned = false;
                }
                member.place = Some(place);
            }
            if player.hp <= 0 && !member.dead && fighting {
                fallen.push(member.id);
            }
            if let Some(hold) = &it.hold {
                if player.hp > 0 {
                    member.dead = false;
                }
                if hold.holds(place) {
                    member.moved_at = now;
                    member.warned = false;
                }
            }
            if !(fighting && player.hp > 0 && running) {
                continue;
            }
            let still = now - member.moved_at;
            if still >= idle {
                self.tell_all_of(member.id, &system_message("SMT_BF_BAN_MESSAGE", &[])?);
                member.ask(Call::Leave);
            } else if still + IDLE_WARNING >= idle && !member.warned {
                member.warned = true;
                let left = (idle - still).as_secs().to_string();
                let warning = system_message("SMT_BF_BAN_GUIDE_MESSAGE", &[("Sec", &left)])?;
                self.tell_all_of(member.id, &warning);
            }
        }
        for id in lost {
            it.part(id);
            self.battlegrounds.deserters.insert(id, it.desertion(id));
        }
        for id in arrived {
            self.show_bars(it, id)?;
        }
        for &victim in &fallen {
            if it.hold.is_some() {
                self.wait_for_revival(it, victim, now)?;
            } else {
                self.tell(victim, &crate::combat::watch_prompt().encode()?);
            }
            self.count_death(it, victim, now)?;
        }
        Ok(!fallen.is_empty())
    }

    /// Writes the death of `victim` on the scoreboard. The last rival who has hurt it has killed
    /// it, the others have helped.
    fn count_death(&mut self, it: &mut Match, victim: i32, now: Instant) -> io::Result<()> {
        let side = self.players.get_mut(&victim);
        let hurt_by = side.and_then(|player| player.side.as_mut());
        let mut hurt_by = hurt_by.map_or_else(Vec::new, |side| std::mem::take(&mut side.hurt_by));
        hurt_by.retain(|&(_, at)| now.duration_since(at) <= ASSIST);
        let Some(fallen) = it.member(victim) else {
            return Ok(());
        };
        fallen.dead = true;
        fallen.deaths += 1;
        fallen.streak = (0, None);
        let (victim_name, victim_team) = (fallen.name.clone(), fallen.team);
        let Some((killer, _)) = hurt_by.pop() else {
            return Ok(());
        };
        for (helper, _) in hurt_by {
            if let Some(helper) = it.member(helper) {
                helper.assists += 1;
            }
        }
        let Some(killer) = it.member(killer) else {
            return Ok(());
        };
        killer.kills += 1;
        let team = killer.team;
        let goes_on = killer.streak.1.is_some_and(|last| now - last <= STREAK);
        let row = if goes_on { killer.streak.0 + 1 } else { 1 };
        killer.streak = (row, Some(now));
        let event = S_BATTLE_FIELD_USER_KILL_EVENT {
            KillerName: killer.name.clone(),
            VictimName: victim_name,
            Killer: game_id(killer.id),
            Victim: game_id(victim),
            KillerTeam: killer.team,
            VictimTeam: victim_team,
            ..Default::default()
        }
        .encode()?;
        let message = S_BATTLE_FIELD_USER_KILL_MESSAGE {
            Name: killer.name.clone(),
            Kind: row - 2,
            Team: killer.team,
        }
        .encode()?;
        if let Some(hold) = &mut it.hold {
            hold.give(team, hold.rules.kill_points);
        }
        self.tell_match(it, &event);
        if (2..=5).contains(&row) {
            self.tell_match(it, &message);
        }
        Ok(())
    }

    fn move_doors(&mut self, it: &Match, open: bool) {
        let space = WorldSpace::Copy(it.field.continent, it.copy);
        let doors = it.field.bases.map(|base| DoorMove {
            space,
            door: base.door,
            open,
        });
        self.battlegrounds.doors.extend(doors);
    }

    /// Closes the doors for the next round and calls everybody back behind them.
    fn prepare(&mut self, it: &mut Match, now: Instant) -> io::Result<()> {
        it.phase = Phase::Preparing {
            until: now + it.field.prepare,
            left: u64::MAX,
        };
        self.tell_match(it, &S_BATTLE_FIELD_STATE { State: 0 }.encode()?);
        self.move_doors(it, false);
        if it.rounds.is_empty() {
            return Ok(());
        }
        for member in &mut it.members {
            member.dead = false;
            member.streak = (0, None);
            // The way back is no move of the player.
            member.place = None;
            member.ask(Call::ToBase);
        }
        Ok(())
    }

    fn begin_round(&mut self, it: &mut Match, now: Instant) -> io::Result<()> {
        it.phase = Phase::Fighting { since: now };
        it.begun.get_or_insert(now);
        for member in &mut it.members {
            member.moved_at = now;
            member.warned = false;
            let player = self.players.get_mut(&member.id);
            if let Some(side) = player.and_then(|player| player.side.as_mut()) {
                side.hurt_by.clear();
            }
        }
        self.tell_match(it, &S_BATTLE_FIELD_STATE { State: 1 }.encode()?);
        if it.hold.is_none() {
            self.tell_match(it, &S_ROUND_START {}.encode()?);
        }
        self.move_doors(it, true);
        self.announce(it, "SMT_BATTLE_FIELD_START", &[])?;
        let (first, second): (Vec<_>, Vec<_>) = it.members.iter().partition(|it| it.team == 1);
        for (viewer, rival) in first
            .iter()
            .flat_map(|a| second.iter().map(move |b| (a, b)))
        {
            self.show_bar(viewer, rival)?;
            self.show_bar(rival, viewer)?;
        }
        Ok(())
    }

    /// Shows `id` how its rivals are, and them how it is.
    fn show_bars(&self, it: &Match, id: i32) -> io::Result<()> {
        let Some(own) = it.members.iter().find(|member| member.id == id) else {
            return Ok(());
        };
        for rival in it.team(3 - own.team) {
            self.show_bar(own, rival)?;
            self.show_bar(rival, own)?;
        }
        Ok(())
    }

    fn show_bar(&self, viewer: &Member, rival: &Member) -> io::Result<()> {
        let Some(rival) = self.players.get(&rival.id).filter(|_| viewer.is_here()) else {
            return Ok(());
        };
        let bar = S_SHOW_HP {
            GameId: rival.game_id(),
            CurHp: rival.hp,
            MaxHp: rival.max_hp,
            Enemy: true,
            ..Default::default()
        };
        self.tell(viewer.id, &bar.encode()?);
        Ok(())
    }

    fn end_round(&mut self, it: &mut Match, winner: i32, now: Instant) -> io::Result<()> {
        let result = S_ROUND_RESULT {
            Winner: winner,
            Round: it.round(),
        };
        self.tell_match(it, &result.encode()?);
        it.rounds.push(winner);
        it.phase = Phase::RoundOver {
            until: now + it.field.round_result,
        };
        Ok(())
    }

    /// Ends the match. `void` when no round was fought.
    fn finish(&mut self, it: &mut Match, winner: i32, void: bool, now: Instant) -> io::Result<()> {
        it.phase = Phase::Over { since: now, winner };
        let made = it.made_teams;
        for member in &mut it.members {
            // Whoever has not come yet, or is not back, does not any more.
            if matches!(member.presence, Presence::Invited | Presence::Away(_)) {
                member.presence = Presence::Gone;
                if made[member.team as usize - 1] {
                    self.battlegrounds.parted.push(member.id);
                }
            }
        }
        self.move_doors(it, true);
        self.tell_match(it, &S_BATTLE_FIELD_STATE { State: 2 }.encode()?);
        self.tell_match(it, &it.board(now)?);
        let end = if it.hold.is_some() {
            S_FIN_BASE_POINT_BATTLE_FIELD {}.encode()?
        } else {
            S_FIN_ROUND_PVP_BATTLE_FIELD {}.encode()?
        };
        self.tell_match(it, &end);
        self.announce(it, "SMT_BATTLE_FIELD_END", &[])?;
        let winners: Vec<i32> = (winner != DRAW).then_some(winner).into_iter().collect();
        let small = it.members.len() < 2 * it.field.team_size;
        let teams = [1, 2].map(|team| it.team(team).map(|member| member.id).collect::<Vec<_>>());
        let changes: Vec<i32> = it
            .members
            .iter()
            .map(|member| {
                let result = match winner {
                    DRAW => MatchResult::Drawn,
                    team if team == member.team => MatchResult::Won,
                    _ => MatchResult::Lost,
                };
                it.rating_change(member.id, result)
            })
            .collect();
        for (member, rating_change) in it.members.iter_mut().zip(changes) {
            let rivals = &teams[2 - member.team as usize];
            member.ask(Call::Over(Outcome {
                battleground: it.field.id,
                won: winners.contains(&member.team),
                winners: winners.clone(),
                void,
                small_against: if small { rivals.clone() } else { Vec::new() },
                rating_change,
            }));
        }
        Ok(())
    }
}

fn is_other_side(own: &Player, other: &Player) -> bool {
    let sides = own.side.as_ref().zip(other.side.as_ref());
    sides.is_some_and(|(own, other)| own.copy == other.copy && own.team != other.team)
}

#[cfg(test)]
mod tests;
