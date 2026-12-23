// SPDX-License-Identifier: AGPL-3.0-only
//! Riding, and the energy of a mount that flies.
//!
//! The client moves its rider through the air by itself and lets it take off only with energy
//! left, which it learns from the server alone. The server works the energy out from the time
//! spent in the air and on the ground; the client never tells it.

use tera_datacenter::{Mount, Wings};
use tokio::time::Instant;

use super::*;

/// Kinds of flying in `C_PLAYER_FLYING_LOCATION`: with a boost, on the way down, and landing.
const BOOST: i32 = 4;
const DESCENT: i32 = 7;
const LANDING: i32 = 8;
/// How often the client hears of its energy while that changes.
const BEAT: Duration = Duration::from_secs(1);
/// An emulator choice: a report may be this much farther away than the mount flies, for the
/// time the messages take.
const SLACK: f32 = 400.0;

/// The energy of a rider for flying. It outlasts the mount.
#[derive(Clone, Copy, Default)]
pub(crate) struct Flying {
    /// Spent energy, as it was at `since`.
    spent: f32,
    since: Option<Instant>,
    /// How the rider flies now; `None` on the ground.
    kind: Option<i32>,
    /// When the last report of the way counted, on the ground or in the air.
    reported: Option<Instant>,
    /// The client knows that nothing is left.
    exhausted: bool,
    /// Where the rider took off.
    from: [f32; 3],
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

    /// Whether the player is in the air at all: on its mount or on a Pegasus.
    pub(crate) fn airborne(&self) -> bool {
        self.flying() || self.soaring()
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
        self.touch_ground();
        if mount.effect == 0 {
            return Ok(Vec::new());
        }
        self.end_abnormalities(|id| id == mount.effect)
    }

    /// The player walks, rides or falls: whatever its client said last, it does not fly.
    pub(super) fn touch_ground(&mut self) {
        self.flying.reported = Some(Instant::now());
        if let Some(wings) = self.wings().filter(|_| self.soaring()) {
            self.flying.settle(&wings, Instant::now());
            self.flying.exhausted = false;
        }
        if self.flying.kind.take().is_some() {
            self.publish_flying(self.flight.is_some());
            if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
                player.soaring = None;
            }
        }
    }

    fn energy_left(&self, wings: &Wings) -> io::Result<Vec<u8>> {
        S_PLAYER_CHANGE_FLIGHT_ENERGY {
            Energy: wings.energy - self.flying.spent,
        }
        .encode()
    }

    /// Follows the client through the air: whether the player is where it says, and what the
    /// client hears. A report does not count without a mount that flies, on the way up without
    /// energy, or farther away than a mount can be.
    pub(super) fn soar(&mut self, xyz: [f32; 3], kind: i32) -> io::Result<(bool, Vec<Vec<u8>>)> {
        let refused = Ok((false, Vec::new()));
        let Some(wings) = self.wings() else {
            return refused;
        };
        if self.vitals().hp <= 0 || self.reacting().is_some() {
            return refused;
        }
        let now = Instant::now();
        let from = self.state.xyz;
        // Reports come about once a second, on foot before the take-off as well. The longer the
        // last one that counted is ago, the farther the mount can be, so nobody whose messages
        // were late is left behind for good.
        let since = self.flying.reported.unwrap_or(now);
        let seconds = now.duration_since(since).as_secs_f32().max(1.0);
        let away = (0..3).map(|axis| (xyz[axis] - from[axis]).powi(2));
        let away = away.sum::<f32>().sqrt();
        if away > wings.speed * seconds + SLACK {
            tracing::info!(
                character = self.character().Id,
                away,
                "Flight report too far from the server position"
            );
            return refused;
        }
        self.flying.reported = Some(now);
        self.flying.settle(&wings, now);
        let sinks = [DESCENT, LANDING].contains(&kind);
        if self.flying.spent >= wings.energy && !(sinks && xyz[2] <= from[2]) {
            return Ok((false, self.exhaust(&wings)?));
        }
        let took_off = self.flying.kind.is_none();
        let mut frames = Vec::new();
        if kind == LANDING {
            self.touch_ground();
        } else {
            self.flying.kind = Some(kind);
            if took_off {
                self.flying.from = from;
                self.publish_flying(true);
                frames.push(self.energy_left(&wings)?);
            }
        }
        Ok((true, frames))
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
        changes.then_some(self.flying.since? + BEAT)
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
    /// the air. Where no ground is known, over a chasm or without the map's terrain, that is the
    /// place at which it took off, so nobody hangs in the air.
    pub(crate) fn ground_place(&self) -> [f32; 3] {
        let [x, y, z] = self.state.xyz;
        if !self.soaring() {
            return [x, y, z];
        }
        crate::game::terrain::ground_below(self.state.zone, [x, y, z])
            .map_or(self.flying.from, |ground| [x, y, ground])
    }
}
