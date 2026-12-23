// SPDX-License-Identifier: AGPL-3.0-only
//! A delayed cast owns its effects until it actually starts. Only then may
//! impacts and the matching end notification outlive the casting action.

use super::{CombatState, PendingHit};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::Instant;

pub(in crate::game) fn next_projectile_id() -> u64 {
    // Everybody in a space shares the same stream of spawn and end packets.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    0x0002_0000_0000_0000 | NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) struct Launch {
    pub action_id: u32,
    pub at: Instant,
    pub frame: Vec<u8>,
    pub impacts: Vec<PendingHit>,
}

pub(super) struct Flight {
    pub launch: Option<Launch>,
    pub end_at: Instant,
    pub end_frame: Vec<u8>,
}

impl Flight {
    pub fn deadline(&self) -> Instant {
        self.launch.as_ref().map_or(self.end_at, |start| start.at)
    }
}

impl CombatState {
    pub(super) fn advance_flights(&mut self, now: Instant, active: Option<u32>) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        self.flights.retain_mut(|flight| {
            if let Some(start) = &flight.launch {
                if active != Some(start.action_id) {
                    return false;
                }
                if start.at > now {
                    return true;
                }
                let launch = flight.launch.take().unwrap();
                frames.push(launch.frame);
                self.pending_hits.extend(launch.impacts);
            }
            if flight.end_at <= now {
                frames.push(std::mem::take(&mut flight.end_frame));
                return false;
            }
            true
        });
        frames
    }

    /// Keep character resources and cooldowns across travel. All queued world
    /// actions belong to the old space, even when reloading the same zone.
    pub(crate) fn leave_space(&mut self) -> Vec<Vec<u8>> {
        self.clear_skill_connection();
        self.active_skill = None;
        self.reaction_ends = None;
        self.pending_hits.clear();
        self.pending_support.clear();
        self.flying.clear();
        self.pending_costs.clear();
        self.pending_self_buffs.clear();
        self.reading = None;
        self.locked_targets.clear();
        self.fired_locks = Default::default();
        self.boss_gauges.clear();
        self.target_bars = Default::default();
        let mut frames = self.clear_placed();
        frames.extend(
            self.flights
                .drain(..)
                .filter(|flight| flight.launch.is_none())
                .map(|flight| flight.end_frame),
        );
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{HitSpec, Reach};
    use std::time::Duration;

    fn queued(now: Instant) -> CombatState {
        let end = now + Duration::from_secs(1);
        let hit = PendingHit {
            due_at: end,
            action_id: 7,
            skill_id: 11,
            reach: Reach::area(1.0, 360.0, 1),
            spec: HitSpec::new(None, 1.0, 1.0, 0),
            target: 9,
            origin: Some([0.0; 3]),
            heading: None,
            launched_at: Some(now),
        };
        CombatState {
            flights: vec![Flight {
                launch: Some(Launch {
                    action_id: 7,
                    at: now,
                    frame: vec![1],
                    impacts: vec![hit],
                }),
                end_at: end,
                end_frame: vec![2],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn cancelled_or_replaced_cast_never_releases_its_effects() {
        let now = Instant::now();
        for active in [Some(8), None] {
            let mut state = queued(now);
            assert!(state.advance_flights(now, active).is_empty());
            assert!(state.pending_hits.is_empty());
            assert!(state.deadline().is_none());
        }
    }

    #[test]
    fn a_cut_action_keeps_only_the_projectiles_that_have_left() {
        let now = Instant::now();
        let mut state = queued(now);
        let mut hits = state.flights[0].launch.take().unwrap().impacts;
        for launched_at in [None, Some(now + Duration::from_millis(1))] {
            hits.push(PendingHit {
                launched_at,
                ..hits[0].clone()
            });
        }
        let other = PendingHit {
            action_id: 8,
            ..hits[1].clone()
        };
        hits.push(other);
        state.pending_hits = hits;
        state.cut_hits(7, now);
        let left: Vec<_> = state
            .pending_hits
            .iter()
            .map(|hit| (hit.action_id, hit.launched_at))
            .collect();
        assert_eq!(left, [(7, Some(now)), (8, None)]);
    }

    #[test]
    fn launch_and_end_are_emitted_once_even_on_a_late_tick() {
        let now = Instant::now();
        let mut state = queued(now);
        assert_eq!(state.deadline(), Some(now));
        assert!(
            state
                .advance_flights(now - Duration::from_millis(1), Some(7))
                .is_empty()
        );
        assert!(state.pending_hits.is_empty());
        let late = now + Duration::from_secs(2);
        assert_eq!(state.advance_flights(late, Some(7)), [vec![1], vec![2]]);
        assert!(state.advance_flights(late, None).is_empty());
        assert_eq!(state.pending_hits.len(), 1);
    }

    #[test]
    fn released_flight_finishes_once_after_action_replacement() {
        let now = Instant::now();
        let mut state = queued(now);
        assert_eq!(state.advance_flights(now, Some(7)), [vec![1]]);
        let end = now + Duration::from_secs(1);
        assert_eq!(state.deadline(), Some(end));
        assert!(state.advance_flights(now, Some(8)).is_empty());
        assert_eq!(state.advance_flights(end, Some(8)), [vec![2]]);
        assert!(state.advance_flights(end, None).is_empty());
        assert_eq!(state.pending_hits.len(), 1);
    }

    #[test]
    fn travel_only_ends_visible_flights_and_drops_old_impacts() {
        let now = Instant::now();
        let mut state = queued(now);
        assert_eq!(state.advance_flights(now, Some(7)), [vec![1]]);
        state.flights.extend(queued(now).flights);
        state.locked_targets.push(99);
        state.stamina = Some(42);
        assert_eq!(state.leave_space(), [vec![2]]);
        assert!(state.leave_space().is_empty());
        assert!(state.locked_targets.is_empty());
        assert_eq!(state.stamina, Some(42));
        assert!(state.deadline().is_none());
    }
}
