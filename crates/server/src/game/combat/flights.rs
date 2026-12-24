// SPDX-License-Identifier: AGPL-3.0-only
//! Projectiles that wait to be sent out, and those on their way. Once one has left, its impacts
//! and its end outlive the action that sent it.

use super::CombatState;
use super::placed::{Place, Placement};
use super::skills::Aim;
use std::sync::atomic::{AtomicU64, Ordering};
use tera_datacenter::SkillLaunch;
use tokio::time::Instant;

pub(in crate::game) fn next_projectile_id() -> u64 {
    // Everybody in a space shares the same stream of spawn and end packets.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    0x0002_0000_0000_0000 | NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A projectile of a running cast whose time to leave has not come.
pub(super) struct LaterLaunch {
    pub at: Instant,
    pub action_id: u32,
    pub skill_id: u32,
    pub speed: f32,
    pub base_mult: f32,
    pub aim: Aim,
    pub launch: SkillLaunch,
}

/// A projectile on its way, until its end is shown.
pub(super) struct Flight {
    pub end_at: Instant,
    pub end_frame: Vec<u8>,
    pub waiting: Option<Waiting>,
}

/// A projectile in flight that a shot of its caster sets off: what it leaves then, and its way.
pub(super) struct Waiting {
    pub projectile: u64,
    pub cast: u32,
    pub start: [f32; 3],
    pub dir: [f32; 2],
    pub speed: f32,
    pub heading: i16,
    pub launch_at: Instant,
    pub leaves: Vec<u32>,
    /// It goes off by itself at the end of its way.
    pub ends_in_blast: bool,
}

impl Waiting {
    /// What it leaves where it is at `at`.
    fn go_off(self, at: Instant) -> impl Iterator<Item = Placement> {
        let flown = at.saturating_duration_since(self.launch_at);
        let way = self.speed * flown.as_secs_f32();
        let [x, y, z] = self.start;
        let place = [x + self.dir[0] * way, y + self.dir[1] * way, z];
        self.leaves.into_iter().map(move |id| {
            Placement::new(id, at, Place::Fixed(place, self.heading), None).of_cast(self.cast)
        })
    }
}

impl CombatState {
    /// Ends the flights whose time is over and returns the frames that show it.
    pub(super) fn advance_flights(&mut self, now: Instant) -> Vec<Vec<u8>> {
        let mut frames = Vec::new();
        self.flights.retain_mut(|flight| {
            let over = flight.end_at <= now;
            if over {
                frames.push(std::mem::take(&mut flight.end_frame));
                let last = flight.waiting.take().filter(|it| it.ends_in_blast);
                let last = last.into_iter().flat_map(|it| it.go_off(flight.end_at));
                self.placements.extend(last);
            }
            !over
        });
        frames
    }

    /// Sets off the projectiles that wait for it, where they are at `now`. The client's request
    /// does not have to name them (Inferred: "Press the skill button again to detonate").
    pub(super) fn set_off(&mut self, now: Instant) {
        for flight in &mut self.flights {
            let Some(waiting) = flight.waiting.take_if(|_| flight.end_at > now) else {
                continue;
            };
            flight.end_at = now;
            self.pending_hits
                .retain(|hit| hit.projectile != Some(waiting.projectile) || hit.due_at <= now);
            self.placements.extend(waiting.go_off(now));
        }
    }

    /// Keep character resources and cooldowns across travel. All queued world
    /// actions belong to the old space, even when reloading the same zone.
    pub(crate) fn leave_space(&mut self) -> Vec<Vec<u8>> {
        self.clear_skill_connection();
        self.active_skill = None;
        self.debts_changed = true;
        self.reaction_ends = None;
        self.pending_hits.clear();
        self.launches.clear();
        self.pending_support.clear();
        self.flying.clear();
        self.pending_costs.clear();
        self.pending_hooks.clear();
        self.swap_mark = None;
        self.pending_self_buffs.clear();
        self.reading = None;
        self.locked_targets.clear();
        self.fired_locks = Default::default();
        self.boss_gauges.clear();
        self.target_bars = Default::default();
        let mut frames = self.clear_placed();
        frames.extend(self.flights.drain(..).map(|flight| flight.end_frame));
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::{HitSpec, PendingHit, Reach};
    use std::time::Duration;

    fn hit(now: Instant) -> PendingHit {
        PendingHit {
            due_at: now + Duration::from_secs(1),
            action_id: 7,
            skill_id: 11,
            reach: Reach::area(1.0, 360.0, 1),
            spec: HitSpec::new(None, 1.0, 1.0, 0),
            target: 9,
            origin: Some([0.0; 3]),
            heading: None,
            launched_at: Some(now),
            projectile: Some(5),
        }
    }

    /// A projectile that flies for a second and leaves skill 12 when it is set off.
    fn flying(now: Instant) -> CombatState {
        CombatState {
            flights: vec![Flight {
                end_at: now + Duration::from_secs(1),
                end_frame: vec![2],
                waiting: Some(Waiting {
                    projectile: 5,
                    cast: 7,
                    start: [100.0, 0.0, 30.0],
                    dir: [0.0, 1.0],
                    speed: 300.0,
                    heading: 0,
                    launch_at: now,
                    leaves: vec![12],
                    ends_in_blast: false,
                }),
            }],
            pending_hits: vec![hit(now)],
            ..Default::default()
        }
    }

    #[test]
    fn a_cut_action_keeps_only_the_projectiles_that_have_left() {
        let now = Instant::now();
        let later = Some(now + Duration::from_millis(1));
        let of = |action_id, launched_at| PendingHit {
            action_id,
            launched_at,
            ..hit(now)
        };
        let mut state = CombatState {
            pending_hits: vec![of(7, Some(now)), of(7, None), of(7, later), of(8, None)],
            ..Default::default()
        };
        state.cut_hits(7, now);
        let left = state.pending_hits.iter();
        let left: Vec<_> = left.map(|hit| (hit.action_id, hit.launched_at)).collect();
        assert_eq!(left, [(7, Some(now)), (8, None)]);
    }

    #[test]
    fn the_end_of_a_flight_is_shown_once() {
        let now = Instant::now();
        let mut state = flying(now);
        let end = now + Duration::from_secs(1);
        assert_eq!(state.deadline(), Some(end));
        assert!(state.advance_flights(now).is_empty());
        assert_eq!(state.advance_flights(end), [vec![2]]);
        assert!(state.advance_flights(end).is_empty());
        // Nobody set it off, so it left nothing (Arcane Barrage). Snare goes off at the end.
        assert!(state.placements.is_empty());
        let mut snare = flying(now);
        snare.flights[0].waiting.as_mut().unwrap().ends_in_blast = true;
        snare.advance_flights(end);
        assert_eq!(snare.placements[0].fixed(), Some([100.0, 300.0, 30.0]));
    }

    #[test]
    fn a_projectile_that_is_set_off_strikes_nobody_further_on() {
        let now = Instant::now();
        let mut state = flying(now);
        let pressed = now + Duration::from_millis(500);
        state.set_off(pressed);
        assert!(state.pending_hits.is_empty());
        assert_eq!(state.placements.len(), 1);
        assert_eq!(state.placements[0].fixed(), Some([100.0, 150.0, 30.0]));
        assert_eq!(state.advance_flights(pressed), [vec![2]]);
        // Too late for one that is over.
        let mut state = flying(now);
        state.set_off(now + Duration::from_secs(1));
        assert!(state.placements.is_empty());
    }

    #[test]
    fn whom_a_projectile_struck_is_forgotten_with_its_last_hit() {
        let now = Instant::now();
        let mut state = flying(now);
        state.struck_by.extend([(5, 1, 90), (4, 1, 90)]);
        // Projectile 5 has a hit to come, 4 has none.
        state.forget_spent_projectiles();
        assert_eq!(state.struck_by.len(), 1);
        state.pending_hits.clear();
        state.forget_spent_projectiles();
        assert!(state.struck_by.is_empty());
    }

    #[test]
    fn travel_ends_visible_flights_and_drops_old_impacts() {
        let now = Instant::now();
        let mut state = flying(now);
        state.locked_targets.push(99);
        state.stamina = Some(42);
        assert_eq!(state.leave_space(), [vec![2]]);
        assert!(state.leave_space().is_empty());
        assert!(state.locked_targets.is_empty());
        assert_eq!(state.stamina, Some(42));
        assert!(state.deadline().is_none());
    }
}
