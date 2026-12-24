// SPDX-License-Identifier: AGPL-3.0-only
//! The Pegasus flight a player is on.

use tokio::time::Instant;

use super::*;
use crate::followers::FollowerKind;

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
    /// Whether the player is on a Pegasus or in the jump off a jump gear.
    pub(crate) fn flying(&self) -> bool {
        self.flight.is_some() || self.jumping()
    }

    /// When the flight needs attention next: at once when its rider has died.
    pub(crate) fn flight_deadline(&self) -> Option<Instant> {
        let next = self.flight.as_ref()?.next_sync?;
        Some(if self.vitals().hp > 0 {
            next
        } else {
            Instant::now()
        })
    }

    pub(crate) fn take_off(&mut self, flight: Flight) {
        self.flight = Some(flight);
        self.publish_flying(true);
    }

    pub(super) fn publish_flying(&self, flying: bool) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.flying = flying;
        }
    }

    /// Moves the player along the flight and shows who comes into view.
    pub(crate) fn fly_to(&mut self, xyz: [f32; 3], heading: i16) -> io::Result<()> {
        self.set_action_position(xyz, heading);
        self.online.lock().reconcile(self.character().Id, false)
    }

    /// Ends the flight at the player's position.
    pub(crate) fn touch_down(&mut self) {
        self.flight = None;
        self.publish_flying(false);
        self.fall_recall_at = None;
        self.fall_last = None;
        // The way of the flight is no run.
        self.way.arrived(None);
        self.landed = true;
    }

    /// Brings the companion and an escorted NPC to the landing: they cannot follow a flight on
    /// foot.
    pub(crate) fn fetch_followers(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let (_, xyz) = self.location();
        let mut frames = Vec::new();
        for mut follower in self.followers() {
            follower.put(xyz);
            // Leaving and coming back shows it at the new place to everyone.
            frames.extend(self.set_follower(follower.kind(), None)?);
            frames.extend(self.set_follower(follower.kind(), Some(follower))?);
        }
        Ok(frames)
    }

    /// Puts the companion at `xyz`, where nobody sees it walk to.
    pub(crate) fn put_companion(&mut self, xyz: [f32; 3]) -> io::Result<Vec<Vec<u8>>> {
        let all = self.followers().into_iter();
        let mut companion = all.filter(|one| one.kind() == FollowerKind::Companion);
        let Some(mut companion) = companion.next() else {
            return Ok(Vec::new());
        };
        companion.put(xyz);
        let mut frames = self.set_follower(FollowerKind::Companion, None)?;
        frames.extend(self.set_follower(FollowerKind::Companion, Some(companion))?);
        Ok(frames)
    }

    /// The position before a location report. The first one after a landing counts as an arrival,
    /// so that the territories at the landing notice the player.
    pub(crate) fn previous_location(&mut self) -> Option<(i32, [f32; 3])> {
        (!std::mem::take(&mut self.landed)).then(|| self.location())
    }
}
