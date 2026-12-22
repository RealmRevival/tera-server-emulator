// SPDX-License-Identifier: AGPL-3.0-only
//! Where a skill's own root motion carries its caster.
//!
//! The client plays the animation and reports positions only now and then, so the server
//! follows the clip itself: hits of a lunge or a leap are measured from where the caster is,
//! not from where it started.

use super::*;
use crate::game::hit_area;

/// A stage counts as shortened once it loses more than this.
const SHORTENED: f32 = 0.01;

/// The animation sequences of one stage.
type Stage = Vec<SkillAnimSeq>;

/// The caster's planned way through one action.
#[derive(Clone, Debug, Default)]
pub(crate) struct Motion {
    /// `(time since the start in ms, position)`, in time order; empty when it stands still.
    points: Vec<(f32, [f32; 3])>,
    /// How far the caster is off the plan since the client's last report.
    drift: [f32; 3],
    /// Where the client reported the caster, and the end of that stage in ms.
    held: Option<(f32, [f32; 3])>,
    /// A held skill stays in its first stage until the release: the end of that stage in ms.
    limit: Option<f32>,
}

/// What one stage tells the client.
#[derive(Clone, Default)]
pub(in crate::game::combat) struct StageMove {
    /// Set when the stage is cut short; otherwise the client plays the clip's own distance.
    pub(in crate::game::combat) sequences: Vec<ActionStageAnimSeq>,
    /// End of a stage that moves its full way.
    pub(in crate::game::combat) dest: Option<[f32; 3]>,
}

/// What a plan depends on besides the skill.
pub(super) struct Start {
    pub(super) xyz: [f32; 3],
    pub(super) heading: i16,
    /// Factor of slows and rushes (`Creature` skill move rate).
    pub(super) rate: f32,
    /// Hit cylinder of the aimed target, for skills that stop at it.
    pub(super) stop_at: Option<hit_area::Body>,
}

impl Motion {
    /// Plans every stage. `walk(from, to)` gives how far that way is free.
    pub(super) fn plan(
        stages: &[Stage],
        durations_ms: &[i32],
        start: &Start,
        mut walk: impl FnMut([f32; 3], [f32; 3]) -> [f32; 3],
    ) -> (Self, Vec<StageMove>) {
        let mut motion = Self::default();
        let mut moves = Vec::with_capacity(stages.len());
        let mut from = start.xyz;
        let mut elapsed = 0.0;
        for (index, stage) in stages.iter().enumerate() {
            let duration = durations_ms.get(index).copied().unwrap_or(0).max(0) as f32;
            let full: f32 = stage.iter().map(|seq| seq.distance).sum();
            if full <= SHORTENED {
                elapsed += duration;
                if !motion.points.is_empty() {
                    motion.points.push((elapsed, from));
                }
                moves.push(StageMove::default());
                continue;
            }
            // One direction per stage: the first sequence that names one.
            let turn = stage
                .iter()
                .find(|seq| seq.distance > 0.0 && seq.move_dir != 0)
                .map_or(0, |seq| seq.move_dir);
            let way = hit_area::facing(start.heading.wrapping_add(turn));
            let mut wanted = full;
            if let Some(target) = start.stop_at.filter(|_| turn == 0) {
                let (dx, dy) = (target.center[0] - from[0], target.center[1] - from[1]);
                if dx * way.cos() + dy * way.sin() >= 0.0 {
                    let gap = dx.hypot(dy) - crate::npcs::PLAYER_BODY.0 - target.radius;
                    wanted = wanted.min(gap.max(0.0));
                }
            }
            wanted *= start.rate;
            let to = [
                from[0] + way.cos() * wanted,
                from[1] + way.sin() * wanted,
                from[2],
            ];
            let to = if wanted > 0.0 { walk(from, to) } else { from };
            let covered = (to[0] - from[0]).hypot(to[1] - from[1]);
            if motion.points.is_empty() {
                motion.points.push((elapsed, from));
            }
            // A shortened stage keeps its pace until the way is used up.
            let share = |of_full: f32| {
                if covered <= SHORTENED {
                    0.0
                } else {
                    (of_full * full / covered).min(1.0)
                }
            };
            for (time, of_full) in SkillAnimSeq::pacing(stage, duration) {
                let part = share(of_full);
                motion.points.push((
                    elapsed + time,
                    std::array::from_fn(|axis| from[axis] + (to[axis] - from[axis]) * part),
                ));
            }
            elapsed += duration;
            motion.points.push((elapsed, to));
            moves.push(if full - covered > SHORTENED {
                let mut left = covered;
                StageMove {
                    sequences: stage
                        .iter()
                        .map(|seq| {
                            let distance = seq.distance.min(left);
                            left -= distance;
                            ActionStageAnimSeq {
                                Duration: seq.duration_ms,
                                XyRate: seq.xy_rate,
                                ZRate: seq.z_rate,
                                Distance: distance,
                            }
                        })
                        .collect(),
                    dest: None,
                }
            } else {
                StageMove {
                    sequences: Vec::new(),
                    dest: Some(to),
                }
            });
            from = to;
        }
        (motion, moves)
    }

    /// The straight way of a dash that lasts `duration_ms`.
    pub(super) fn dash(from: [f32; 3], to: [f32; 3], duration_ms: u64) -> Self {
        Self {
            points: vec![(0.0, from), (duration_ms as f32, to)],
            ..Self::default()
        }
    }

    /// Goes no further than `limit_ms`, the end of the stage a held skill waits in.
    pub(super) fn wait_at(&mut self, limit_ms: f32) {
        self.limit = Some(limit_ms);
    }

    /// The caster's place `elapsed` after the start, when the skill moves it.
    pub(crate) fn place(&self, elapsed: Duration) -> Option<[f32; 3]> {
        let time = elapsed.as_secs_f32() * 1_000.0;
        let time = self.limit.map_or(time, |limit| time.min(limit));
        let planned = self.planned(time)?;
        if let Some((until, at)) = self.held
            && time < until
        {
            return Some(at);
        }
        Some(self.shifted(planned))
    }

    /// The client reports its place only when something in the way (a monster's body) stops
    /// its caster: the stage carries it no further, and later stages go on from there.
    pub(super) fn report(&mut self, stage_end_ms: f32, at: [f32; 3]) {
        if let Some(planned) = self.planned(stage_end_ms) {
            self.drift = std::array::from_fn(|axis| at[axis] - planned[axis]);
            self.held = Some((stage_end_ms, at));
        }
    }

    /// A planned place, moved by what the client reported.
    pub(in crate::game::combat) fn shifted(&self, planned: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|axis| planned[axis] + self.drift[axis])
    }

    fn planned(&self, time: f32) -> Option<[f32; 3]> {
        let (_, mut place) = *self.points.first()?;
        for pair in self.points.windows(2) {
            let ((from_time, from), (to_time, to)) = (pair[0], pair[1]);
            if time >= to_time {
                place = to;
                continue;
            }
            if time > from_time {
                let part = (time - from_time) / (to_time - from_time);
                place = std::array::from_fn(|axis| from[axis] + (to[axis] - from[axis]) * part);
            }
            break;
        }
        Some(place)
    }
}

/// Moves the caster to where its running action has carried it at `now`. Ordinary movement
/// packets sent around the start of the action do not count.
pub(in crate::game::combat) fn follow(visit: &mut Visit, now: tokio::time::Instant) {
    let Some(active) = visit.combat.active_skill.as_ref() else {
        return;
    };
    let elapsed = now.saturating_duration_since(active.started_at);
    // A hit may have put the published place elsewhere on the way: set both.
    if let Some(place) = active.motion.place(elapsed) {
        visit.set_action_position(place, visit.heading());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seq(distance: f32, pace: Option<[f32; 6]>) -> SkillAnimSeq {
        SkillAnimSeq {
            duration_ms: 700,
            xy_rate: 1.0,
            z_rate: 1.0,
            distance,
            move_dir: 0,
            pace,
        }
    }

    fn start() -> Start {
        Start {
            xyz: [0.0; 3],
            heading: 0,
            rate: 1.0,
            stop_at: None,
        }
    }

    #[test]
    fn a_free_leap_follows_its_clip_and_leaves_the_distance_to_the_client() {
        let pace = Some([0.2, 0.6, 1.0, 1.0, 1.0, 1.0]);
        let (motion, moves) = Motion::plan(&[vec![seq(250.0, pace)]], &[700], &start(), |_, to| to);
        assert!(moves[0].sequences.is_empty());
        assert_eq!(moves[0].dest, Some([250.0, 0.0, 0.0]));
        let after_two = motion.place(Duration::from_millis(200)).unwrap()[0];
        assert!((after_two - 150.0).abs() < 0.5);
    }

    #[test]
    fn a_dash_covers_its_way_evenly_and_a_held_skill_waits() {
        let mut dash = Motion::dash([10.0, 0.0, 0.0], [110.0, 0.0, 0.0], 500);
        let at = |motion: &Motion, ms| motion.place(Duration::from_millis(ms)).unwrap()[0];
        assert_eq!(
            [0, 250, 500, 900].map(|ms| at(&dash, ms)),
            [10.0, 60.0, 110.0, 110.0]
        );
        dash.wait_at(250.0);
        assert_eq!(at(&dash, 900), 60.0);
    }

    #[test]
    fn a_reported_stop_ends_the_stage_and_shifts_the_next_one() {
        let stages = [vec![seq(150.0, None)], vec![seq(50.0, None)]];
        let (mut motion, _) = Motion::plan(&stages, &[700, 700], &start(), |_, to| to);
        let at = |motion: &Motion, ms| motion.place(Duration::from_millis(ms)).unwrap()[0];
        motion.report(700.0, [10.0, 0.0, 0.0]);
        assert_eq!((at(&motion, 300), at(&motion, 699)), (10.0, 10.0));
        assert!((at(&motion, 1_050) - 35.0).abs() < 0.5);
        assert!((at(&motion, 1_400) - 60.0).abs() < 0.5);
        assert_eq!(motion.shifted([200.0, 0.0, 0.0]), [60.0, 0.0, 0.0]);
    }

    #[test]
    fn a_blocked_or_stopped_stage_sends_the_shortened_distances() {
        let stages = [vec![seq(100.0, None), seq(100.0, None)]];
        let (motion, moves) = Motion::plan(&stages, &[1_400], &start(), |_, _| [130.0, 0.0, 0.0]);
        let sent: Vec<_> = moves[0].sequences.iter().map(|seq| seq.Distance).collect();
        assert_eq!(sent, [100.0, 30.0]);
        assert_eq!(moves[0].dest, None);
        assert_eq!(motion.planned(5_000.0), Some([130.0, 0.0, 0.0]));
        assert!((motion.planned(700.0).unwrap()[0] - 100.0).abs() < 0.5);

        let body = hit_area::Body {
            center: [90.0, 0.0, 0.0],
            radius: 20.0,
            height: 50.0,
        };
        let stop = Start {
            stop_at: Some(body),
            ..start()
        };
        let (motion, _) = Motion::plan(&stages, &[1_400], &stop, |_, to| to);
        assert_eq!(motion.planned(5_000.0), Some([60.0, 0.0, 0.0]));
    }
}
