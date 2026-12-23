// SPDX-License-Identifier: AGPL-3.0-only
//! A limit for small questions that a client asks by itself, such as the tooltip of an item under
//! the pointer.

use tokio::time::Instant;

/// How many a client may ask at once: a pointer that runs over a full shop window.
const AT_ONCE: f64 = 60.0;
/// How many more it may ask with each second.
const PER_SECOND: f64 = 20.0;

pub(crate) struct Questions {
    left: f64,
    counted: Option<Instant>,
}

impl Default for Questions {
    fn default() -> Self {
        Self {
            left: AT_ONCE,
            counted: None,
        }
    }
}

impl Questions {
    /// Whether the client may ask one more. What is asked too fast gets no answer.
    pub(crate) fn allows(&mut self, now: Instant) -> bool {
        let last = self.counted.replace(now).unwrap_or(now);
        let more = now.saturating_duration_since(last).as_secs_f64() * PER_SECOND;
        self.left = (self.left + more).min(AT_ONCE);
        let allowed = self.left >= 1.0;
        if allowed {
            self.left -= 1.0;
        }
        allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn who_asks_too_fast_waits_and_may_ask_again() {
        let mut questions = Questions::default();
        let start = Instant::now();
        let ask = |questions: &mut Questions, at: Duration, times: usize| {
            (0..times).filter(|_| questions.allows(start + at)).count()
        };
        assert_eq!(ask(&mut questions, Duration::ZERO, 1_000), 60);
        assert_eq!(ask(&mut questions, Duration::from_millis(250), 1_000), 5);
        // A long pause gives no more than the full number.
        assert_eq!(ask(&mut questions, Duration::from_secs(3_600), 1_000), 60);
    }
}
