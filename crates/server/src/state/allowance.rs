// SPDX-License-Identifier: AGPL-3.0-only
//! A limit for small requests that a client may repeat, such as the tooltip of an item under the
//! pointer.

use std::time::Duration;
use tokio::time::Instant;

pub(crate) struct Allowance {
    /// How many are allowed at once.
    at_once: f64,
    /// How many more with each second.
    per_second: f64,
    left: f64,
    counted: Option<Instant>,
}

impl Allowance {
    pub(crate) fn new(at_once: f64, per_second: f64) -> Self {
        Self {
            at_once,
            per_second,
            left: at_once,
            counted: None,
        }
    }

    /// Whether the client may ask one more. What is asked too fast gets no answer.
    pub(crate) fn allows(&mut self, now: Instant) -> bool {
        self.count(now);
        let allowed = self.left >= 1.0;
        if allowed {
            self.left -= 1.0;
        }
        allowed
    }

    /// Takes one more, and says how long the client has to wait for it.
    pub(crate) fn wait(&mut self, now: Instant) -> Duration {
        self.count(now);
        self.left -= 1.0;
        Duration::from_secs_f64((-self.left).max(0.0) / self.per_second)
    }

    fn count(&mut self, now: Instant) {
        let last = self.counted.replace(now).unwrap_or(now);
        let more = now.saturating_duration_since(last).as_secs_f64() * self.per_second;
        self.left = (self.left + more).min(self.at_once);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_is_allowed_and_then_so_many_a_second() {
        let start = Instant::now();
        let mut tooltips = Allowance::new(60.0, 20.0);
        let mut allowed = |from: Duration, asked: usize| {
            let now = start + from;
            (0..asked).filter(|_| tooltips.allows(now)).count()
        };
        assert_eq!(allowed(Duration::ZERO, 100), 60);
        assert_eq!(allowed(Duration::from_millis(500), 100), 10);
        assert_eq!(allowed(Duration::from_secs(60), 100), 60);
    }

    #[test]
    fn who_saves_too_fast_waits_for_the_next_turn() {
        let start = Instant::now();
        let mut saves = Allowance::new(2.0, 2.0);
        let waits: Vec<_> = (0..4).map(|_| saves.wait(start)).collect();
        let half = Duration::from_millis(500);
        assert_eq!(waits, [Duration::ZERO, Duration::ZERO, half, half * 2]);
        assert_eq!(saves.wait(start + Duration::from_secs(60)), Duration::ZERO);
    }
}
