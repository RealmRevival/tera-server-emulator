// SPDX-License-Identifier: AGPL-3.0-only
//! Riding, and mounts that fly.
//!
//! The client moves its rider through the air by itself and lets it take off only with energy
//! left, which it learns from the server alone. The server holds what the client cannot be
//! asked: whether the player is on the ground, in the air on its mount or falling off it, how
//! much energy is left, and from how high a fall began. Reports move the player; they change
//! that state only where the ground below allows it.

use tera_datacenter::{Mount, Wings};
use tokio::time::Instant;

use super::way::{Account, Leg, TOLERANCE, holds};
use super::*;
use crate::game::terrain::{Footing, footing};

/// Kinds of flying in `C_PLAYER_FLYING_LOCATION`: level, with a boost, on the way down, and
/// landing.
const LEVEL: i32 = 1;
const BOOST: i32 = 4;
const DESCENT: i32 = 7;
const LANDING: i32 = 8;
/// How often the client hears of its energy while that changes.
const BEAT: Duration = Duration::from_secs(1);
/// Emulator choices. Ground so far below is near enough to land on: the client lands on slopes
/// and steps, and its reports come from a little before.
const LANDS_ABOVE: f32 = 100.0;
/// Who goes down goes so much of the least slope and sinks so much of the least speed.
const NEARLY: f32 = 0.8;
/// Without energy a mount may stay as high as it is for so long: the client has to hear of it,
/// and its reports have to come back.
const GRACE: Duration = Duration::from_secs(6);
/// Who has not come down by itself after so long, and this much a second, is put on the ground.
const FALLS_WITHIN: Duration = Duration::from_secs(10);
const FALLS_AT_LEAST: f32 = 300.0;
/// A boost costs by the second for so long after a report. What a longer silence was is known
/// only from the way that turns out to have been flown.
const BOOSTS_ON: Duration = Duration::from_secs(2);
/// The largest debt of energy, as a share of all there is.
const DEBT: f32 = 1.0;
/// How far a player must be able to walk away from the place below it, or it is a roof.
const WAY_OUT: f32 = 400.0;

/// Whether the player is on the ground, whatever its client says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    #[default]
    Grounded,
    /// On its mount, flying in this way.
    Soaring(i32),
    /// It left the saddle in the air.
    Falling {
        /// The height at which it began.
        top: f32,
        /// When it has to have come down.
        until: Instant,
        /// The client says that it stands, where no floor is known.
        stands: bool,
    },
}

/// The energy of a rider for flying, and where it is. Both outlast the mount.
#[derive(Clone, Copy, Default)]
pub(crate) struct Flying {
    state: State,
    /// Spent energy, as it was at `since`. It can be more than there is: a boost that the
    /// client kept to itself is a debt.
    spent: f32,
    since: Option<Instant>,
    /// When the client heard of its energy last.
    told: Option<Instant>,
    /// When the client reported last.
    reported: Option<Instant>,
    /// Seconds of a boost paid since then.
    boosted: f32,
    /// The way that costs nothing but the time: what level flight could have gone.
    level: Account,
    /// The height at which the energy ended, and when.
    empty: Option<(f32, Instant)>,
    /// The client knows that nothing is left.
    exhausted: bool,
    /// The player walks or swims where no ground is near. No energy comes back there.
    loose: bool,
    /// Where the rider took off.
    from: Option<[f32; 3]>,
}

impl Flying {
    fn soars(&self) -> bool {
        matches!(self.state, State::Soaring(_))
    }

    fn falls(&self) -> bool {
        matches!(self.state, State::Falling { .. })
    }

    /// Moves the energy on to `now`, for somebody at the height `z`.
    fn settle(&mut self, wings: &Wings, z: f32, now: Instant) {
        let since = self.since.replace(now).unwrap_or(now);
        let seconds = now.duration_since(since).as_secs_f32();
        let cost = match self.state {
            State::Grounded if !self.loose => -wings.recovery * seconds,
            State::Grounded | State::Falling { .. } => 0.0,
            State::Soaring(DESCENT) => wings.descent_cost * seconds,
            State::Soaring(kind) => {
                let until = self.reported.unwrap_or(since) + BOOSTS_ON;
                let boosted = match kind {
                    BOOST => now.min(until).saturating_duration_since(since),
                    _ => Duration::ZERO,
                };
                self.boosted += boosted.as_secs_f32();
                wings.cost * seconds + wings.boost_cost * boosted.as_secs_f32()
            }
        };
        // The time takes nothing that is not there.
        let most = wings.energy.max(self.spent);
        self.spent = (self.spent + cost).clamp(0.0, most);
        self.runs_dry(wings, z, now);
    }

    fn runs_dry(&mut self, wings: &Wings, z: f32, now: Instant) {
        self.spent = self.spent.min(wings.energy * (1.0 + DEBT));
        if self.soars() && self.spent >= wings.energy {
            self.empty.get_or_insert((z, now));
        }
    }

    /// Pays for what the last way was more than the client had said before: a boost, or a
    /// descent that did not go down.
    fn pay(&mut self, wings: &Wings, (from, to): ([f32; 3], [f32; 3]), leg: Leg, share: f32) {
        let boosted = std::mem::take(&mut self.boosted);
        let pace = wings.level_speed * share * TOLERANCE;
        self.level
            .fill(pace, holds(pace), (leg.seconds - boosted).max(0.0));
        if goes_down(wings, from, to) {
            return;
        }
        if self.state == State::Soaring(DESCENT) {
            self.spent += (wings.cost - wings.descent_cost) * leg.seconds;
        }
        // Food and scenes make a mount faster than it is, with and without a boost.
        let share = share.max(1.0);
        let beyond = (leg.way - boosted * wings.speed * share * TOLERANCE).max(0.0);
        let missing = self.level.take(beyond, holds(pace));
        let faster = (wings.speed - wings.level_speed) * share;
        if missing > 0.0 && faster > 0.0 {
            self.spent += missing * wings.boost_cost / faster;
        }
    }

    /// The height at which a mount without energy can still be, or no limit.
    fn ceiling(&self, wings: &Wings, now: Instant) -> f32 {
        self.empty.map_or(f32::INFINITY, |(height, since)| {
            let late = now.saturating_duration_since(since + GRACE);
            height - wings.sinks * NEARLY * late.as_secs_f32()
        })
    }
}

/// Whether nobody can stand there, whatever its client says.
fn hangs(below: Footing) -> bool {
    matches!(below, Footing::Air | Footing::Void)
}

/// Whether the way from `from` to `to` is one that a mount goes without a push.
fn goes_down(wings: &Wings, from: [f32; 3], to: [f32; 3]) -> bool {
    let sunk = from[2] - to[2];
    let way = (to[0] - from[0]).hypot(to[1] - from[1]).hypot(sunk);
    sunk > 0.0 && sunk >= way * wings.slope * NEARLY
}

pub(crate) fn riding_forbidden() -> io::Result<Vec<Vec<u8>>> {
    crate::social::system_message("SMT_RIDE_PROHIBITED_AREA", &[])
}

impl Visit {
    /// The mount the player rides.
    fn mount(&self) -> Option<&Mount> {
        (self.mount_id != 0)
            .then(|| self.catalog.items.mount(self.mount_skill))
            .flatten()
    }

    fn wings(&self) -> Option<Wings> {
        let wings = self.mount()?.wings?;
        // Cards make the boost cheaper, and nothing else of a flight.
        let share = self.catalog.passive_share(
            self.card_passives(),
            tera_assets::effects::PassivityEffectType::FlightBoostCost,
        );
        Some(Wings {
            boost_cost: wings.boost_cost * share as f32,
            ..wings
        })
    }

    /// The run speed of the mount. In the saddle it counts instead of the rider's own, whatever
    /// class, gear and effects make of that; only the skills of a guild and cards add to it.
    pub(super) fn mount_speed(&self) -> Option<i32> {
        let faster = |passives| self.catalog.passive_mount_speed(passives);
        let more = faster(&self.stat_inputs.guild_passives) + faster(self.card_passives());
        self.mount()
            .map(|mount| mount.speed)
            .filter(|&speed| speed > 0)
            .map(|speed| speed + more)
    }

    /// The speed the player may have. What slows the rider on the ground slows it in the air, and
    /// some food and scenes make it fly faster.
    pub(crate) fn pace(&self, in_the_air: bool) -> f32 {
        let run = self.run_speed();
        match self.mount().and_then(|it| Some((it.speed, it.wings?))) {
            Some((speed, wings)) if in_the_air => {
                let faster = self.stat_sheet().get(Stat::FlightSpeed).max(0.0) as f32;
                wings.speed * faster * run / (speed as f32).max(1.0)
            }
            _ => run,
        }
    }

    /// Whether the player is in the air on its mount.
    pub(crate) fn soaring(&self) -> bool {
        self.flying.soars()
    }

    /// Whether the player is in the air at all: on its mount, fallen off it, or on a Pegasus.
    pub(crate) fn airborne(&self) -> bool {
        self.flying() || self.soaring() || self.falls()
    }

    /// Whether the player has left the saddle in the air and has not come down yet.
    pub(super) fn falls(&self) -> bool {
        self.flying.falls()
    }

    /// Whether the player rides the mount of `skill`.
    pub(crate) fn rides(&self, skill: u32) -> bool {
        self.mount_id != 0 && self.mount_skill == skill
    }

    /// Gets a rider off who lost HP while its session had no room to hear of it.
    pub(super) fn missed_fall_off(&mut self) -> io::Result<Vec<Vec<u8>>> {
        if self.mount_id == 0 {
            return Ok(Vec::new());
        }
        let id = self.character().Id;
        let mut online = self.online.lock();
        let player = online.players.get_mut(&id);
        let missed = player.is_some_and(|player| std::mem::take(&mut player.unseated));
        drop(online);
        if missed {
            self.set_mount(0, 0)
        } else {
            Ok(Vec::new())
        }
    }

    fn footing(&self, at: [f32; 3]) -> Footing {
        footing(self.state.zone, at, LANDS_ABOVE)
    }

    /// Moves the energy of a rider on to now.
    fn settle_energy(&mut self) {
        if let Some(wings) = self.wings() {
            self.flying
                .settle(&wings, self.state.xyz[2], Instant::now());
        }
    }

    /// What the client has to know of a mount the player has just got on.
    pub(super) fn spread_wings(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let Some(mount) = self.mount().copied() else {
            return Ok(Vec::new());
        };
        let mut frames = Vec::new();
        if mount.effect != 0
            && let Some(lasts) = self.catalog.abnormality_duration(mount.effect)
        {
            frames.extend(self.apply_abnormality(mount.effect, lasts)?);
        }
        if let Some(wings) = mount.wings {
            self.settle_energy();
            self.flying.exhausted = false;
            frames.push(self.energy_left(&wings)?);
        }
        Ok(frames)
    }

    /// Ends what came with the mount the player gets off. In the air that is a fall.
    pub(super) fn fold_wings(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let Some(mount) = self.mount().copied() else {
            return Ok(Vec::new());
        };
        self.settle_energy();
        if self.soaring() {
            let top = self.state.xyz[2];
            let height = (top - self.ground_place()[2]).max(0.0);
            let lasts = FALLS_WITHIN + Duration::from_secs_f32(height / FALLS_AT_LEAST);
            self.come_to(State::Falling {
                top,
                until: Instant::now() + lasts,
                stands: false,
            });
        }
        if mount.effect == 0 {
            return Ok(Vec::new());
        }
        self.end_abnormalities(|id| id == mount.effect)
    }

    /// The flight ends in `state`.
    fn come_to(&mut self, state: State) {
        self.settle_energy();
        self.flying.since = Some(Instant::now());
        self.flying.state = state;
        self.flying.empty = None;
        self.flying.exhausted = false;
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.soaring = None;
        }
    }

    /// Whatever carried the player, the server has put it somewhere else, on its feet.
    pub(super) fn stand(&mut self) {
        self.come_to(State::Grounded);
        self.flying.loose = false;
        self.flying.from = None;
    }

    /// Takes the way of a report out of what the player can have gone. A player who is faster
    /// than that is disconnected.
    pub(super) fn go(&mut self, to: [f32; 3], whole: bool) -> io::Result<Option<Leg>> {
        if !self.movement_checks {
            return Ok(None);
        }
        let report = way::Report {
            here: self.state.xyz,
            to,
            whole,
            in_the_air: self.soaring() || (whole && self.wings().is_some()),
            now: Instant::now(),
        };
        let casting = self.combat.active_skill_id().is_some();
        let mut way = std::mem::take(&mut self.way);
        let gone = way.go(report, casting, || self.pace(report.in_the_air));
        self.way = way;
        gone.map(Some).map_err(|far| {
            tracing::warn!(
                character = self.character().Id,
                way = far.way,
                missing = far.missing,
                in_the_air = report.in_the_air,
                "Disconnecting a speed hack"
            );
            io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "disconnected by the speed check",
            )
        })
    }

    /// Pays for the way a winged mount has gone, on the ground as well: flights cut into short
    /// hops are no cheaper.
    fn pay_way(&mut self, to: [f32; 3], leg: Option<Leg>) {
        let Some(wings) = self.wings() else {
            return;
        };
        let now = Instant::now();
        self.settle_energy();
        if let Some(leg) = leg {
            let full = match self.way.pace() {
                (pace, true) => pace / wings.speed.max(1.0),
                (pace, false) => pace / self.mount_speed().unwrap_or(1) as f32,
            };
            self.flying
                .pay(&wings, (self.state.xyz, to), leg, full.max(0.0));
            self.flying.runs_dry(&wings, self.state.xyz[2], now);
        }
        self.flying.boosted = 0.0;
        self.flying.reported = Some(now);
    }

    /// The player says that it walks, rides, swims or falls at `to`. It comes down only where
    /// the ground is, and pays for a fall once.
    pub(super) fn go_by_ground(
        &mut self,
        to: [f32; 3],
        leg: Option<Leg>,
        on_a_floor: bool,
        move_type: i32,
    ) -> io::Result<Vec<Vec<u8>>> {
        self.pay_way(to, leg);
        let swims = movement::is_swimming(move_type);
        let stands = !movement::is_fall(move_type);
        match self.flying.state {
            State::Grounded => {
                if self.flying.spent > 0.0 || self.flying.loose {
                    self.flying.loose = !on_a_floor && hangs(self.footing(to));
                }
                Ok(Vec::new())
            }
            State::Soaring(_) if stands => {
                let below = self.footing(to);
                if swims || below != Footing::Air {
                    self.come_to(State::Grounded);
                    // Only the client knows where water is, so nothing is gained by saying so.
                    self.flying.loose = hangs(below);
                }
                Ok(Vec::new())
            }
            State::Falling { top, until, .. } => {
                let below = self.footing(to);
                self.flying.state = State::Falling {
                    top,
                    until,
                    stands: stands && below == Footing::Void,
                };
                let lands = matches!(below, Footing::Ground | Footing::Unknown);
                if !swims && !(stands && lands) {
                    return Ok(Vec::new());
                }
                self.come_to(State::Grounded);
                self.falling_from = None;
                // Water breaks a fall. The server does not know where any is.
                if swims {
                    return Ok(Vec::new());
                }
                self.pay_fall(top - to[2])
            }
            State::Soaring(_) => Ok(Vec::new()),
        }
    }

    /// A player who fell off its mount and stands on the ground has come down before it does
    /// anything else.
    pub(crate) fn settle_fall(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let at = self.state.xyz;
        let State::Falling { top, .. } = self.flying.state else {
            return Ok(Vec::new());
        };
        if self.footing(at) != Footing::Ground {
            return Ok(Vec::new());
        }
        self.come_to(State::Grounded);
        self.falling_from = None;
        self.pay_fall(top - at[2])
    }

    /// Puts a player who has not come down by itself on the ground, where the fall costs what
    /// it would have.
    fn put_down(&mut self, top: f32, stands: bool) -> io::Result<Vec<Vec<u8>>> {
        let here = self.state.xyz;
        let place = if stands { here } else { self.ground_place() };
        self.stand();
        let mut frames = Vec::new();
        if place != here {
            frames.push(self.move_at_once(place)?);
        }
        frames.extend(self.pay_fall(top - place[2])?);
        Ok(frames)
    }

    fn energy_left(&mut self, wings: &Wings) -> io::Result<Vec<u8>> {
        self.flying.told = Some(Instant::now());
        S_PLAYER_CHANGE_FLIGHT_ENERGY {
            Energy: (wings.energy - self.flying.spent).max(0.0),
        }
        .encode()
    }

    /// Follows the client through the air: whether the player is where it says, and what the
    /// client hears. A report does not count without a mount that flies, or on the way up
    /// without energy. Nobody lands who has not taken off, or far above the ground.
    pub(super) fn soar(&mut self, xyz: [f32; 3], kind: i32) -> io::Result<(bool, Vec<Vec<u8>>)> {
        let Some(wings) = self.wings() else {
            return Ok((false, Vec::new()));
        };
        let grounded = !self.soaring();
        if self.vitals().hp <= 0
            || self.reacting().is_some()
            || self.falls()
            || (kind == LANDING && grounded)
        {
            return Ok((false, Vec::new()));
        }
        self.settle_energy();
        let from = self.state.xyz;
        let below = (kind == LANDING).then(|| self.footing(xyz));
        let lands = below.is_some_and(|below| below != Footing::Air);
        let empty = |flying: &Flying| flying.spent >= wings.energy;
        if empty(&self.flying) && (grounded || (xyz[2] > from[2] && !lands)) {
            return Ok((false, self.exhaust(&wings)?));
        }
        let leg = self.go(xyz, true)?;
        self.pay_way(xyz, leg);
        if empty(&self.flying) && xyz[2] > from[2] && !lands {
            return Ok((false, self.exhaust(&wings)?));
        }
        if xyz[2] > self.flying.ceiling(&wings, Instant::now()) && !lands {
            // No mount stays up that long.
            return Ok((false, self.set_mount(0, 0)?));
        }
        if lands {
            self.come_to(State::Grounded);
            self.flying.loose = below == Some(Footing::Void);
            return Ok((true, Vec::new()));
        }
        // Down is what goes down, whatever the client calls it.
        let kind = match (kind, self.flying.state) {
            (LANDING, State::Soaring(kind)) => kind,
            (DESCENT, _) if !goes_down(&wings, from, xyz) => LEVEL,
            _ => kind,
        };
        self.flying.state = State::Soaring(kind);
        if !grounded {
            return Ok((true, Vec::new()));
        }
        if !self.flying.loose || self.flying.from.is_none() {
            self.flying.from = Some(from);
        }
        Ok((true, vec![self.energy_left(&wings)?]))
    }

    /// Gives a rider energy, or takes some if it is less than nothing. One whose energy had ended
    /// flies on.
    pub(crate) fn feed_wings(&mut self, energy: f32) -> io::Result<Vec<Vec<u8>>> {
        let Some(wings) = self.wings() else {
            return Ok(Vec::new());
        };
        self.settle_energy();
        self.flying.spent = (self.flying.spent - energy).max(0.0);
        self.flying
            .runs_dry(&wings, self.state.xyz[2], Instant::now());
        if self.flying.spent < wings.energy {
            self.flying.empty = None;
            self.flying.exhausted = false;
        }
        Ok(vec![self.energy_left(&wings)?])
    }

    /// Shows the player's flight to everyone near, also to those it only now comes near.
    pub(super) fn show_soaring(&self, flight: Vec<u8>) -> io::Result<()> {
        let id = self.character().Id;
        {
            let mut online = self.online.lock();
            online.reconcile(id, false)?;
            if let Some(player) = online.players.get_mut(&id).filter(|_| self.soaring()) {
                player.soaring = Some(flight.clone());
            }
        }
        self.broadcast_space_except(&flight);
        Ok(())
    }

    /// Gets a rider off its mount where riding is forbidden. Whoever is in the air there lands
    /// first.
    pub(crate) fn mind_riding(&mut self) -> io::Result<Vec<Vec<u8>>> {
        if self.mount_id == 0 || self.airborne() || self.may_ride() {
            return Ok(Vec::new());
        }
        let mut frames = self.set_mount(0, 0)?;
        frames.extend(riding_forbidden()?);
        Ok(frames)
    }

    pub(crate) fn may_ride(&self) -> bool {
        let (zone, xyz) = self.location();
        tera_assets::may_ride(zone, xyz)
    }

    fn exhaust(&mut self, wings: &Wings) -> io::Result<Vec<Vec<u8>>> {
        self.flying.exhausted = true;
        Ok(vec![
            self.energy_left(wings)?,
            frame(opcode::S_CANT_FLY_ANYMORE, &[])?,
        ])
    }

    /// When the flight needs attention next, whether or not the client reports: its energy
    /// changes, a mount without any has to be lower, or a fall has to be over.
    pub(crate) fn energy_deadline(&self) -> Option<Instant> {
        /// Later than the moment itself by more than a height is rounded.
        const JUST_AFTER: Duration = Duration::from_millis(10);
        let flying = &self.flying;
        if let State::Falling { until, .. } = flying.state {
            return Some(until);
        }
        let wings = self.wings()?;
        let beat = flying.told.or(flying.since)? + BEAT;
        match flying.state {
            State::Soaring(_) if flying.exhausted => {
                let (height, since) = flying.empty?;
                let above = (height - self.state.xyz[2]).max(0.0);
                let lasts = above / (wings.sinks * NEARLY).max(1.0);
                Some(since + GRACE + Duration::from_secs_f32(lasts) + JUST_AFTER)
            }
            State::Soaring(_) => Some(beat),
            _ => (flying.spent > 0.0 && !flying.loose).then_some(beat),
        }
    }

    /// Does what [`Visit::energy_deadline`] waited for.
    pub(crate) fn beat_wings(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let now = Instant::now();
        if let State::Falling { top, until, stands } = self.flying.state {
            return if now < until {
                Ok(Vec::new())
            } else {
                self.put_down(top, stands)
            };
        }
        let Some(wings) = self.wings() else {
            return Ok(Vec::new());
        };
        self.settle_energy();
        if self.flying.empty.is_none() {
            return Ok(vec![self.energy_left(&wings)?]);
        }
        if self.state.xyz[2] > self.flying.ceiling(&wings, now) {
            return self.set_mount(0, 0);
        }
        if self.flying.exhausted {
            return Ok(Vec::new());
        }
        self.exhaust(&wings)
    }

    /// Where a player who dies or leaves the world is found: on the ground below, when it is in
    /// the air. Where no ground is known, over a chasm or without the map's terrain, or where
    /// nobody could walk away from it, on a roof, that is the place at which it took off, so
    /// nobody hangs in the air or sits up there.
    pub(crate) fn ground_place(&self) -> [f32; 3] {
        use crate::game::terrain::{ground_below, walk_reachable};
        let (zone, [x, y, z]) = (self.state.zone, self.state.xyz);
        if let Some(landing) = self.jump_landing() {
            return landing;
        }
        if !self.soaring() && !self.falls() {
            return [x, y, z];
        }
        let below = ground_below(zone, [x, y, z]).map(|ground| [x, y, ground]);
        let leads_away = |&[x, y, z]: &[f32; 3]| {
            let mut ways = (0..8).map(|way| (way as f32 * std::f32::consts::FRAC_PI_4).sin_cos());
            ways.any(|(sin, cos)| {
                let away = [x + WAY_OUT * cos, y + WAY_OUT * sin, z];
                // A slope ends higher or lower than it began.
                let end = walk_reachable(zone, [x, y, z], away, true).end;
                (end[0] - away[0]).hypot(end[1] - away[1]) < 1.0
            })
        };
        below
            .filter(leads_away)
            .or(self.flying.from)
            .unwrap_or([x, y, z])
    }

    /// What is left of `hp` once a player who leaves the world while it falls off its mount has
    /// come down. That alone never kills it.
    pub(crate) fn hp_after_fall(&self, hp: i64, max_hp: i64) -> i64 {
        let State::Falling { top, .. } = self.flying.state else {
            return hp;
        };
        if hp <= 0 || self.carries(tera_assets::effects::AbnormalityEffectType::FallImmunity) {
            return hp;
        }
        (hp - movement::fall_cost(top - self.ground_place()[2], max_hp)).max(1)
    }
}

/// What tests look at.
#[cfg(test)]
impl Visit {
    pub(crate) fn flying_is_over(&self) -> bool {
        self.flying.empty.is_some()
    }

    pub(crate) fn energy_spent(&self) -> f32 {
        self.flying.spent
    }

    pub(crate) fn flying_from(&self) -> Option<[f32; 3]> {
        self.flying.from
    }
}
