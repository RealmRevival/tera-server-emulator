// SPDX-License-Identifier: AGPL-3.0-only
//! Movement speed check: accepted positions are sampled into a
//! window of up to 32; a full window, or one idle for 2 seconds, is measured and added to
//! running totals. Once the totals cover more than 10 seconds, an average above 450 units per
//! second, or one above 1.1 times the run speed over at least 10,000 units, puts the player
//! back at the window's first position and disconnects them.
//! Teleports and skill starts measure and clear the window first, so their jumps never count.

use std::time::Duration;
use tokio::time::Instant;

/// Samples a window holds before it is measured.
const WINDOW: usize = 32;
/// A window idle this long is measured (or dropped when too short).
const IDLE: Duration = Duration::from_secs(2);
/// Window speed over run speed that triggers a log entry.
const WINDOW_RATIO: f64 = 1.1;
/// Running time after which the totals are judged, and the logged average ratio.
const JUDGED_AFTER_MS: f64 = 10_000.0;
const AVERAGE_RATIO: f64 = 1.05;
/// Disconnect thresholds for sustained speed violations.
const DISCONNECT_AVERAGE: f64 = 450.0;
const DISCONNECT_RATIO: f64 = 1.1;
const DISCONNECT_DISTANCE: f64 = 10_000.0;

#[derive(Default)]
pub(crate) struct SpeedCheck {
    samples: Vec<([f32; 3], Instant)>,
    /// The samples at which a flight ended: the way to them, and its time, is no run.
    landings: Vec<usize>,
    /// Running totals: distance the run speed allows, distance moved, time (ms).
    expected: f64,
    distance: f64,
    time_ms: f64,
}

/// What a measurement found.
#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    Fine,
    /// Faster than the window or average ratios; logged only.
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
                self.clear();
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

    /// Goes on at `xyz` after a flight. The window stays, so nobody runs too fast between many
    /// short ones.
    pub(crate) fn land(&mut self, xyz: [f32; 3], now: Instant) {
        self.landings.push(self.samples.len());
        self.samples.push((xyz, now));
    }

    /// Measures and clears the window (teleports, skill starts and speed changes do this).
    pub(crate) fn flush(&mut self, run_speed: impl FnOnce() -> f64) -> Verdict {
        if self.samples.len() < 3 {
            self.clear();
            return Verdict::Fine;
        }
        self.measure(run_speed())
    }

    fn clear(&mut self) {
        self.samples.clear();
        self.landings.clear();
    }

    fn measure(&mut self, run_speed: f64) -> Verdict {
        let samples = std::mem::take(&mut self.samples);
        let landings = std::mem::take(&mut self.landings);
        let Some(&(start, _)) = samples.first() else {
            return Verdict::Fine;
        };
        if run_speed <= 0.0 {
            return Verdict::Fine;
        }
        let (mut moved, mut window_ms) = (0.0, 0.0);
        for (index, pair) in samples.windows(2).enumerate() {
            if landings.contains(&(index + 1)) {
                continue;
            }
            let ((a, left), (b, came)) = (pair[0], pair[1]);
            moved += f64::from((b[0] - a[0]).hypot(b[1] - a[1]));
            window_ms += came.saturating_duration_since(left).as_secs_f64() * 1_000.0;
        }
        let window_ms = window_ms.max(1.0);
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

    #[test]
    fn short_flights_between_the_steps_hide_no_run() {
        for (speed, punished) in [(1_500.0, true), (150.0, false)] {
            let mut check = SpeedCheck::default();
            let start = Instant::now();
            let (mut x, mut verdict) = (0.0, Verdict::Fine);
            for step in 0..200 {
                let now = start + Duration::from_millis(step * 200);
                x += speed * 0.2;
                verdict = check.sample([x, 0.0, 0.0], now, || 170.0);
                if matches!(verdict, Verdict::Punish { .. }) {
                    break;
                }
                // Up and down again at the same place.
                check.land([x, 0.0, 0.0], now);
            }
            assert_eq!(
                matches!(verdict, Verdict::Punish { .. }),
                punished,
                "{speed}"
            );
        }
    }

    #[test]
    fn the_way_and_the_time_of_a_flight_are_no_run() {
        let mut check = SpeedCheck::default();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        for round in 0..20 {
            let x = round as f32 * 20_000.0;
            for step in 0..3 {
                let place = [x + 150.0 * step as f32, 0.0, 0.0];
                let verdict = check.sample(place, at(round * 40 + step), || 170.0);
                assert_eq!(verdict, Verdict::Fine, "round {round}");
            }
            check.land([x + 20_000.0, 0.0, 0.0], at(round * 40 + 39));
        }
    }
}
