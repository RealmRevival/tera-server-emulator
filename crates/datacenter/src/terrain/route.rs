// SPDX-License-Identifier: AGPL-3.0-only
//! How a monster gets somewhere step by step: straight on, or along a path once a wall or
//! another storey is in the way.

use super::ground::{HEADROOM, Reach};

/// How far the goal may move before the way there is searched again (emulator choice).
const DRIFT: f32 = 150.0;

/// The answer of a path search.
#[derive(Clone, Debug, PartialEq)]
pub enum Search {
    /// The points on the way, the goal last.
    Found(Vec<[f32; 3]>),
    NoWay,
    /// Not searched now; ask again at the next step.
    Later,
}

/// What became of a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// It heads for `toward` and gets to `end`.
    Taken { toward: [f32; 3], end: [f32; 3] },
    /// The goal is within the step.
    Arrives,
    /// Nothing leads there.
    Blocked,
    /// Something is in the way, and the search for another way has to wait.
    Waiting,
}

/// The points left of a path around walls, empty while the way is straight.
#[derive(Clone, Debug, Default)]
pub struct Route {
    points: Vec<[f32; 3]>,
    /// Where the leg to the first point begins.
    leg: [f32; 3],
    goal: [f32; 3],
    /// Where the last search began and where it was to lead.
    searched: Option<[[f32; 3]; 2]>,
}

fn across(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// How far `at` stands beside the line between two points. The floor may lie off the line, but
/// no other storey is as near as a creature is high.
fn beside(at: [f32; 3], [a, b]: [[f32; 3]; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let along = ((at[0] - a[0]) * dx + (at[1] - a[1]) * dy) / (dx * dx + dy * dy).max(1e-6);
    let along = along.clamp(0.0, 1.0);
    let height = a[2] + (b[2] - a[2]) * along;
    across(at, [a[0] + dx * along, a[1] + dy * along, 0.0]).max((at[2] - height).abs() - HEADROOM)
}

impl Route {
    /// Whether the way is straight.
    pub fn is_straight(&self) -> bool {
        self.points.is_empty()
    }

    pub fn clear(&mut self) {
        self.points.clear();
    }

    /// One step of `length` from `from` toward `goal`. `walk` moves over the ground, and
    /// `search` looks for a path from the first point to the second. Until one is found to a
    /// goal that has moved, the step stays on the path to where it was.
    pub fn step(
        &mut self,
        from: [f32; 3],
        goal: [f32; 3],
        length: f32,
        walk: impl Fn([f32; 3], [f32; 3]) -> Reach,
        search: impl FnOnce([f32; 3], [f32; 3]) -> Search,
    ) -> Step {
        let mut drifted = !self.is_straight() && across(self.goal, goal) > DRIFT;
        if drifted && walk(from, goal).reached {
            self.clear();
            drifted = false;
        }
        let next = |toward: [f32; 3]| -> [f32; 3] {
            let ratio = (length / across(from, toward).max(1.0)).min(1.0);
            std::array::from_fn(|i| from[i] + (toward[i] - from[i]) * ratio)
        };
        // A step counts when it gets as far as it should across the ground; its height is
        // that of the floor.
        let stride = |toward: [f32; 3]| {
            let next = next(toward);
            let end = walk(from, next).end;
            (across(end, next) <= 1.0).then_some((toward, end))
        };
        // The search has walked every leg of a path from its beginning, cell by cell. Whoever
        // is on a leg gets along it, also where steps from another place would fail.
        let follow = |leg: [f32; 3], point: [f32; 3]| {
            stride(point)
                .or_else(|| (beside(from, [leg, point]) <= 1.0).then(|| (point, next(point))))
        };
        let mut taken = match self.points.first() {
            Some(&point) => follow(self.leg, point),
            // Right above or below, the goal is on another storey.
            None if across(from, goal) <= length => {
                if walk(from, goal).reached {
                    self.searched = None;
                    return Step::Arrives;
                }
                None
            }
            None => stride(goal),
        };
        if drifted || taken.is_none() {
            // A path that has led back to where it began, or not away from there, is none.
            let again = |[start, end]: [[f32; 3]; 2]| {
                across(start, from) <= 1.0 && across(end, goal) <= 1.0
            };
            if self.searched.is_some_and(again) {
                self.clear();
                self.searched = None;
                return Step::Blocked;
            }
            match search(from, goal) {
                Search::Found(points) => {
                    self.points = points;
                    self.goal = goal;
                    self.searched = Some([from, goal]);
                    self.leg = from;
                    // A path may begin where the search does.
                    let here = |point: &[f32; 3]| across(from, *point) <= 1.0;
                    while self.points.len() > 1 && here(&self.points[0]) {
                        self.leg = self.points.remove(0);
                    }
                    taken = self
                        .points
                        .first()
                        .and_then(|&point| follow(self.leg, point));
                }
                // The path to where the goal was still leads nearer.
                Search::Later | Search::NoWay if taken.is_some() => {}
                Search::Later => {
                    self.clear();
                    return Step::Waiting;
                }
                Search::NoWay => {
                    self.clear();
                    return Step::Blocked;
                }
            }
        }
        let Some((toward, end)) = taken else {
            self.clear();
            return Step::Blocked;
        };
        // Only a point it got to is done with.
        if self.points.first() == Some(&toward) && across(toward, end) <= 1.0 {
            self.leg = self.points.remove(0);
        }
        Step::Taken { toward, end }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::ground::{Ground, tests::fixture};

    /// Steps until something else than a step comes, over the ground with a wall across
    /// `x = 1000` from `y = -200` to 200; returns the way and that end.
    fn go(route: &mut Route, from: [f32; 3], goal: [f32; 3]) -> (Vec<[f32; 3]>, Step) {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        let mut way = vec![from];
        for _ in 0..200 {
            let step = route.step(
                way[way.len() - 1],
                goal,
                30.0,
                |a, b| ground.walk(a, b, true),
                |a, b| match ground.grid_path(a, b) {
                    Some(points) => Search::Found(points),
                    None => Search::NoWay,
                },
            );
            match step {
                Step::Taken { end, .. } => way.push(end),
                end => return (way, end),
            }
        }
        panic!("it goes in circles: {:?}", &way[190..]);
    }

    #[test]
    fn it_goes_straight_and_around_a_wall() {
        let mut route = Route::default();
        let (way, end) = go(&mut route, [0.0; 3], [800.0, 0.0, 0.0]);
        assert_eq!(end, Step::Arrives);
        assert!(way.iter().all(|at| at[1] == 0.0));
        let (way, end) = go(&mut route, [900.0, 0.0, 0.0], [1_100.0, 0.0, 0.0]);
        assert_eq!(end, Step::Arrives);
        assert!(way.iter().any(|at| at[1].abs() > 200.0));
    }

    #[test]
    fn a_point_it_cannot_get_to_is_not_dropped_as_done() {
        // The path is one for another place: its first point is right behind the wall.
        let goal = [1_100.0, 0.0, 0.0];
        let mut route = Route {
            points: vec![[1_010.0, 0.0, 0.0], goal],
            leg: [900.0, 300.0, 0.0],
            goal,
            searched: None,
        };
        let (way, end) = go(&mut route, [990.0, 0.0, 0.0], goal);
        assert_eq!(end, Step::Arrives);
        assert!(way[1] != way[0] && way.iter().any(|at| at[1].abs() > 200.0));
    }

    #[test]
    fn a_goal_right_above_is_another_storey() {
        // The 200 block has no way up.
        for from in [[2_500.0, 700.0, 0.0], [2_490.0, 700.0, 0.0]] {
            let (_, end) = go(&mut Route::default(), from, [2_500.0, 700.0, 200.0]);
            assert_eq!(end, Step::Blocked);
        }
    }

    #[test]
    fn a_leg_the_search_has_walked_is_followed_where_steps_fail() {
        // The path begins where the search does, and no step leaves that place.
        let stuck = |from: [f32; 3], _| Reach {
            reached: false,
            end: from,
        };
        let goal = [200.0, 0.0, 10.0];
        let path = || Search::Found(vec![[0.0; 3], [100.0, 0.0, 0.0], goal]);
        let (mut route, mut at, mut searches) = (Route::default(), [0.0; 3], 0);
        while across(at, goal) > 1.0 {
            let search = |_, _| {
                searches += 1;
                path()
            };
            let Step::Taken { end, .. } = route.step(at, goal, 30.0, stuck, search) else {
                panic!("it stops at {at:?}");
            };
            at = end;
        }
        assert_eq!((at, searches), (goal, 1));
        // Pushed off the leg, it has to search again.
        let mut route = Route::default();
        route.step([0.0; 3], goal, 30.0, stuck, |_, _| path());
        let step = route.step([30.0, 50.0, 0.0], goal, 30.0, stuck, |_, _| Search::NoWay);
        assert_eq!(step, Step::Blocked);
    }

    #[test]
    fn a_path_that_leads_nowhere_is_not_searched_for_ever() {
        // Each step is thrown back to where it began, onto the leg of another path.
        let stuck = |from: [f32; 3], _| Reach {
            reached: false,
            end: from,
        };
        let goal = [200.0, 0.0, 0.0];
        let mut route = Route::default();
        let mut step = || {
            let search = |_, _| Search::Found(vec![[0.0, 100.0, 0.0], goal]);
            let step = route.step([0.0; 3], goal, 30.0, stuck, search);
            route.clear();
            step
        };
        assert!(matches!(step(), Step::Taken { .. }));
        assert_eq!(step(), Step::Blocked);
        // Later it may try once more.
        assert!(matches!(step(), Step::Taken { .. }));

        // A search that had to wait in between does not make it forget.
        let away = [0.0, 300.0, 0.0];
        let mut route = Route::default();
        let found = |_, _| Search::Found(vec![[0.0, 100.0, 0.0], goal]);
        route.step([0.0; 3], goal, 30.0, stuck, found);
        assert_eq!(
            route.step(away, goal, 30.0, stuck, |_, _| Search::Later),
            Step::Waiting
        );
        assert_eq!(
            route.step([0.0; 3], goal, 30.0, stuck, found),
            Step::Blocked
        );
    }

    #[test]
    fn a_goal_far_below_does_not_slow_the_step() {
        let free = |_, to| Reach {
            reached: true,
            end: to,
        };
        let goal = [300.0, 0.0, -9_000.0];
        let step = Route::default().step([0.0; 3], goal, 30.0, free, |_, _| Search::NoWay);
        assert!(matches!(step, Step::Taken { end, .. } if end[0] == 30.0));
    }

    #[test]
    fn a_goal_that_moves_on_is_followed_on_the_old_path_until_another_is_found() {
        let collision = fixture();
        let ground = Ground {
            terrain: None,
            collision: Some(&collision),
        };
        let start = [990.0, 0.0, 0.0];
        let step = |route: &mut Route, goal, search: Search| {
            let walk = |a, b| ground.walk(a, b, true);
            route.step(start, goal, 30.0, walk, |_, _| search)
        };
        let (side, goal) = ([990.0, 230.0, 0.0], [1_100.0, 0.0, 0.0]);
        let on_path = || {
            let mut route = Route::default();
            let found = Search::Found(vec![side, [1_100.0, 230.0, 0.0], goal]);
            let first = step(&mut route, goal, found);
            assert!(matches!(first, Step::Taken { toward, .. } if toward == side));
            route
        };
        let toward = |step: Step| match step {
            Step::Taken { toward, .. } => toward,
            other => panic!("{other:?}"),
        };
        let moved = [1_300.0, -100.0, 0.0];
        let mut route = on_path();
        for answer in [Search::Later, Search::NoWay, Search::Later] {
            assert_eq!(toward(step(&mut route, moved, answer)), side);
        }
        // The answer replaces it, and a goal in sight needs none.
        let other = [990.0, -230.0, 0.0];
        let found = Search::Found(vec![other, [1_300.0, -230.0, 0.0], moved]);
        assert_eq!(toward(step(&mut route, moved, found)), other);
        let open = [500.0, 0.0, 0.0];
        let mut route = on_path();
        assert_eq!(toward(step(&mut route, open, Search::Later)), open);
        assert!(route.is_straight());
    }

    #[test]
    fn a_search_that_waits_holds_the_step() {
        let blocked = |from: [f32; 3], _| Reach {
            reached: false,
            end: from,
        };
        let mut route = Route::default();
        let step = route.step([0.0; 3], [90.0, 0.0, 0.0], 30.0, blocked, |_, _| {
            Search::Later
        });
        assert_eq!(step, Step::Waiting);
    }
}
