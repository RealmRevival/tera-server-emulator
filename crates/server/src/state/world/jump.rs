// SPDX-License-Identifier: AGPL-3.0-only
//! Jumps off a jump gear.
//!
//! The client flies its player along an arc and tells how far it is; the server knows the gear,
//! so it needs none of that: it works out the place itself and lets nobody land before its time.
//! Whoever jumps is in flight like the rider of a Pegasus: nothing hurts it, and it does nothing.

use tera_assets::JumpGear;
use tokio::time::Instant;

use super::*;

/// Emulator choices. A client that has not landed so long after its time is put down.
const LANDS_WITHIN: Duration = Duration::from_secs(5);
/// Clocks differ: so much of the time in the air is enough.
const NEARLY: f32 = 0.9;
/// The server knows where a player was up to a second ago; so far beside a gear it may stand.
const SEEN_LATE: f32 = 1.0;

/// A jump under way.
#[derive(Clone, Copy)]
pub(crate) struct Jump {
    pub(crate) gear: &'static JumpGear,
    from: [f32; 3],
    began: Instant,
}

impl Jump {
    /// The share of the way through the air that is done after `elapsed`.
    fn share(&self, elapsed: Duration) -> f32 {
        let standby = Duration::from_millis(self.gear.standby_ms.into());
        let air = Duration::from_millis(self.gear.jump_ms.into());
        let flown = elapsed.saturating_sub(standby).as_secs_f32();
        (flown / air.as_secs_f32().max(0.001)).min(1.0)
    }

    /// The place over which the player is. The arc above it is for the eyes of the client alone.
    fn place(&self, now: Instant) -> [f32; 3] {
        let share = self.share(now.duration_since(self.began));
        let to = self.gear.landing;
        std::array::from_fn(|axis| self.from[axis] + (to[axis] - self.from[axis]) * share)
    }

    fn deadline(&self) -> Instant {
        let gear = self.gear;
        let lasts = u64::from(gear.standby_ms + gear.jump_ms + gear.landing_ms);
        self.began + Duration::from_millis(lasts) + LANDS_WITHIN
    }
}

impl Visit {
    /// Whether the player stands on `gear`.
    pub(crate) fn stands_on(&self, gear: &JumpGear) -> bool {
        gear.reaches(self.state.xyz, self.pace(false) * SEEN_LATE)
    }

    /// Throws the player off `gear`.
    pub(crate) fn jump_off(&mut self, gear: &'static JumpGear) {
        self.jump = Some(Jump {
            gear,
            from: self.state.xyz,
            began: Instant::now(),
        });
        self.publish_flying(true);
    }

    pub(crate) fn jumping(&self) -> bool {
        self.jump.is_some()
    }

    /// Where the jump the player is in ends. Whoever leaves the world meanwhile is found there.
    pub(super) fn jump_landing(&self) -> Option<[f32; 3]> {
        Some(self.jump.as_ref()?.gear.landing)
    }

    /// When a player who has not landed by itself is put down: at once when it has died.
    pub(crate) fn jump_deadline(&self) -> Option<Instant> {
        let deadline = self.jump.as_ref()?.deadline();
        Some(if self.vitals().hp > 0 {
            deadline
        } else {
            Instant::now()
        })
    }

    /// Moves the player along its jump. `None` when it is in none.
    pub(crate) fn follow_jump(&mut self) -> io::Result<Option<&'static JumpGear>> {
        let Some(jump) = self.jump else {
            return Ok(None);
        };
        self.fly_to(jump.place(Instant::now()), self.state.heading)?;
        Ok(Some(jump.gear))
    }

    /// The client says that the player has landed. Returns the gear unless that cannot be yet.
    pub(crate) fn land_jump(&mut self, heading: i16) -> io::Result<Option<&'static JumpGear>> {
        let Some(jump) = self.jump else {
            return Ok(None);
        };
        let gear = jump.gear;
        let least = Duration::from_millis(u64::from(gear.standby_ms + gear.jump_ms));
        if jump.began.elapsed() < least.mul_f32(NEARLY) {
            return Ok(None);
        }
        self.fly_to(gear.landing, heading)?;
        self.jump = None;
        self.touch_down();
        // The client is there already, unlike after a move of the server.
        self.way.arrived(Some(gear.landing));
        Ok(Some(gear))
    }

    /// Puts a player down whose client has not said that it landed.
    pub(crate) fn end_jump(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let Some(jump) = self.jump.take() else {
            return Ok(Vec::new());
        };
        self.touch_down();
        let frames = vec![self.move_at_once(jump.gear.landing)?];
        self.online.lock().reconcile(self.character().Id, false)?;
        Ok(frames)
    }
}
