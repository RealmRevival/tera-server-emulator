// SPDX-License-Identifier: AGPL-3.0-only
//! The Pegasus flight a player is on.

use tokio::time::Instant;

use super::*;

/// A flight under way. The fare is paid and the landing saved when it starts.
#[derive(Clone, Copy)]
pub(crate) struct Flight {
    /// `PegasusPaths` path and `PegasusData` mount of the client.
    pub(crate) path: i32,
    pub(crate) pegasus: i32,
    /// Index of the running stage.
    pub(crate) stage: usize,
    /// When the stage began; `None` while the map of a second stage loads.
    pub(crate) started: Option<Instant>,
    /// When the viewers hear of it next.
    pub(crate) next_sync: Option<Instant>,
    /// Where the flight ends, and where a player who leaves in between is saved.
    pub(crate) landing: (i32, [f32; 3], i16),
}

impl Visit {
    pub(crate) fn flying(&self) -> bool {
        self.flight.is_some()
    }

    pub(crate) fn flight_deadline(&self) -> Option<Instant> {
        self.flight.as_ref()?.next_sync
    }

    /// Moves the player along the flight and shows who comes into view.
    pub(crate) fn fly_to(&mut self, xyz: [f32; 3], heading: i16) -> io::Result<()> {
        self.set_action_position(xyz, heading);
        self.online.lock().reconcile(self.character().Id, false)
    }

    /// Ends the flight at the player's position.
    pub(crate) fn touch_down(&mut self) {
        self.flight = None;
        self.fall_recall_at = None;
        self.fall_last = None;
        // The way of the flight is no run.
        let _ = self.speed_check.flush(|| 0.0);
        self.landed = true;
    }

    /// The position before a location report. The first one after a landing counts as an arrival,
    /// so that the territories at the landing notice the player.
    pub(crate) fn previous_location(&mut self) -> Option<(i32, [f32; 3])> {
        (!std::mem::take(&mut self.landed)).then(|| self.location())
    }
}
