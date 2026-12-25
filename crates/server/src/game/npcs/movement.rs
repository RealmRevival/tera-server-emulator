// SPDX-License-Identifier: AGPL-3.0-only
//! NPC locomotion and `S_NPC_LOCATION` replication: patrol routes, random wandering, combat chase,
//! scripted moves, flee, return-to-spawn, and `MoveType = 7` stops.

use crate::game::terrain::{self, Search, Step};

use super::{NpcStatus, Online, SpawnedNpc, dist_sq_2d, dist_sq_3d, heading_toward};
use std::time::Duration;
use tera_protocol::{
    packets::{S_NPC_LOCATION, S_QUEST_BALLOON, S_SOCIAL},
    wire::Packet,
};
use tokio::time::Instant;

/// How often a blocked chase searches a way around (emulator choice).
/// A monster runs home so much faster than it chases.
const HOMEWARD: f32 = 1.7;
const PATH_RETRY: Duration = Duration::from_secs(2);
/// Failed searches in a row after which a chasing NPC gives up.
const PATH_FAILURES_TO_RETURN: u8 = 3;
/// `S_NPC_LOCATION` movement types: every walk, chase or
/// return step is 0 and a stop or turn in place is 7. Type 2 is never sent for NPCs.
const NPC_MOVE_WALK: i32 = 0;
const NPC_MOVE_STOP: i32 = 7;
const NPC_PATROL_SPEED: i16 = 60;
// How long critters rest at the corners of their territory (an emulator choice).
const CORNER_REST: Duration = Duration::from_secs(3);

fn distance_per_tick(speed: i16) -> f32 {
    f32::from(speed) * (crate::NPC_TICK_MS as f32 / 1_000.0)
}

impl SpawnedNpc {
    fn has_viewer(&self, online: &Online) -> bool {
        let mut there = online.players.within(self.space);
        there.any(|player| player.visible_npcs.contains(&self.game_id))
    }

    pub(super) fn walk_speed(&self) -> i16 {
        match self.template.walk_speed {
            1.. => self.template.walk_speed,
            _ => NPC_PATROL_SPEED,
        }
    }

    /// Run speed after abnormalities.
    pub(super) fn run_speed(&self) -> i16 {
        let speed = self
            .effects
            .run_speed
            .unwrap_or_else(|| self.own_run_speed(Instant::now()));
        (f32::from(speed) * self.haste()).round() as i16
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
        self.angry_run_speed(self.template.run_speed.max(0), now)
    }

    /// Whether it is a thing and no monster: a door, a wall or a barrel (`isObjectNpc`) without
    /// an AI of its own. It neither turns, walks nor strikes, whoever hits it.
    pub(super) fn is_thing(&self) -> bool {
        self.template.obstacle && self.template.behavior.combat_ai.is_none()
    }

    /// Whether it never leaves its place: a thing, a monster authored without a run speed, or an
    /// object with an AI none of whose works walks, such as a curse or a crystal. Others are
    /// waves of fire and the like.
    pub(super) fn is_rooted(&self) -> bool {
        self.template.run_speed <= 0 || self.is_thing() || self.is_fixture()
    }

    fn is_fixture(&self) -> bool {
        use tera_datacenter::NpcAiAction::{Flee, Move, Walk};
        let ai = self.template.behavior.combat_ai.as_ref();
        let walks = |action| matches!(action, Move(_) | Walk(_) | Flee(_));
        self.template.obstacle
            && ai.is_some_and(|ai| {
                !ai.attacks.iter().any(|work| {
                    let actions = [Some(work.action), work.anger_action];
                    work.walks_into_reach || actions.into_iter().flatten().any(walks)
                })
            })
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

    /// One run step back to where its fight began, around the walls in between; on arrival the NPC
    /// faces its spawn heading and returns to peace. Without a way home it is put there (an
    /// emulator choice), since it could not fight or be fought where it stands.
    pub(super) fn step_home(&mut self, online: &Online) {
        let rooted = self.is_rooted();
        if !rooted && self.is_bound(online) {
            return;
        }
        let from = self.xyz;
        let home = self.way_back();
        let speed = (f32::from(self.run_speed()) * HOMEWARD) as i16;
        let step = distance_per_tick(speed);
        let zone = self.space.zone_id();
        let taken = if rooted {
            Step::Blocked
        } else {
            self.route.step(
                from,
                home,
                step,
                |from, to| terrain::walk_reachable(zone, from, to, true),
                |from, to| terrain::find_path(zone, from, to),
            )
        };
        match taken {
            Step::Taken { toward, end } => {
                self.xyz = end;
                self.heading = heading_toward(from, toward);
                self.send_move(online, from, toward, speed, NPC_MOVE_WALK);
            }
            Step::Waiting => self.stop_moving(online),
            Step::Arrives | Step::Blocked => {
                self.route = Default::default();
                self.xyz = home;
                self.heading = self.spawn_heading;
                self.send_move(online, from, home, speed, NPC_MOVE_STOP);
                self.returning = false;
                self.set_state(online, NpcStatus::Peace, 0);
            }
        }
    }

    /// One run step of a scripted move toward `dest`; returns whether the move is over: the NPC
    /// arrived, or something stops it.
    pub(super) fn step_to(&mut self, online: &Online, dest: [f32; 3]) -> bool {
        // Some stand still while they rage. A step is over then, or they would do nothing else
        // until they calm down.
        if self.is_rooted() || self.own_run_speed(Instant::now()) <= 0 {
            return true;
        }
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
        // Straight up or down it does not walk, so no floor holds it.
        if dist_sq_2d(from, dest) > 1.0 {
            let zone = self.space.zone_id();
            self.xyz = terrain::walk_reachable(zone, from, self.xyz, true).end;
        }
        let move_type = if arrived {
            NPC_MOVE_STOP
        } else {
            NPC_MOVE_WALK
        };
        self.send_move(online, from, dest, speed, move_type);
        arrived || dist_sq_3d(from, self.xyz) < 1.0
    }

    /// Peace-state behaviour: periodic ambient speech balloons, plus the patrol route of the NPC
    /// or, without one, the `RandomMove` of its AI. Critters have no route but the edge of their
    /// territory, which only those without a `RandomMove` walk.
    pub(super) fn idle(&mut self, online: &Online, now: Instant) {
        self.maybe_balloon(online, now);
        // Partners who have gone are forgotten in either case.
        if self.in_conversation(online, now) || self.presentation.fixed_pose {
            return;
        }
        let on_route = !self.passive && !self.patrol_points.is_empty() && self.strolls();
        if !on_route && self.template.behavior.random_move.is_some() {
            self.wander(online, now);
        } else if self.strolls() {
            self.patrol(online, now);
        }
    }

    /// Whether it walks about in peace. Without a walk speed it stays, with its motions.
    fn strolls(&self) -> bool {
        self.template.walk_speed > 0 && !self.is_thing()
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
            self.show_balloon(online, msg_id.into());
        }
    }

    fn show_balloon(&self, online: &Online, message: i64) {
        let balloon = S_QUEST_BALLOON {
            Source: self.game_id,
            Message: format!("@monsterBehavior:{message}"),
        };
        if let Ok(frame) = balloon.encode() {
            self.broadcast(online, &frame);
        }
    }

    /// Says what its AI has to say by now.
    pub(super) fn speak(&mut self, online: &Online, now: Instant) {
        while let Some(message) = self.combat_ai.due_message(now) {
            self.show_balloon(online, message.into());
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
            self.xyz = terrain::walk_reachable(self.space.zone_id(), from, self.xyz, true).end;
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
        let strolls = self.strolls();
        let rng = &mut self.wander_rng;
        if rng.unit() < f64::from(spec.move_probability) {
            if !strolls {
                return;
            }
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

    /// The corner after this one. Past the last one of a one-way route there is none.
    fn next_corner(&self) -> usize {
        let next = self.patrol_index + 1;
        if self.one_way {
            next
        } else {
            next % self.patrol_points.len()
        }
    }

    /// Whether a one-way route lies before it.
    pub(super) fn has_way_to_go(&self) -> bool {
        self.one_way && self.patrol_index < self.patrol_points.len()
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
        // The ground gives the height, which the corner may miss a little.
        let distance = dist_sq_2d(from, target).sqrt();
        let speed = self.walk_speed();
        let step = distance_per_tick(speed);
        let arrived = distance <= step;
        if arrived {
            self.patrol_index = self.next_corner();
            // Nobody rests at the corners of a route.
            self.next_patrol_at = self.passive.then(|| now + CORNER_REST);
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
        self.xyz = terrain::walk_reachable(self.space.zone_id(), from, self.xyz, true).end;
        self.heading = heading_toward(from, target);
        if !arrived && dist_sq_2d(from, self.xyz) < 1.0 {
            // It stands at a wall: it rests and tries the next corner instead of going on
            // against it.
            self.patrol_index = self.next_corner();
            self.next_patrol_at = Some(now + CORNER_REST);
            self.stop_moving(online);
            return;
        }
        self.send_move(
            online,
            from,
            target,
            speed,
            if arrived && (self.passive || self.one_way && !self.has_way_to_go()) {
                NPC_MOVE_STOP
            } else {
                NPC_MOVE_WALK
            },
        );
    }

    /// One run step toward a target until it is within `attack_range`, around walls and over
    /// to its storey. A monster that finds no way three times in a row and cannot fight from
    /// where it stands gives up; returns whether it did, for [`Self::give_up`].
    pub(super) fn chase(
        &mut self,
        online: &Online,
        target_xyz: [f32; 3],
        attack_range: f32,
    ) -> bool {
        if self.is_rooted() {
            return self.waits_in_vain(target_xyz);
        }
        if self.is_bound(online) {
            return false;
        }
        let now = Instant::now();
        let from = self.xyz;
        let zone = self.space.zone_id();
        // Who jumps or falls comes down again: the way leads to the ground below.
        let ground = terrain::ground_below(zone, target_xyz).unwrap_or(target_xyz[2]);
        let goal = [target_xyz[0], target_xyz[1], ground];
        let horizontal = dist_sq_2d(from, goal).sqrt();
        let speed = self.run_speed();
        let step = distance_per_tick(speed);
        // Straight on it stops where the target is in reach. If it is there already and the
        // target is not, that is higher or lower, and it goes on to its place.
        let ahead = horizontal - attack_range * 0.85;
        let ahead = if ahead > 1.0 { ahead } else { horizontal };
        let length = if self.route.is_straight() {
            step.min(ahead.max(1.0))
        } else {
            step
        };
        let on_path = !self.route.is_straight();
        let mut searched = false;
        let may_search = self.path_retry_at.is_none_or(|at| now >= at);
        let taken = self.route.step(
            from,
            goal,
            length,
            |from, to| terrain::walk_reachable(zone, from, to, true),
            |from, to| {
                let found = if may_search {
                    terrain::find_path(zone, from, to)
                } else {
                    Search::Later
                };
                searched = found != Search::Later;
                found
            },
        );
        if searched {
            self.path_retry_at = Some(now + PATH_RETRY);
        }
        // Clients let it run on to the last point they know.
        if !matches!(taken, Step::Taken { .. }) {
            self.stop_moving(online);
        }
        match taken {
            Step::Taken { toward, end } => {
                // Finding a path is no success yet, getting to its end is.
                if on_path && !searched && self.route.is_straight() {
                    self.path_failures = 0;
                }
                let dest = if self.route.is_straight() && toward == goal {
                    let ratio = ahead / horizontal.max(1.0);
                    std::array::from_fn(|i| from[i] + (goal[i] - from[i]) * ratio)
                } else {
                    toward
                };
                self.xyz = end;
                self.heading = heading_toward(from, toward);
                self.send_move(online, from, dest, speed, NPC_MOVE_WALK);
            }
            // Right beside a target it cannot strike, it gives up in the same time.
            Step::Arrives if !may_search => {}
            Step::Arrives | Step::Blocked => {
                self.path_retry_at = Some(now + PATH_RETRY);
                let distance = dist_sq_3d(from, target_xyz).sqrt();
                if self.is_out_of_reach(distance, now) {
                    self.path_failures += 1;
                }
                if self.path_failures >= PATH_FAILURES_TO_RETURN {
                    self.path_failures = 0;
                    return true;
                }
            }
            Step::Waiting => {}
        }
        false
    }

    /// Whether a monster that stands gives up its target. It cannot come nearer, so somebody out
    /// of its reach alone is no reason: an archer may stand there. If nobody can walk between
    /// them either, as with another storey, it gives up in the time others do.
    fn waits_in_vain(&mut self, target_xyz: [f32; 3]) -> bool {
        let now = Instant::now();
        if self.template.obstacle || self.path_retry_at.is_some_and(|at| now < at) {
            return false;
        }
        self.path_retry_at = Some(now + PATH_RETRY);
        let distance = dist_sq_3d(self.xyz, target_xyz).sqrt();
        let zone = self.space.zone_id();
        let apart = distance > self.longest_reach() && self.is_out_of_reach(distance, now) && {
            let ground = terrain::ground_below(zone, target_xyz).unwrap_or(target_xyz[2]);
            let goal = [target_xyz[0], target_xyz[1], ground];
            match terrain::find_path(zone, self.xyz, goal) {
                Search::Found(_) => false,
                Search::NoWay => true,
                Search::Later => {
                    self.path_retry_at = None;
                    return false;
                }
            }
        };
        self.path_failures = if apart { self.path_failures + 1 } else { 0 };
        let gives_up = self.path_failures >= PATH_FAILURES_TO_RETURN;
        if gives_up {
            self.path_failures = 0;
        }
        gives_up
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
        let zone = terrain::walled_continent();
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
            assert!(
                dist_sq_2d(before, npc.xyz).sqrt()
                    <= distance_per_tick(npc.run_speed()) * HOMEWARD + 1.0
            );
            widest = widest.max(npc.xyz[1].abs());
            if !npc.returning {
                break;
            }
        }
        assert!(!npc.returning && npc.xyz == npc.spawn_xyz);
        assert!(widest > 200.0, "it went through the wall");
    }

    #[test]
    fn a_monster_goes_back_to_where_its_fight_began() {
        // On its walk 500 units from where it came into the world, somebody strikes it.
        let begin = |key: Option<(u16, u32)>| {
            let (mut registry, players, id) = monster([0.0, 0.0, 0.0]);
            let npc = registry.npcs.get_mut(&id).unwrap();
            npc.xyz = [500.0, 0.0, 0.0];
            npc.template.behavior.leash_range = 1_000.0;
            if let Some((zone, template)) = key {
                npc.template.key.hunting_zone_id = zone;
                npc.template.key.template_id = template;
            }
            npc.set_state(&players.lock(), NpcStatus::Combat, 0);
            (registry, players, id)
        };
        let (mut registry, players, id) = begin(None);
        let npc = registry.npcs.get_mut(&id).unwrap();
        // How far it may stray counts from there, and only on the ground.
        for (xyz, strayed) in [
            ([1_400.0, 0.0, 900.0], false),
            ([-400.0, 0.0, 0.0], false),
            ([1_600.0, 0.0, 0.0], true),
            ([-600.0, 0.0, 0.0], true),
        ] {
            npc.xyz = xyz;
            assert_eq!(npc.has_strayed(), strayed, "{xyz:?}");
        }
        let goes_back = |npc: &mut SpawnedNpc| {
            npc.xyz = [900.0, 0.0, 0.0];
            npc.leave_combat(&players.lock());
            assert!(npc.returning);
            for _ in 0..200 {
                npc.step_home(&players.lock());
                if !npc.returning {
                    break;
                }
            }
            (npc.xyz, npc.state)
        };
        assert_eq!(goes_back(npc), ([500.0, 0.0, 0.0], NpcStatus::Peace));
        // Struck again on the way, it does not wander off bit by bit.
        npc.set_state(&players.lock(), NpcStatus::Combat, 0);
        npc.xyz = [700.0, 0.0, 0.0];
        npc.leave_combat(&players.lock());
        npc.set_state(&players.lock(), NpcStatus::Combat, 0);
        assert_eq!(npc.home(), [500.0, 0.0, 0.0]);
        // Kelsaik is one of the few that go back to where they came into the world.
        let (mut registry, _, id) = begin(Some((3010, 1000)));
        let npc = registry.npcs.get_mut(&id).unwrap();
        assert_eq!(goes_back(npc), ([0.0; 3], NpcStatus::Peace));
    }

    #[test]
    fn a_monster_without_a_run_speed_keeps_its_place() {
        let (mut registry, players, id) = monster([0.0, 0.0, 0.0]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        npc.template.run_speed = 0;
        let online = players.lock();
        for _ in 0..10 {
            assert!(!npc.chase(&online, [500.0, 0.0, 0.0], 80.0));
        }
        // A scripted move does not wait for it.
        assert!(npc.step_to(&online, [500.0, 0.0, 0.0]));
        assert_eq!(npc.xyz, [0.0; 3]);
        // Who was knocked away is put back.
        npc.xyz = [50.0, 0.0, 0.0];
        npc.returning = true;
        npc.step_home(&online);
        assert!(!npc.returning && npc.xyz == [0.0; 3]);
    }

    #[test]
    fn a_monster_without_a_run_speed_fights_on_instead_of_fleeing() {
        for (run_speed, flees) in [(160, 1_000.0), (0, 0.0)] {
            let (mut registry, _, id) = monster([0.0, 0.0, 0.0]);
            let npc = registry.npcs.get_mut(&id).unwrap();
            npc.template.run_speed = run_speed;
            npc.template.behavior.combat_ai = Some(
                serde_json::from_str::<tera_datacenter::NpcCombatAi>(
                    r#"{"attacks": [],
                        "flee": {"healthRatio": 0.2, "probability": 1.0, "distance": 1000.0}}"#,
                )
                .map(std::sync::Arc::new)
                .unwrap(),
            );
            npc.hp = npc.max_hp / 10;
            npc.check_flee();
            assert_eq!(npc.combat_ai.flee_remaining, flees);
        }
    }

    #[test]
    fn a_monster_that_stands_gives_up_only_whom_nobody_can_reach_on_foot() {
        // Far away on the same floor, in reach, and on a storey no way leads to.
        for (target, gives_up) in [
            ([-600.0, 0.0, 0.0], false),
            ([-40.0, 0.0, 0.0], false),
            ([-1_250.0, -1_250.0, 300.0], true),
        ] {
            let (mut registry, players, id) = monster([0.0, 0.0, 0.0]);
            let npc = registry.npcs.get_mut(&id).unwrap();
            npc.template.run_speed = 0;
            let online = players.lock();
            let mut gave_up = false;
            for _ in 0..5 {
                npc.path_retry_at = None;
                gave_up |= npc.chase(&online, target, 60.0);
            }
            assert_eq!(gave_up, gives_up, "{target:?}");
        }
    }

    #[test]
    fn a_monster_without_a_walk_speed_plays_its_idle_motions_where_it_stands() {
        let (mut registry, players, id) = monster([0.0, 0.0, 0.0]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        npc.template.walk_speed = 0;
        let online = players.lock();
        let now = Instant::now();
        let motions = |walks: u8, plays: u8| {
            format!(
                r#"{{"checkIntervalMs":500,"moveProbability":{walks},"minDistance":50,
                    "maxDistance":90,"radius":200,"socialProbability":{plays},"socials":[7]}}"#
            )
        };
        let before = npc.wander_rng.0;
        npc.template.behavior.random_move = serde_json::from_str(&motions(0, 1)).unwrap();
        for second in 0..5 {
            npc.idle(&online, now + Duration::from_secs(second));
        }
        assert_ne!(npc.wander_rng.0, before, "it never chose a motion");
        npc.template.behavior.random_move = serde_json::from_str(&motions(1, 0)).unwrap();
        for second in 5..10 {
            npc.idle(&online, now + Duration::from_secs(second));
        }
        assert!(npc.wander_target.is_none() && npc.xyz == [0.0; 3]);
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

    /// Chases as the tick does, without its pauses between searches; returns the way.
    fn chase(npc: &mut SpawnedNpc, players: &Players, target: [f32; 3]) -> Vec<[f32; 3]> {
        npc.state = NpcStatus::Combat;
        let mut way = vec![npc.xyz];
        for _ in 0..100 {
            npc.path_retry_at = None;
            if npc.returning || dist_sq_3d(npc.xyz, target) <= 80.0 * 80.0 {
                break;
            }
            let online = players.lock();
            if npc.chase(&online, target, 80.0) {
                npc.give_up(&online);
            }
            way.push(npc.xyz);
        }
        way
    }

    #[test]
    fn a_chase_does_not_stop_at_a_point_behind_a_wall() {
        let (mut registry, players, id) = monster([990.0, 0.0, 0.0]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        // On its way around the wall it is pushed back to the middle.
        let target = [1_100.0, 0.0, 0.0];
        for _ in 0..4 {
            npc.path_retry_at = None;
            npc.chase(&players.lock(), target, 80.0);
        }
        assert!(!npc.route.is_straight());
        npc.xyz = [990.0, 0.0, 0.0];
        let way = chase(npc, &players, target);
        assert!(dist_sq_3d(npc.xyz, target).sqrt() <= 80.0);
        assert!(way.iter().any(|at| at[1].abs() > 200.0));
        // It never stands still on the way.
        assert!(
            way.windows(2)
                .all(|step| dist_sq_2d(step[0], step[1]) > 1.0)
        );
    }

    #[test]
    fn a_chase_goes_on_while_the_target_runs_behind_a_wall() {
        // At 150 units a second: up and down behind the wall, and away from it.
        let laps = |tick: i32| [1_100.0, ((tick * 30 % 600 - 300).abs() - 150) as f32, 0.0];
        let away = |tick: i32| [1_100.0 + (30 * tick.min(28)) as f32, 0.0, 0.0];
        for (speed, target) in [
            (80, laps as fn(i32) -> [f32; 3]),
            (160, laps),
            (80, away),
            (160, away),
        ] {
            let (mut registry, players, id) = monster([990.0, 0.0, 0.0]);
            let npc = registry.npcs.get_mut(&id).unwrap();
            npc.state = NpcStatus::Combat;
            npc.template.run_speed = speed;
            let there = (0..100).any(|tick| {
                let before = npc.xyz;
                // The next search has to wait as it does between ticks.
                let passed = Duration::from_millis(crate::NPC_TICK_MS);
                npc.path_retry_at = npc.path_retry_at.map(|at| at - passed);
                npc.chase(&players.lock(), target(tick), 80.0);
                assert!(
                    dist_sq_2d(before, npc.xyz) > 1.0,
                    "it stands at {before:?} in tick {tick}"
                );
                dist_sq_3d(npc.xyz, target(tick)) <= 80.0 * 80.0
            });
            assert!(there, "{speed}: it is at {:?}", npc.xyz);
        }
    }

    #[test]
    fn a_monster_that_waits_for_a_way_is_stopped_once() {
        let (mut registry, players, id) = monster([900.0, 0.0, 0.0]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        let (mailbox, mut inbox) = tokio::sync::mpsc::channel(256);
        players.lock().players.get_mut(&1).unwrap().mailbox = mailbox;
        let mut moves = |npc: &mut SpawnedNpc| -> Vec<i32> {
            for _ in 0..5 {
                npc.chase(&players.lock(), [1_100.0, 0.0, 0.0], 80.0);
            }
            std::iter::from_fn(|| inbox.try_recv().ok())
                .map(|frame| S_NPC_LOCATION::decode(&frame).unwrap().MoveType)
                .collect()
        };
        npc.path_retry_at = Some(Instant::now() + PATH_RETRY);
        let stopped = moves(npc);
        let (stop, walks) = stopped.split_last().unwrap();
        assert_eq!(*stop, NPC_MOVE_STOP);
        assert!((1..5).contains(&walks.len()), "{walks:?}");
        assert!(walks.iter().all(|&walk| walk == NPC_MOVE_WALK));
        // It goes on as soon as it may search.
        npc.path_retry_at = None;
        assert_eq!(moves(npc), [NPC_MOVE_WALK; 5]);
    }

    #[test]
    fn a_monster_gives_up_a_target_on_a_storey_it_cannot_get_to() {
        for beside in [0.0, 400.0] {
            let (mut registry, players, id) = monster([-1_250.0 + beside, -1_250.0, 0.0]);
            let npc = registry.npcs.get_mut(&id).unwrap();
            npc.spawn_xyz = [0.0; 3];
            chase(npc, &players, [-1_250.0, -1_250.0, 300.0]);
            assert!(npc.returning, "it stands at {:?}", npc.xyz);
        }
    }

    #[test]
    fn a_target_in_the_air_is_chased_on_the_ground() {
        let (mut registry, players, id) = monster([0.0; 3]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        for _ in 0..40 {
            npc.chase(&players.lock(), [300.0, 0.0, 120.0], 80.0);
        }
        assert!(!npc.returning && npc.xyz[0] > 250.0 && npc.xyz[2] == 0.0);
    }

    #[test]
    fn a_monster_that_stands_still_in_its_rage_is_done_with_a_step() {
        let (mut registry, players, id) = monster([0.0; 3]);
        let npc = registry.npcs.get_mut(&id).unwrap();
        // It rages on the spot for 72 seconds.
        npc.template.key = tera_datacenter::QuestNpc {
            hunting_zone_id: 726,
            template_id: 300,
        };
        let online = players.lock();
        assert!(!npc.step_to(&online, [200.0, 0.0, 0.0]) && npc.xyz[0] > 0.0);
        let place = npc.xyz;
        npc.enraged_until = Some(Instant::now() + std::time::Duration::from_secs(72));
        assert!(npc.step_to(&online, [200.0, 0.0, 0.0]) && npc.xyz == place);
    }

    #[test]
    fn a_scripted_move_goes_straight_up() {
        for x in [0.0, 0.5] {
            let (mut registry, players, id) = monster([0.0; 3]);
            let npc = registry.npcs.get_mut(&id).unwrap();
            let ticks = (1..50).find(|_| npc.step_to(&players.lock(), [x, 0.0, 200.0]));
            assert!(ticks.is_some_and(|ticks| ticks > 1));
            assert_eq!(npc.xyz, [x, 0.0, 200.0]);
        }
    }
}
