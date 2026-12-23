// SPDX-License-Identifier: AGPL-3.0-only
//! NPC locomotion and `S_NPC_LOCATION` replication: patrol routes, random wandering, combat chase,
//! scripted moves, flee, return-to-spawn, and `MoveType = 7` stops.

use super::{NpcStatus, Online, SpawnedNpc, dist_sq_2d, dist_sq_3d, heading_toward};
use std::time::{Duration, Instant};
use tera_protocol::{
    packets::{S_NPC_LOCATION, S_QUEST_BALLOON, S_SOCIAL},
    wire::Packet,
};

const NPC_RUN_SPEED: i16 = 160;
/// How far a chased target may move before the way around the walls is searched again, and
/// how often a blocked chase searches (emulator choices).
const PATH_GOAL_DRIFT: f32 = 150.0;
const PATH_RETRY: Duration = Duration::from_secs(2);
/// Failed searches in a row after which a chasing NPC gives up.
const PATH_FAILURES_TO_RETURN: u8 = 3;
/// `S_NPC_LOCATION` movement types: every walk, chase or
/// return step is 0 and a stop or turn in place is 7. Type 2 is never sent for NPCs.
const NPC_MOVE_WALK: i32 = 0;
const NPC_MOVE_STOP: i32 = 7;
const NPC_PATROL_SPEED: i16 = 60;
const NPC_PATROL_DWELL: Duration = Duration::from_secs(3);

fn distance_per_tick(speed: i16) -> f32 {
    f32::from(speed) * (crate::NPC_TICK_MS as f32 / 1_000.0)
}

impl SpawnedNpc {
    fn has_viewer(&self, online: &Online) -> bool {
        online.players.values().any(|player| {
            self.space.contains_player(player) && player.visible_npcs.contains(&self.game_id)
        })
    }

    pub(super) fn walk_speed(&self) -> i16 {
        match self.template.walk_speed {
            1.. => self.template.walk_speed,
            _ => NPC_PATROL_SPEED,
        }
    }

    /// Run speed after abnormalities.
    pub(super) fn run_speed(&self) -> i16 {
        self.effects
            .run_speed
            .unwrap_or_else(|| self.own_run_speed(Instant::now()))
    }

    /// Whether an abnormality leaves the NPC no run speed, which ends its run.
    fn is_bound(&mut self, online: &Online) -> bool {
        let bound = self.run_speed() <= 0;
        if bound {
            self.stop_moving(online);
        }
        bound
    }

    /// Run speed before abnormalities, anger included.
    pub(super) fn own_run_speed(&self, now: Instant) -> i16 {
        let base = match self.template.run_speed {
            1.. => self.template.run_speed,
            _ => NPC_RUN_SPEED,
        };
        self.angry_run_speed(base, now)
    }

    /// Sends a move from `from` toward `dest`. The destination is where the current movement
    /// ends, not the position after one tick: with a per-tick destination the client finishes
    /// each 200 ms segment before the next packet arrives and the walk animation stutters.
    fn send_move(
        &mut self,
        online: &Online,
        from: [f32; 3],
        dest: [f32; 3],
        speed: i16,
        move_type: i32,
    ) {
        self.moving_speed = if move_type == NPC_MOVE_WALK {
            Some(speed)
        } else {
            None
        };
        if let Ok(frame) = (S_NPC_LOCATION {
            GameId: self.game_id,
            X: from[0],
            Y: from[1],
            Z: from[2],
            Heading: self.heading,
            Speed: speed,
            DestX: dest[0],
            DestY: dest[1],
            DestZ: dest[2],
            MoveType: move_type,
        })
        .encode()
        {
            self.broadcast(online, &frame);
        }
    }

    /// Cancels an active walk/run movement with `MoveType = 7` (STOP) at the current position
    /// when a dialog or skill interrupts movement.
    pub(super) fn stop_moving(&mut self, online: &Online) {
        if let Some(speed) = self.moving_speed.take() {
            let pos = self.xyz;
            self.send_move(online, pos, pos, speed, NPC_MOVE_STOP);
        }
    }

    fn send_location(&mut self, online: &Online, from: [f32; 3], speed: i16, move_type: i32) {
        let dest = self.xyz;
        self.send_move(online, from, dest, speed, move_type);
    }

    pub(super) fn turn(&mut self, online: &Online, heading: i16) {
        if self.heading != heading {
            self.heading = heading;
            let pos = self.xyz;
            let speed = self.walk_speed();
            self.send_location(online, pos, speed, NPC_MOVE_STOP);
        }
    }

    /// One run step toward the spawn point, around the walls in between; on arrival the NPC
    /// faces its spawn heading and returns to peace. Without a way home it is put there (an
    /// emulator choice), since it could not fight or be fought where it stands.
    pub(super) fn step_home(&mut self, online: &Online) {
        if self.is_bound(online) {
            return;
        }
        let from = self.xyz;
        let home = self.spawn_xyz;
        let speed = self.run_speed();
        let step = distance_per_tick(speed);
        let next = self.way_home(step);
        let near = self.path.is_empty() && dist_sq_2d(from, home) <= step * step;
        let Some((target, end)) = next.filter(|_| !near) else {
            self.path.clear();
            self.xyz = home;
            self.heading = self.spawn_heading;
            self.send_move(online, from, home, speed, NPC_MOVE_STOP);
            self.returning = false;
            self.set_state(online, NpcStatus::Peace, 0);
            return;
        };
        self.xyz = end;
        self.heading = heading_toward(from, target);
        self.send_move(online, from, target, speed, NPC_MOVE_WALK);
    }

    /// The point the NPC heads for on its way home and where a step of `length` toward it
    /// ends: straight home, or along a path once something stands in the way.
    fn way_home(&mut self, length: f32) -> Option<([f32; 3], [f32; 3])> {
        let (zone, from, home) = (self.space.zone_id(), self.xyz, self.spawn_xyz);
        let step = |target: [f32; 3]| {
            let remaining = dist_sq_3d(from, target).sqrt();
            let ratio = (length / remaining.max(1.0)).min(1.0);
            let next = std::array::from_fn(|i| from[i] + (target[i] - from[i]) * ratio);
            let end = crate::game::terrain::walk_reachable(zone, from, next, true).end;
            (dist_sq_2d(end, next) <= 1.0).then_some((target, end))
        };
        if dist_sq_2d(self.path_goal, home) > PATH_GOAL_DRIFT * PATH_GOAL_DRIFT {
            self.path.clear();
        }
        let taken = match self.path.first() {
            Some(&waypoint) => step(waypoint),
            None => step(home),
        };
        let taken = match taken {
            Some(taken) => taken,
            None => {
                self.path = crate::game::terrain::find_path(zone, from, home)?;
                self.path_goal = home;
                step(*self.path.first()?)?
            }
        };
        if self.path.first() == Some(&taken.0) && dist_sq_2d(taken.0, taken.1) <= 1.0 {
            self.path.remove(0);
        }
        Some(taken)
    }

    /// One run step of a scripted move toward `dest`; returns whether the move is over: the NPC
    /// arrived, or something stops it.
    pub(super) fn step_to(&mut self, online: &Online, dest: [f32; 3]) -> bool {
        if self.is_bound(online) {
            return false;
        }
        let from = self.xyz;
        let remaining = dist_sq_3d(from, dest).sqrt();
        let speed = self.run_speed();
        let step = distance_per_tick(speed);
        let arrived = remaining <= step;
        if remaining > 1.0 {
            self.heading = heading_toward(from, dest);
        }
        self.xyz = if arrived {
            dest
        } else {
            let ratio = step / remaining;
            std::array::from_fn(|i| from[i] + (dest[i] - from[i]) * ratio)
        };
        self.xyz =
            crate::game::terrain::walk_reachable(self.space.zone_id(), from, self.xyz, true).end;
        let move_type = if arrived {
            NPC_MOVE_STOP
        } else {
            NPC_MOVE_WALK
        };
        self.send_move(online, from, dest, speed, move_type);
        arrived || dist_sq_2d(from, self.xyz) < 1.0
    }

    /// Peace-state behaviour: periodic ambient speech balloons, plus `RandomMove`
    /// when the AI defines one, otherwise the authored patrol route.
    pub(super) fn idle(&mut self, online: &Online, now: Instant) {
        self.maybe_balloon(online, now);
        if self.presentation.fixed_pose || self.in_conversation(online, now) {
            return;
        }
        if self.template.behavior.random_move.is_some() {
            self.wander(online, now);
        } else {
            self.patrol(online, now);
        }
    }

    fn maybe_balloon(&mut self, online: &Online, now: Instant) {
        use crate::damage::Roll;
        let Some(rule) = self.template.behavior.balloon.as_ref() else {
            return;
        };
        if rule.messages.is_empty() || !self.has_viewer(online) {
            return;
        }
        let interval = Duration::from_millis(rule.interval_ms.max(1_000));
        let due = *self.next_balloon_at.get_or_insert(now + interval);
        if now < due {
            return;
        }
        self.next_balloon_at = Some(now + interval);
        if self.wander_rng.unit() < f64::from(rule.probability) {
            let idx = self.wander_rng.between(0, rule.messages.len() as i32 - 1) as usize;
            let msg_id = rule.messages[idx];
            if let Ok(frame) = (S_QUEST_BALLOON {
                Source: self.game_id,
                Message: format!("@monsterBehavior:{msg_id}"),
            })
            .encode()
            {
                self.broadcast(online, &frame);
            }
        }
    }

    fn wander(&mut self, online: &Online, now: Instant) {
        use crate::damage::Roll;
        let Some(spec) = self.template.behavior.random_move.clone() else {
            return;
        };
        if !self.has_viewer(online) {
            return;
        }
        if let Some(target) = self.wander_target {
            let from = self.xyz;
            let distance = dist_sq_2d(from, target).sqrt();
            let speed = self.walk_speed();
            let step = distance_per_tick(speed);
            if distance <= step {
                self.wander_target = None;
            }
            if distance <= 0.01 {
                return;
            }
            self.xyz = if distance <= step {
                target
            } else {
                let fraction = step / distance;
                std::array::from_fn(|index| from[index] + (target[index] - from[index]) * fraction)
            };
            self.xyz =
                crate::game::terrain::walk_reachable(self.space.zone_id(), from, self.xyz, true)
                    .end;
            self.heading = heading_toward(from, target);
            if dist_sq_2d(from, self.xyz) < 1.0 {
                // It stands at a wall: the walk ends here instead of going on against it.
                self.wander_target = None;
                self.stop_moving(online);
                return;
            }
            self.send_move(online, from, target, speed, NPC_MOVE_WALK);
            return;
        }
        let interval = Duration::from_millis(spec.check_interval_ms.max(500));
        let due = *self.next_patrol_at.get_or_insert(now + interval);
        if now < due {
            return;
        }
        self.next_patrol_at = Some(now + interval);
        let rng = &mut self.wander_rng;
        if rng.unit() < f64::from(spec.move_probability) {
            let span = (spec.max_distance - spec.min_distance).max(0.0);
            let step = spec.min_distance + span * rng.unit() as f32;
            let angle = rng.unit() as f32 * std::f32::consts::TAU;
            let mut target = [
                self.xyz[0] + step * angle.cos(),
                self.xyz[1] + step * angle.sin(),
                self.xyz[2],
            ];
            // Stay inside the move radius around the spawn point.
            let radius = spec.radius.max(0.0);
            let from_spawn = dist_sq_2d(target, self.spawn_xyz).sqrt();
            if from_spawn > radius && from_spawn > 0.0 {
                let scale = radius / from_spawn;
                target = [
                    self.spawn_xyz[0] + (target[0] - self.spawn_xyz[0]) * scale,
                    self.spawn_xyz[1] + (target[1] - self.spawn_xyz[1]) * scale,
                    self.xyz[2],
                ];
            }
            self.wander_target = Some(target);
        } else if !spec.socials.is_empty() && rng.unit() < f64::from(spec.social_probability) {
            let social = spec.socials[rng.between(0, spec.socials.len() as i32 - 1) as usize];
            if let Ok(frame) = (S_SOCIAL {
                Target: self.game_id,
                Animation: social,
                ..Default::default()
            })
            .encode()
            {
                self.broadcast(online, &frame);
            }
        }
    }

    fn patrol(&mut self, online: &Online, now: Instant) {
        let Some(&target) = self.patrol_points.get(self.patrol_index) else {
            return;
        };
        if !self.has_viewer(online) {
            return;
        }
        if let Some(due) = self.next_patrol_at
            && now < due
        {
            return;
        }
        let from = self.xyz;
        let distance = dist_sq_3d(from, target).sqrt();
        let speed = self.walk_speed();
        let step = distance_per_tick(speed);
        let arrived = distance <= step;
        if arrived {
            self.patrol_index = (self.patrol_index + 1) % self.patrol_points.len();
            self.next_patrol_at = Some(now + NPC_PATROL_DWELL);
        }
        if distance <= 0.01 {
            return;
        }
        self.xyz = if arrived {
            target
        } else {
            let fraction = step / distance;
            std::array::from_fn(|index| from[index] + (target[index] - from[index]) * fraction)
        };
        self.xyz =
            crate::game::terrain::walk_reachable(self.space.zone_id(), from, self.xyz, true).end;
        self.heading = heading_toward(from, target);
        self.send_move(
            online,
            from,
            target,
            speed,
            if arrived {
                NPC_MOVE_STOP
            } else {
                NPC_MOVE_WALK
            },
        );
    }

    pub(super) fn chase(&mut self, online: &Online, target_xyz: [f32; 3], attack_range: f32) {
        let from = self.xyz;
        let horizontal = dist_sq_2d(from, target_xyz).sqrt();
        if horizontal <= 1.0 {
            return;
        }
        if self.is_bound(online) {
            return;
        }
        let speed = self.run_speed();
        let remaining = (horizontal - attack_range * 0.85).max(1.0);
        let toward = |distance: f32| {
            let ratio = distance / horizontal;
            [
                from[0] + (target_xyz[0] - from[0]) * ratio,
                from[1] + (target_xyz[1] - from[1]) * ratio,
                from[2] + (target_xyz[2] - from[2]) * ratio,
            ]
        };
        let zone = self.space.zone_id();
        let step = distance_per_tick(speed);
        let straight = toward(step.min(remaining));
        // A target that moved far invalidates the way around the walls.
        if dist_sq_2d(self.path_goal, target_xyz) > PATH_GOAL_DRIFT * PATH_GOAL_DRIFT {
            self.path.clear();
        }
        if self.path.is_empty()
            && !crate::game::terrain::walk_reachable(zone, from, straight, true).reached
        {
            let now = Instant::now();
            if self.path_retry_at.is_none_or(|at| now >= at) {
                self.path_retry_at = Some(now + PATH_RETRY);
                self.path_goal = target_xyz;
                match crate::game::terrain::find_path(zone, from, target_xyz) {
                    Some(path) => {
                        self.path = path;
                        self.path_failures = 0;
                    }
                    None => {
                        // The third failed search in a row
                        // gives the fight up and sends the NPC home.
                        self.path_failures += 1;
                        if self.path_failures >= PATH_FAILURES_TO_RETURN {
                            self.path_failures = 0;
                            self.leave_combat(online);
                            return;
                        }
                    }
                }
            }
        }
        if let Some(&waypoint) = self.path.first() {
            let distance = dist_sq_2d(from, waypoint).sqrt();
            let next = if distance <= step {
                self.path.remove(0);
                waypoint
            } else {
                let ratio = step / distance;
                std::array::from_fn(|i| from[i] + (waypoint[i] - from[i]) * ratio)
            };
            self.xyz = crate::game::terrain::walk_reachable(zone, from, next, true).end;
            self.heading = heading_toward(from, waypoint);
            self.send_move(online, from, waypoint, speed, NPC_MOVE_WALK);
            return;
        }
        self.xyz = crate::game::terrain::walk_reachable(zone, from, straight, true).end;
        self.send_move(online, from, toward(remaining), speed, NPC_MOVE_WALK);
    }

    pub(super) fn flee(&mut self, online: &Online, target: [f32; 3], remaining: f32) -> f32 {
        if self.is_bound(online) {
            return 0.0;
        }
        let from = self.xyz;
        if dist_sq_2d(from, target) > 1.0 {
            self.heading = heading_toward(target, from);
        }
        let speed = self.run_speed();
        let step = distance_per_tick(speed).min(remaining);
        let angle = f32::from(self.heading) * (std::f32::consts::PI / 32_768.0);
        self.xyz[0] += angle.cos() * step;
        self.xyz[1] += angle.sin() * step;
        let dest = [
            from[0] + angle.cos() * remaining,
            from[1] + angle.sin() * remaining,
            from[2],
        ];
        self.send_move(online, from, dest, speed, NPC_MOVE_WALK);
        step
    }
}

#[cfg(test)]
mod tests {
    use super::super::{NpcRegistry, WorldSpace, tick_bench::player};
    use super::*;
    use crate::online::Players;
    use tera_datacenter::RuntimeCatalog;

    /// A monster at `home` in the walled continent with a player who sees it.
    fn monster(home: [f32; 3]) -> (NpcRegistry, Players, u64) {
        let zone = crate::game::terrain::walled_continent();
        let directory = tempfile::tempdir().unwrap();
        let rules = directory.path().join("rules.json");
        let [x, y, z] = home;
        std::fs::write(
            &rules,
            format!(
                r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":501}},"MaxHp":1000,
                "Spawns":[{{"ZoneId":{zone},"X":{x},"Y":{y},"Z":{z}}}]}}]}}"#
            ),
        )
        .unwrap();
        let mut catalog = RuntimeCatalog::default();
        catalog.load_gameplay_rules(&rules).unwrap();
        let mut registry = NpcRegistry::default();
        registry.ensure_space(WorldSpace::Shared(zone), &catalog);
        let id = *registry.npcs.keys().next().unwrap();
        let players = Players::default();
        let viewer = player(1, zone, [id].into());
        players.lock().players.insert(1, viewer);
        (registry, players, id)
    }

    #[test]
    fn a_monster_goes_home_around_a_wall() {
        let (mut registry, players, id) = monster([1_100.0, 0.0, 0.0]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        npc.xyz = [900.0, 0.0, 0.0];
        npc.returning = true;
        let mut widest = 0.0f32;
        for _ in 0..200 {
            let before = npc.xyz;
            npc.step_home(&players.lock());
            assert!(dist_sq_2d(before, npc.xyz).sqrt() <= distance_per_tick(npc.run_speed()) + 1.0);
            widest = widest.max(npc.xyz[1].abs());
            if !npc.returning {
                break;
            }
        }
        assert!(!npc.returning && npc.xyz == npc.spawn_xyz);
        assert!(widest > 200.0, "it went through the wall");
    }

    #[test]
    fn a_monster_without_a_way_home_is_put_there() {
        let (mut registry, players, id) = monster([0.0, 0.0, 0.0]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        // Below the floor nothing leads anywhere.
        npc.xyz = [500.0, 0.0, -200.0];
        npc.returning = true;
        npc.step_home(&players.lock());
        assert!(!npc.returning && npc.xyz == [0.0; 3]);
    }

    #[test]
    fn a_wall_ends_scripted_moves_and_walks() {
        let (mut registry, players, id) = monster([900.0, 0.0, 0.0]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        let online = players.lock();
        let over = (0..50).any(|_| npc.step_to(&online, [1_500.0, 0.0, 0.0]));
        assert!(over && npc.xyz[0] < 1_000.0);

        npc.template.behavior.random_move = serde_json::from_str(
            r#"{"checkIntervalMs":1000,"moveProbability":0,"minDistance":0,"maxDistance":0,
                "radius":0,"socialProbability":0,"socials":[]}"#,
        )
        .unwrap();
        npc.wander_target = Some([1_500.0, 0.0, 0.0]);
        for _ in 0..50 {
            if npc.wander_target.is_none() {
                break;
            }
            npc.wander(&online, Instant::now());
        }
        assert!(npc.wander_target.is_none() && npc.xyz[0] < 1_000.0);
    }

    #[test]
    fn a_monster_placed_off_the_floor_starts_on_it() {
        for z in [-150.0, 250.0] {
            let (registry, _, id) = monster([0.0, 0.0, z]);
            assert_eq!(registry.npcs[&id].spawn_xyz, [0.0; 3]);
        }
    }
}
