// SPDX-License-Identifier: AGPL-3.0-only
//! Movement speed check, like the historical server's: accepted positions are sampled into a
//! window of up to 32; a full window, or one idle for 2 seconds, is measured and added to
//! running totals. Once the totals cover more than 10 seconds, an average above 450 units per
//! second, or one above 1.1 times the run speed over at least 10,000 units, puts the player
//! back at the window's first position and disconnects them (the historical configuration's
//! values).
//! Teleports and skill starts measure and clear the window first, so their jumps never count.

use std::time::{Duration, Instant};

/// Samples a window holds before it is measured.
const WINDOW: usize = 32;
/// A window idle this long is measured (or dropped when too short).
const IDLE: Duration = Duration::from_secs(2);
/// Window speed over run speed that the historical server logs.
const WINDOW_RATIO: f64 = 1.1;
/// Running time after which the totals are judged, and the logged average ratio.
const JUDGED_AFTER_MS: f64 = 10_000.0;
const AVERAGE_RATIO: f64 = 1.05;
/// The disconnect thresholds of the historical configuration.
const DISCONNECT_AVERAGE: f64 = 450.0;
const DISCONNECT_RATIO: f64 = 1.1;
const DISCONNECT_DISTANCE: f64 = 10_000.0;

#[derive(Default)]
pub(crate) struct SpeedCheck {
    samples: Vec<([f32; 3], Instant)>,
    /// Running totals: distance the run speed allows, distance moved, time (ms).
    expected: f64,
    distance: f64,
    time_ms: f64,
}

/// What a measurement found.
#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    Fine,
    /// Faster than the window or average ratios; the historical server only logs it.
    Suspicious {
        window_speed: f64,
        average: f64,
    },
    /// Disconnect, back at this position.
    Punish {
        back_to: [f32; 3],
        average: f64,
    },
}

impl SpeedCheck {
    /// Records an accepted position; measures a full window or one left idle first.
    /// `run_speed` is asked only when a window is measured.
    pub(crate) fn sample(
        &mut self,
        xyz: [f32; 3],
        now: Instant,
        mut run_speed: impl FnMut() -> f64,
    ) -> Verdict {
        let mut verdict = Verdict::Fine;
        if let Some(&(_, last)) = self.samples.last()
            && now.saturating_duration_since(last) >= IDLE
        {
            verdict = if self.samples.len() < 3 {
                self.samples.clear();
                Verdict::Fine
            } else {
                self.measure(run_speed())
            };
        }
        if matches!(verdict, Verdict::Punish { .. }) {
            return verdict;
        }
        self.samples.push((xyz, now));
        if self.samples.len() >= WINDOW {
            let full = self.measure(run_speed());
            if full != Verdict::Fine {
                verdict = full;
            }
        }
        verdict
    }

    /// Measures and clears the window (teleports, skill starts and speed changes do this).
    pub(crate) fn flush(&mut self, run_speed: impl FnOnce() -> f64) -> Verdict {
        if self.samples.len() < 3 {
            self.samples.clear();
            return Verdict::Fine;
        }
        self.measure(run_speed())
    }

    fn measure(&mut self, run_speed: f64) -> Verdict {
        let samples = std::mem::take(&mut self.samples);
        let (Some(&(start, first)), Some(&(_, last))) = (samples.first(), samples.last()) else {
            return Verdict::Fine;
        };
        if run_speed <= 0.0 {
            return Verdict::Fine;
        }
        let window_ms = (last.saturating_duration_since(first).as_millis() as f64).max(1.0);
        let moved: f64 = samples
            .windows(2)
            .map(|pair| {
                let (a, b) = (pair[0].0, pair[1].0);
                f64::from((b[0] - a[0]).hypot(b[1] - a[1]))
            })
            .sum();
        self.expected += window_ms * run_speed / 1_000.0;
        self.distance += moved;
        self.time_ms += window_ms;
        let window_speed = moved / window_ms * 1_000.0;
        let average = self.distance / self.time_ms * 1_000.0;
        let expected_average = self.expected / self.time_ms * 1_000.0;
        let mut suspicious = window_speed / run_speed >= WINDOW_RATIO;
        if self.time_ms > JUDGED_AFTER_MS {
            suspicious |= average / expected_average >= AVERAGE_RATIO;
            if average >= DISCONNECT_AVERAGE
                || (self.distance >= DISCONNECT_DISTANCE
                    && average >= expected_average * DISCONNECT_RATIO)
            {
                return Verdict::Punish {
                    back_to: start,
                    average,
                };
            }
        }
        if suspicious {
            Verdict::Suspicious {
                window_speed,
                average,
            }
        } else {
            Verdict::Fine
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds positions every 200 ms moving `speed` units per second along x.
    fn run(
        check: &mut SpeedCheck,
        start: Instant,
        from_ms: u64,
        count: u64,
        speed: f32,
        run_speed: f64,
    ) -> Vec<Verdict> {
        (0..count)
            .map(|index| {
                let ms = from_ms + index * 200;
                let x = speed * ms as f32 / 1_000.0;
                check.sample([x, 0.0, 0.0], start + Duration::from_millis(ms), || {
                    run_speed
                })
            })
            .collect()
    }

    #[test]
    fn running_at_run_speed_passes_and_a_speed_hack_is_disconnected() {
        let start = Instant::now();
        // 30 seconds at the run speed: never judged against it.
        let mut honest = SpeedCheck::default();
        let verdicts = run(&mut honest, start, 0, 150, 150.0, 150.0);
        assert!(
            verdicts.iter().all(|verdict| *verdict == Verdict::Fine),
            "{verdicts:?}"
        );

        // Twice the run speed: logged at once, disconnected once the totals pass 10 s and
        // 10,000 units.
        let mut hacked = SpeedCheck::default();
        let verdicts = run(&mut hacked, start, 0, 250, 300.0, 150.0);
        assert!(matches!(verdicts[31], Verdict::Suspicious { .. }));
        let punished = verdicts
            .iter()
            .position(|verdict| matches!(verdict, Verdict::Punish { .. }))
            .expect("the speed hack is caught");
        assert!(punished * 200 > 10_000);
        assert!(matches!(verdicts[punished], Verdict::Punish { back_to, .. } if back_to[0] > 0.0));

        // Above 450 units per second is caught whatever the run speed.
        let mut fast = SpeedCheck::default();
        let verdicts = run(&mut fast, start, 0, 100, 500.0, 600.0);
        assert!(
            verdicts
                .iter()
                .any(|verdict| matches!(verdict, Verdict::Punish { .. }))
        );
    }

    #[test]
    fn idle_windows_and_flushes_keep_jumps_out() {
        let start = Instant::now();
        let mut check = SpeedCheck::default();
        run(&mut check, start, 0, 5, 150.0, 150.0);
        // A teleport flushes the window; the far position starts a new one.
        assert_eq!(check.flush(|| 150.0), Verdict::Fine);
        assert!(check.samples.is_empty());
        let after = run(&mut check, start, 1_000, 5, 150.0, 150.0);
        assert!(after.iter().all(|verdict| *verdict == Verdict::Fine));
        // Two seconds without a report measure the window before the next sample.
        let late = check.sample([5_000.0, 0.0, 0.0], start + Duration::from_secs(10), || {
            150.0
        });
        assert_eq!(late, Verdict::Fine);
        assert_eq!(check.samples.len(), 1);
    }
}
