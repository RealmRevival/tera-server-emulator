// SPDX-License-Identifier: AGPL-3.0-only
//! Riding, and the energy of a mount that flies.
//!
//! The client moves its rider through the air by itself and lets it take off only with energy
//! left, which it learns from the server alone. The server works the energy out from the time
//! spent in the air and on the ground, and how far the rider can have come from the time as
//! well; the client never tells it either.

use tera_datacenter::{Mount, Wings};
use tokio::time::Instant;

use super::*;

/// Kinds of flying in `C_PLAYER_FLYING_LOCATION`: level, with a boost, on the way down, and
/// landing.
const LEVEL: i32 = 1;
const BOOST: i32 = 4;
const DESCENT: i32 = 7;
const LANDING: i32 = 8;
/// How often the client hears of its energy while that changes.
const BEAT: Duration = Duration::from_secs(1);
/// Emulator choices. How much faster than its mount a rider may seem, as for runners, and in
/// level flight, where some mounts are faster than on the ground.
const TOLERANCE: f32 = 1.1;
const LEVEL_TOLERANCE: f32 = 1.3;
/// So many seconds of the highest speed can come at once, after messages that were late.
const SAVED_UP: f32 = 2.0;
/// Whoever is put back three times within ten seconds is disconnected, like a runner who is too
/// fast. Reports that were on their way when it was put back count as one.
const PUT_BACK: u32 = 3;
const PUT_BACK_WITHIN: Duration = Duration::from_secs(10);
const PUT_BACK_ONCE: Duration = Duration::from_secs(1);
/// Without energy a mount glides so far for each unit of height it loses, and this far more. In
/// the client it sinks by 30 degrees at least, which is 1.7.
const GLIDE: f32 = 2.5;
const GLIDE_MORE: f32 = 500.0;
/// How far a player must be able to walk away from the place below it, or it is a roof.
const WAY_OUT: f32 = 300.0;

/// The energy of a rider for flying, and how far it can be. Both outlast the mount.
#[derive(Clone, Copy, Default)]
pub(crate) struct Flying {
    /// Spent energy, as it was at `since`.
    spent: f32,
    since: Option<Instant>,
    /// When the client heard of its energy last.
    told: Option<Instant>,
    /// How the rider flies now; `None` on the ground.
    kind: Option<i32>,
    /// The client knows that nothing is left.
    exhausted: bool,
    /// The height at which the energy ended, and the way over ground since then.
    glide: Option<(f32, f32)>,
    /// How far the rider can have come, as it was at `way_since`.
    way: f32,
    way_since: Option<Instant>,
    /// How often it was put back, since when, and when last.
    put_back: Option<(u32, Instant, Instant)>,
    /// Where the rider took off.
    from: [f32; 3],
    /// It left the saddle in the air and has not come down yet.
    falls: bool,
}

impl Flying {
    /// Moves the energy on to `now`.
    fn settle(&mut self, wings: &Wings, now: Instant) {
        let seconds = self
            .since
            .replace(now)
            .map_or(0.0, |since| now.duration_since(since).as_secs_f32());
        let cost = match self.kind {
            None => -wings.recovery,
            Some(DESCENT) => wings.descent_cost,
            Some(BOOST) => wings.cost + wings.boost_cost,
            Some(_) => wings.cost,
        };
        self.spent = (self.spent + cost * seconds).clamp(0.0, wings.energy);
    }

    /// Moves the way it can have come on to `now`, at `speed` on the ground.
    fn go_on(&mut self, mount: &Mount, wings: &Wings, speed: f32, now: Instant) {
        let most = wings.speed * SAVED_UP;
        let Some(since) = self.way_since.replace(now) else {
            self.way = most;
            return;
        };
        let speed = match self.kind {
            None => speed * TOLERANCE,
            Some(BOOST | DESCENT) => wings.speed * TOLERANCE,
            Some(_) => mount.speed as f32 * LEVEL_TOLERANCE,
        };
        let seconds = now.duration_since(since).as_secs_f32();
        self.way = (self.way + speed * seconds).min(most);
    }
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
        self.mount()?.wings
    }

    /// The run speed of the mount. In the saddle it counts instead of the rider's own, whatever
    /// class, gear and effects make of that; only the skills of a guild add to it.
    pub(super) fn mount_speed(&self) -> Option<i32> {
        let guild = &self.stat_inputs.guild_passives;
        self.mount()
            .map(|mount| mount.speed)
            .filter(|&speed| speed > 0)
            .map(|speed| speed + self.catalog.passive_mount_speed(guild))
    }

    /// Whether the player is in the air on its mount.
    pub(crate) fn soaring(&self) -> bool {
        self.flying.kind.is_some()
    }

    /// Whether the player is in the air at all: on its mount, fallen off it, or on a Pegasus.
    pub(crate) fn airborne(&self) -> bool {
        self.flying() || self.soaring() || self.flying.falls
    }

    /// Whether the player rides the mount of `skill`.
    pub(crate) fn rides(&self, skill: u32) -> bool {
        self.mount_id != 0 && self.mount_skill == skill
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
            self.flying.settle(&wings, Instant::now());
            self.flying.exhausted = false;
            frames.push(self.energy_left(&wings)?);
        }
        Ok(frames)
    }

    /// Ends what came with the mount the player gets off.
    pub(super) fn fold_wings(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let Some(mount) = self.mount().copied() else {
            return Ok(Vec::new());
        };
        if let Some(wings) = mount.wings {
            self.flying.settle(&wings, Instant::now());
        }
        self.flying.falls |= self.soaring();
        self.touch_ground(self.state.xyz);
        if mount.effect == 0 {
            return Ok(Vec::new());
        }
        self.end_abnormalities(|id| id == mount.effect)
    }

    /// The flight, if there was one, ends at `at`.
    fn touch_ground(&mut self, at: [f32; 3]) {
        if let Some(wings) = self.wings().filter(|_| self.soaring()) {
            self.flying.settle(&wings, Instant::now());
        }
        if self.flying.kind.take().is_none() {
            return;
        }
        self.flying.exhausted = false;
        self.flying.glide = None;
        // The way through the air is no run, but the runs before and after it stay one.
        if self.movement_checks {
            self.speed_check.land(at, Instant::now());
        }
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.soaring = None;
        }
    }

    /// The player walks, rides or falls to `to`: whatever its client said last, it does not fly.
    pub(super) fn go_by_ground(&mut self, to: [f32; 3], falling: bool) {
        let from = self.state.xyz;
        self.touch_ground(from);
        self.flying.falls &= falling;
        if let Some((mount, wings)) = self.mount().and_then(|it| Some((*it, it.wings?))) {
            // What it goes on the ground it cannot fly in the same time.
            let speed = self.run_speed();
            self.flying.go_on(&mount, &wings, speed, Instant::now());
            let went = (to[0] - from[0]).hypot(to[1] - from[1]);
            self.flying.way = (self.flying.way - went).max(0.0);
        }
    }

    /// Whatever carried the player, it stands somewhere else now.
    pub(super) fn stand(&mut self) {
        self.flying.falls = false;
    }

    fn energy_left(&mut self, wings: &Wings) -> io::Result<Vec<u8>> {
        self.flying.told = Some(Instant::now());
        S_PLAYER_CHANGE_FLIGHT_ENERGY {
            Energy: wings.energy - self.flying.spent,
        }
        .encode()
    }

    /// Follows the client through the air: whether the player is where it says, and what the
    /// client hears. A report does not count without a mount that flies, on the way up without
    /// energy, or farther away than the mount can be. Nobody lands who has not taken off.
    pub(super) fn soar(&mut self, xyz: [f32; 3], kind: i32) -> io::Result<(bool, Vec<Vec<u8>>)> {
        let refused = Ok((false, Vec::new()));
        let Some((mount, wings)) = self.mount().and_then(|it| Some((*it, it.wings?))) else {
            return refused;
        };
        if self.vitals().hp <= 0
            || self.reacting().is_some()
            || (kind == LANDING && !self.soaring())
        {
            return refused;
        }
        let now = Instant::now();
        let from = self.state.xyz;
        self.flying.settle(&wings, now);
        let empty = self.flying.spent >= wings.energy;
        let rises = xyz[2] > from[2];
        if empty && (rises || ![DESCENT, LANDING].contains(&kind)) {
            return Ok((false, self.exhaust(&wings)?));
        }
        let over_ground = (xyz[0] - from[0]).hypot(xyz[1] - from[1]);
        let speed = self.run_speed();
        self.flying.go_on(&mount, &wings, speed, now);
        if self.movement_checks {
            let away = over_ground.hypot(xyz[2] - from[2]);
            if away > self.flying.way {
                return Ok((false, self.put_back(away, now)?));
            }
            self.flying.way -= away;
        }
        if empty {
            let (height, way) = self.flying.glide.get_or_insert((from[2], 0.0));
            *way += over_ground;
            if *way > GLIDE_MORE + GLIDE * (*height - xyz[2]) {
                // No mount glides that far.
                return Ok((false, self.set_mount(0, 0)?));
            }
        }
        if kind == LANDING {
            self.touch_ground(xyz);
            return Ok((true, Vec::new()));
        }
        let took_off = self.flying.kind.is_none();
        // Down is what goes down, whatever the client calls it.
        let sinks = xyz[2] < from[2];
        let kind = if kind == DESCENT && !sinks {
            LEVEL
        } else {
            kind
        };
        self.flying.kind = Some(kind);
        if !took_off {
            return Ok((true, Vec::new()));
        }
        self.flying.from = from;
        Ok((true, vec![self.energy_left(&wings)?]))
    }

    /// Puts a flier who is farther away than its mount can be back where it was.
    fn put_back(&mut self, away: f32, now: Instant) -> io::Result<Vec<Vec<u8>>> {
        let character = self.character().Id;
        let (times, first) = match self.flying.put_back {
            Some((_, _, last)) if now.duration_since(last) < PUT_BACK_ONCE => return Ok(Vec::new()),
            Some((times, first, _)) if now.duration_since(first) < PUT_BACK_WITHIN => {
                (times + 1, first)
            }
            _ => (1, now),
        };
        self.flying.put_back = Some((times, first, now));
        tracing::info!(character, away, "Flight farther than the mount can be");
        if times >= PUT_BACK {
            tracing::warn!(character, "Disconnecting a flight hack");
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "disconnected by the speed check",
            ));
        }
        let [x, y, z] = self.state.xyz;
        let back = S_INSTANT_MOVE {
            GameId: self.game_id(),
            X: x,
            Y: y,
            Z: z,
            Heading: self.state.heading,
        };
        Ok(vec![back.encode()?])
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

    /// When the client hears of its energy next: not on a mount without wings, and not once
    /// everything is back.
    pub(crate) fn energy_deadline(&self) -> Option<Instant> {
        self.wings()?;
        let changes = if self.soaring() {
            !self.flying.exhausted
        } else {
            self.flying.spent > 0.0
        };
        changes.then_some(self.flying.told.or(self.flying.since)? + BEAT)
    }

    /// Tells the client what is left. Without any the mount only glides down.
    pub(crate) fn beat_wings(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let Some(wings) = self.wings() else {
            return Ok(Vec::new());
        };
        self.flying.settle(&wings, Instant::now());
        if self.soaring() && self.flying.spent >= wings.energy {
            return self.exhaust(&wings);
        }
        Ok(vec![self.energy_left(&wings)?])
    }

    /// Where a player who dies or leaves the world is found: on the ground below, when it is in
    /// the air. Where no ground is known, over a chasm or without the map's terrain, or where
    /// nobody could walk away from it, on a roof, that is the place at which it took off, so
    /// nobody hangs in the air or sits up there.
    pub(crate) fn ground_place(&self) -> [f32; 3] {
        use crate::game::terrain::{ground_below, walk_reachable};
        let (zone, [x, y, z]) = (self.state.zone, self.state.xyz);
        if !self.soaring() && !self.flying.falls {
            return [x, y, z];
        }
        let below = ground_below(zone, [x, y, z]).map(|ground| [x, y, ground]);
        let leads_away = |&[x, y, z]: &[f32; 3]| {
            let mut ways = (0..8).map(|way| (way as f32 * std::f32::consts::FRAC_PI_4).sin_cos());
            ways.any(|(sin, cos)| {
                let away = [x + WAY_OUT * cos, y + WAY_OUT * sin, z];
                walk_reachable(zone, [x, y, z], away, true).reached
            })
        };
        below.filter(leads_away).unwrap_or(self.flying.from)
    }

    /// What is left of `hp` once a player who leaves the world while it falls off its mount has
    /// come down. That alone never kills it.
    pub(crate) fn hp_after_fall(&self, hp: i64, max_hp: i64) -> i64 {
        if !self.flying.falls || hp <= 0 {
            return hp;
        }
        let height = self.state.xyz[2] - self.ground_place()[2];
        (hp - movement::fall_cost(height, max_hp)).max(1)
    }
}
