// SPDX-License-Identifier: AGPL-3.0-only
//! How far a player can have come: one account of way for ground and air.
//!
//! It fills with the time that passes, at the speed the player may have, and every report takes
//! its way out. Whoever overdraws it was faster than that for longer than any lag explains. No
//! kind of report starts, stops or empties it, so nobody gains by changing between them.
//!
//! Reports come late and in bursts, and some were sent before the client heard of a move of the
//! server. The account holds what a player goes in ten seconds, a silence counts in full, and a
//! report from the place before such a move is no jump.

use std::time::Duration;
use tokio::time::Instant;

/// Emulator choices. How much faster than allowed a player may seem.
pub(super) const TOLERANCE: f32 = 1.1;
/// So many seconds of way an account holds.
const HOLDS: f32 = 10.0;
/// A silence counts in full up to so many seconds, since what a stalled connection holds back
/// arrives at once.
const LONGEST_SILENCE: f32 = 30.0;
/// The speed is worked out so often, and once more before anybody is found too fast.
const ASKED_EVERY: Duration = Duration::from_secs(1);
/// Whoever is held in place still turns and slides a little.
const LEAST_PACE: f32 = 50.0;
/// A skill may carry its caster so far beyond what the server knows of it, as far as the place
/// is believed that comes with a cast.
const CARRIED: f32 = 1_500.0;
/// Moves of the server the client may not have heard of yet, and how long that can take.
const MOVES: usize = 4;
const HEARD_WITHIN: Duration = Duration::from_secs(30);

/// Way that fills with time.
#[derive(Clone, Copy, Default)]
pub(super) struct Account {
    /// What is left; `None` as long as nothing was taken out.
    left: Option<f32>,
}

impl Account {
    /// Adds what `seconds` at `pace` give. An account that `holds` less than before loses the
    /// rest within ten seconds and not at once: who has just become slower may have been fast
    /// when it sent what arrives now.
    pub(super) fn fill(&mut self, pace: f32, holds: f32, seconds: f32) {
        let left = self.left.unwrap_or(holds);
        let more = pace * seconds.min(LONGEST_SILENCE);
        let filled = (left.min(holds) + more).min(holds.max(more));
        let faded = holds + (left - holds).max(0.0) * (1.0 - seconds / HOLDS).max(0.0);
        self.left = Some(if left > holds {
            filled.max(faded)
        } else {
            filled
        });
    }

    /// Takes `way` out and returns what was missing.
    pub(super) fn take(&mut self, way: f32, holds: f32) -> f32 {
        let left = self.left.unwrap_or(holds) - way;
        self.left = Some(left.max(0.0));
        (-left).max(0.0)
    }
}

/// What an account holds at `pace`.
pub(super) fn holds(pace: f32) -> f32 {
    pace * HOLDS
}

/// Where a player says it is, and what is known besides.
#[derive(Clone, Copy)]
pub(super) struct Report {
    /// Where the server has the player.
    pub(super) here: [f32; 3],
    pub(super) to: [f32; 3],
    /// Up and down count, too.
    pub(super) whole: bool,
    /// The speed is that of the air.
    pub(super) in_the_air: bool,
    pub(super) now: Instant,
}

/// A report that can be true: the way since the last one, and the seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Leg {
    pub(super) way: f32,
    pub(super) seconds: f32,
}

/// A report that cannot be true, by so much.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TooFar {
    pub(super) way: f32,
    pub(super) missing: f32,
}

#[derive(Default)]
pub(crate) struct Way {
    account: Account,
    /// The last report that counted.
    since: Option<Instant>,
    /// The speed the player may have, when it was worked out, and whether for the air.
    pace: f32,
    asked: Option<Instant>,
    in_the_air: bool,
    /// Where the client said it was last.
    place: Option<[f32; 3]>,
    /// Where the server has put the player since, oldest first.
    moves: Vec<([f32; 3], Instant)>,
    /// What a skill may still carry the player.
    carried: f32,
}

impl Way {
    /// The player is in the world and may move.
    pub(super) fn begin(&mut self, now: Instant) {
        self.since.get_or_insert(now);
    }

    /// The server has put the player at `to`. What the client sent before it hears of that
    /// still counts from where it was.
    pub(super) fn moved(&mut self, to: [f32; 3], now: Instant) {
        if self.moves.len() == MOVES {
            self.moves.remove(0);
        }
        self.moves.push((to, now));
    }

    /// The client is where the server has put the player, or where something carried it that the
    /// server believes: a new map, a shuttle, a knockdown.
    pub(super) fn arrived(&mut self, at: Option<[f32; 3]>) {
        self.place = at;
        self.moves.clear();
    }

    /// The player starts a skill, which moves it in ways the server does not know in full.
    pub(super) fn cast(&mut self) {
        self.carried = CARRIED;
    }

    /// Something changed the speed of the player.
    pub(super) fn pace_changed(&mut self) {
        self.asked = None;
    }

    /// The speed the last report was measured by, and whether it is that of the air.
    pub(super) fn pace(&self) -> (f32, bool) {
        (self.pace, self.in_the_air)
    }

    /// Takes the way of a report out. `pace` is the speed the player may have now; it is asked
    /// seldom. Whoever is in the middle of a skill goes on being `casting`.
    pub(super) fn go(
        &mut self,
        report: Report,
        casting: bool,
        pace: impl Fn() -> f32,
    ) -> Result<Leg, TooFar> {
        let Report {
            here,
            to,
            whole,
            in_the_air,
            now,
        } = report;
        let seconds = self
            .since
            .map_or(0.0, |since| now.duration_since(since).as_secs_f32());
        let (before, took_off) = (self.pace, in_the_air && !self.in_the_air);
        let stale = self
            .asked
            .is_none_or(|asked| now.duration_since(asked) >= ASKED_EVERY)
            || self.in_the_air != in_the_air;
        if stale {
            self.ask(&pace, now);
        }
        self.in_the_air = in_the_air;
        // A change came somewhere in between, so the higher speed counts for all of it. Only who
        // takes off was not in the air before.
        let faster = if took_off && before > 0.0 {
            before
        } else {
            before.max(self.pace)
        };
        self.account
            .fill(faster * TOLERANCE, holds(self.pace) * TOLERANCE, seconds);
        let (mut way, caught_up) = self.shortest(here, to, whole, now);
        let all = way;
        if self.carried > 0.0 {
            let carried = self.carried.min(way);
            way -= carried;
            self.carried = if casting { self.carried - carried } else { 0.0 };
        }
        let mut missing = self.account.take(way, holds(self.pace) * TOLERANCE);
        if missing > 0.0 && !stale {
            // It may have become faster since the speed was worked out.
            let known = self.pace;
            let since = self.asked.map_or(0.0, |at| (now - at).as_secs_f32());
            self.ask(&pace, now);
            let more = (self.pace - known).max(0.0) * TOLERANCE * since.max(seconds);
            missing = (missing - more).max(0.0);
        }
        if missing > 0.0 {
            return Err(TooFar { way, missing });
        }
        self.since = Some(now);
        self.place = Some(to);
        if let Some(caught_up) = caught_up {
            self.moves.drain(..=caught_up);
        }
        Ok(Leg { way: all, seconds })
    }

    fn ask(&mut self, pace: impl Fn() -> f32, now: Instant) {
        self.pace = pace().max(LEAST_PACE);
        self.asked = Some(now);
    }

    /// The way to `to` from the nearest place at which the client can have been, and which move
    /// of the server that was.
    fn shortest(
        &mut self,
        here: [f32; 3],
        to: [f32; 3],
        whole: bool,
        now: Instant,
    ) -> (f32, Option<usize>) {
        self.moves
            .retain(|&(_, at)| now.duration_since(at) < HEARD_WITHIN);
        let way = |from: [f32; 3]| {
            let over_ground = (to[0] - from[0]).hypot(to[1] - from[1]);
            if whole {
                over_ground.hypot(to[2] - from[2])
            } else {
                over_ground
            }
        };
        let own = self.place.map_or(f32::INFINITY, way).min(way(here));
        let moves = self.moves.iter().enumerate();
        let moved = moves
            .map(|(index, &(place, _))| (way(place), index))
            .min_by(|(a, _), (b, _)| a.total_cmp(b));
        match moved {
            Some((way, index)) if way <= own => (way, Some(index)),
            _ => (own, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: f32 = 170.0;

    struct Runner {
        way: Way,
        now: Instant,
        x: f32,
    }

    impl Runner {
        fn new() -> Self {
            let (mut way, now) = (Way::default(), Instant::now());
            way.begin(now);
            Self { way, now, x: 0.0 }
        }

        fn to(&mut self, x: f32, pace: f32) -> Result<Leg, TooFar> {
            let report = Report {
                here: [self.x, 0.0, 0.0],
                to: [x, 0.0, 0.0],
                whole: false,
                in_the_air: false,
                now: self.now,
            };
            let leg = self.way.go(report, false, || pace)?;
            self.x = x;
            Ok(leg)
        }

        /// Runs `speed` for so many reports, five a second; the first that is refused ends it.
        fn run(&mut self, reports: u32, speed: f32, pace: f32) -> Result<(), u32> {
            for report in 0..reports {
                self.now += Duration::from_millis(200);
                self.to(self.x + speed * 0.2, pace).map_err(|_| report)?;
            }
            Ok(())
        }

        /// Runs on for so many seconds, which all arrive at their end.
        fn lag(&mut self, seconds: u32, speed: f32, pace: f32) -> Result<(), TooFar> {
            self.now += Duration::from_secs(seconds.into());
            for _ in 0..seconds * 5 {
                self.to(self.x + speed * 0.2, pace)?;
            }
            Ok(())
        }
    }

    #[test]
    fn who_runs_at_its_speed_never_runs_dry_and_twice_as_fast_ends_soon() {
        let mut honest = Runner::new();
        assert_eq!(honest.run(20_000, RUN, RUN), Ok(()));
        // Also a little faster: clocks differ.
        assert_eq!(honest.run(20_000, RUN * 1.08, RUN), Ok(()));
        let caught = Runner::new().run(1_000, RUN * 2.0, RUN).unwrap_err();
        assert!((50..80).contains(&caught), "after {caught} reports");
        // However long it stood still before.
        let mut rested = Runner::new();
        rested.run(5, RUN, RUN).unwrap();
        rested.now += Duration::from_secs(3_600);
        assert!(rested.to(RUN * 40.0, RUN).is_err());
    }

    #[test]
    fn lag_is_no_speed() {
        for seconds in [1, 2, 5, 10, 20, 29] {
            let mut runner = Runner::new();
            for _ in 0..30 {
                assert_eq!(runner.lag(seconds, RUN, RUN), Ok(()), "{seconds} s");
                assert_eq!(runner.run(10, RUN, RUN), Ok(()), "{seconds} s");
            }
        }
    }

    #[test]
    fn a_change_of_speed_does_not_catch_what_was_under_way() {
        for seconds in [1, 3, 5] {
            let mut rider = Runner::new();
            for _ in 0..20 {
                rider.run(100, 510.0, 510.0).unwrap();
                // Slower for the server, but the client hears of it only later.
                rider.way.pace_changed();
                rider.lag(seconds, 510.0, 110.0).unwrap();
                rider.run(100, 110.0, 110.0).unwrap();
                // Faster, also in the middle of a second.
                rider.lag(seconds, 510.0, 510.0).unwrap();
            }
        }
        // It does not last.
        let mut cheat = Runner::new();
        cheat.run(100, 510.0, 510.0).unwrap();
        let caught = cheat.run(1_000, 510.0, 110.0).unwrap_err();
        assert!(caught < 75, "after {caught} reports");
    }

    #[test]
    fn a_report_from_before_a_move_of_the_server_is_no_jump() {
        let mut runner = Runner::new();
        runner.run(10, RUN, RUN).unwrap();
        for _ in 0..50 {
            let before = runner.x;
            let (first, then) = (before + 30_000.0, before + 70_000.0);
            runner.way.moved([first, 0.0, 0.0], runner.now);
            runner.way.moved([then, 0.0, 0.0], runner.now);
            runner.x = then;
            // Two steps from before it heard, one between both, and it goes on from the second.
            for x in [before + 30.0, before + 60.0, first + 30.0, then + 30.0] {
                runner.now += Duration::from_millis(200);
                assert_eq!(runner.to(x, RUN).map(|leg| leg.way), Ok(30.0));
            }
            assert!(runner.way.moves.is_empty());
        }
        // Once it is there, the place before is as far away as any other.
        assert!(runner.to(runner.x - 40_000.0, RUN).is_err());
        // And nobody keeps a move for later.
        runner.way.moved([0.0; 3], runner.now);
        runner.now += Duration::from_secs(31);
        assert!(runner.to(0.0, RUN).is_err());
    }

    #[test]
    fn a_skill_carries_its_caster_once() {
        let mut runner = Runner::new();
        for _ in 0..50 {
            runner.way.cast();
            runner.run(1, 5.0 * 1_400.0, RUN).unwrap();
        }
        assert!(runner.run(1, 5.0 * 2_200.0, RUN).is_err());
    }

    #[test]
    fn the_speed_is_seldom_worked_out() {
        let asked = std::cell::Cell::new(0);
        let (mut way, start) = (Way::default(), Instant::now());
        for step in 0..100 {
            let x = step as f32 * 17.0;
            let report = Report {
                here: [x, 0.0, 0.0],
                to: [x + 17.0, 0.0, 0.0],
                whole: false,
                in_the_air: false,
                now: start + Duration::from_millis(100 * step),
            };
            let pace = || {
                asked.set(asked.get() + 1);
                RUN
            };
            way.go(report, false, pace).unwrap();
        }
        assert_eq!(asked.get(), 10);
    }
}
