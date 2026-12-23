// SPDX-License-Identifier: AGPL-3.0-only
//! Warrior Edge: landed hits build it, Scythe and the finisher of Aerial Scythe spend it.
//!
//! Each listed hit of a cast gives its Edge once, however many targets it strikes. Edge runs out
//! when no hit gives any for `edge_period_ms`. From `edge_min` on, a hit with an explosion
//! (`combat/skills/edge_explosions.tsv`) adds power and critical chance that grow with the Edge
//! above that, and its first landed strike spends all of it; with less Edge it hits as usual and
//! keeps what there is.

use std::time::Duration;

use tera_assets::{EdgeExplosion, constant};
use tokio::time::Instant;

/// Most Edge a Warrior holds.
pub fn edge_max() -> u32 {
    constant("edge_max") as u32
}

/// Least Edge that explodes.
pub fn edge_min() -> u32 {
    constant("edge_min") as u32
}

#[derive(Default)]
pub struct Edge {
    count: u32,
    /// When it runs out; `None` without Edge.
    until: Option<Instant>,
    /// The action and the targeting that gave Edge last.
    given_by: Option<(u32, i32)>,
}

/// What the Edge of its caster adds to a strike.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Explosion {
    /// Share of the skill's `totalAtk` added to the power of the hit.
    pub(super) power: f64,
    /// Factor on the critical chance.
    pub(super) critical: f64,
}

impl Edge {
    pub fn count(&self, now: Instant) -> u32 {
        if self.until.is_some_and(|until| until > now) {
            self.count
        } else {
            0
        }
    }

    pub fn remaining(&self, now: Instant) -> Duration {
        self.until
            .map_or(Duration::ZERO, |until| until.saturating_duration_since(now))
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.until
    }

    /// A landed `hit`, an action and its targeting, gives `amount`, unless it already did for
    /// another target. The time starts anew either way.
    pub(super) fn gain(&mut self, hit: Option<(u32, i32)>, amount: u32, now: Instant) {
        let count = self.count(now);
        let repeated = hit.is_some() && hit == self.given_by;
        self.count = if repeated {
            count
        } else {
            count.saturating_add(amount).min(edge_max())
        };
        self.given_by = hit;
        self.until = Some(now + Duration::from_millis(constant("edge_period_ms") as u64));
    }

    /// Spends all of it.
    pub(super) fn spend(&mut self) {
        self.count = 0;
        self.until = None;
    }

    /// Drops Edge whose time is over; `true` when there was some.
    pub(super) fn run_out(&mut self, now: Instant) -> bool {
        let over = self.until.is_some_and(|until| until <= now);
        if over {
            self.spend();
        }
        over
    }

    /// What `explosion` makes of the Edge at `now`; `scale` comes from passivities (172).
    pub(super) fn explode(
        &self,
        explosion: EdgeExplosion,
        scale: f64,
        now: Instant,
    ) -> Option<Explosion> {
        let above = self.count(now).checked_sub(edge_min())?;
        let share = f64::from(above) / f64::from(edge_max() - edge_min());
        let between = |[min, max]: [f64; 2]| min + (max - min) * share;
        Some(Explosion {
            power: between(explosion.power) * scale,
            critical: between(explosion.critical),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(count: u32, now: Instant) -> Edge {
        let mut edge = Edge::default();
        edge.gain(None, count, now);
        edge
    }

    #[test]
    fn each_hit_of_a_cast_gives_edge_once_and_ten_is_the_most() {
        let now = Instant::now();
        let mut edge = Edge::default();
        edge.gain(Some((7, 0)), 2, now);
        edge.gain(Some((7, 0)), 2, now);
        assert_eq!(edge.count(now), 2);
        edge.gain(Some((7, 1)), 2, now);
        assert_eq!(edge.count(now), 4);
        edge.gain(Some((8, 1)), 2, now);
        assert_eq!(edge.count(now), 6);
        // Hits without an action count each.
        edge.gain(None, 2, now);
        edge.gain(None, 4, now);
        assert_eq!(edge.count(now), 10);
    }

    #[test]
    fn edge_runs_out_eight_seconds_after_the_last_hit() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut edge = Edge::default();
        edge.gain(Some((1, 0)), 3, start);
        // The same hit gives nothing but time.
        edge.gain(Some((1, 0)), 3, at(5_000));
        assert_eq!(edge.count(at(12_999)), 3);
        assert_eq!(edge.remaining(at(10_000)), Duration::from_secs(3));
        assert!(!edge.run_out(at(12_999)));
        assert_eq!(edge.count(at(13_000)), 0);
        assert!(edge.run_out(at(13_000)));
        assert!(!edge.run_out(at(13_001)));
        // What ran out does not come back with the next hit.
        let mut edge = with(5, start);
        edge.gain(Some((2, 0)), 1, at(9_000));
        assert_eq!(edge.count(at(9_000)), 1);
    }

    #[test]
    fn explosions_grow_from_three_edge_to_ten() {
        let now = Instant::now();
        let scythe = tera_assets::edge_explosion(10101, 300_100, 0).unwrap();
        // Scythe II with a `totalAtk` of 913.7: its plain hit and the explosion.
        let hit = |count, scale| {
            let exploded = with(count, now).explode(scythe, scale, now)?;
            Some(((913.7 * (1.0 + exploded.power)).round(), exploded.critical))
        };
        for count in 0..3 {
            assert_eq!(hit(count, 1.0), None, "{count} Edge");
        }
        // 1 + 1.1, then a seventh of the way to 12.5 per Edge.
        assert_eq!(hit(3, 1.0), Some((1_919.0, 1.0)));
        assert_eq!(hit(5, 1.0).unwrap().0, 4_895.0);
        assert_eq!(hit(10, 1.0), Some((12_335.0, 2.0)));
        // Both glyphs: 1 + 12.5 x 1.55.
        assert_eq!(hit(10, 1.55).unwrap().0, 18_617.0);
    }

    #[test]
    fn spent_edge_is_gone() {
        let now = Instant::now();
        let mut edge = with(10, now);
        edge.spend();
        assert_eq!((edge.count(now), edge.deadline()), (0, None));
    }
}
