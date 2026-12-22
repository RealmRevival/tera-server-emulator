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
pub(in crate::game::combat) struct Motion {
    /// `(time since the start in ms, position)`, in time order; empty when it stands still.
    points: Vec<(f32, [f32; 3])>,
    /// How far reported positions were off the plan.
    drift: [f32; 3],
    /// The position last set from the plan; another one was reported by the client.
    placed: Option<[f32; 3]>,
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

    /// The caster's place `elapsed` after the start, when the skill moves it. `current` is
    /// where the server has it: a place the plan did not set is the client's own report.
    fn place(&mut self, elapsed: Duration, current: [f32; 3]) -> Option<[f32; 3]> {
        let planned = self.planned(elapsed.as_secs_f32() * 1_000.0)?;
        if self.placed.is_some_and(|placed| placed != current) {
            self.drift = std::array::from_fn(|axis| current[axis] - planned[axis]);
        }
        let place = std::array::from_fn(|axis| planned[axis] + self.drift[axis]);
        self.placed = Some(place);
        Some(place)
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

    /// Starts following the plan from `at`.
    pub(super) fn begin(&mut self, at: [f32; 3]) {
        self.placed = Some(at);
    }
}

/// Moves the caster to where its running action has carried it at `now`.
pub(in crate::game::combat) fn follow(visit: &mut Visit, now: tokio::time::Instant) {
    let (_, current) = visit.location();
    let Some(active) = visit.combat.active_skill.as_mut() else {
        return;
    };
    let mut elapsed = now.saturating_duration_since(active.started_at);
    if active.pressed {
        // A held skill stays in its first stage until the release.
        let first = active.stage_durations_ms.first().copied().unwrap_or(0);
        elapsed = elapsed.min(Duration::from_millis(first.max(0) as u64));
    }
    if let Some(place) = active.motion.place(elapsed, current)
        && place != current
    {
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
        let (mut motion, moves) =
            Motion::plan(&[vec![seq(250.0, pace)]], &[700], &start(), |_, to| to);
        assert!(moves[0].sequences.is_empty());
        assert_eq!(moves[0].dest, Some([250.0, 0.0, 0.0]));
        motion.begin([0.0; 3]);
        let at = |motion: &mut Motion, ms, current| {
            motion.place(Duration::from_millis(ms), current).unwrap()[0]
        };
        let after_two = at(&mut motion, 200, [0.0; 3]);
        assert!((after_two - 150.0).abs() < 0.5);
        // A report of the client counts from then on.
        assert!((at(&mut motion, 300, [240.0, 0.0, 0.0]) - 240.0).abs() < 0.5);
        assert!((at(&mut motion, 900, [240.0, 0.0, 0.0]) - 240.0).abs() < 0.5);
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
