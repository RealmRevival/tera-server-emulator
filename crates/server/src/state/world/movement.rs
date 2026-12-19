// SPDX-License-Identifier: AGPL-3.0-only
//! Position changes, teleports, mounts and the companion.

use super::*;

impl Visit {
    pub(crate) fn reaction_motion(
        &self,
        code: u16,
        packet: &[u8],
    ) -> io::Result<Option<C_PLAYER_LOCATION>> {
        if !self.entered() {
            return Ok(None);
        }
        let (id, seq, xyz) = if code == opcode::C_UPDATE_REACTION_POS {
            let r = C_UPDATE_REACTION_POS::decode(packet)?;
            (r.BehaviorId, Some(r.Sequence), [r.X, r.Y, r.Z])
        } else {
            let r = C_NOTIFY_LOCATION_IN_REACTION::decode(packet)?;
            (r.BehaviorId, None, [r.X, r.Y, r.Z])
        };
        let mut online = self.online.lock();
        let Some(player) = online.players.get_mut(&self.character().Id) else {
            return Ok(None);
        };
        if player.hp <= 0
            || !player
                .reaction
                .as_mut()
                .is_some_and(|state| state.accept(id, seq, xyz))
        {
            return Ok(None);
        }
        self.reaction_report
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let [x, y, z] = xyz;
        Ok(Some(C_PLAYER_LOCATION {
            X: x,
            Y: y,
            Z: z,
            DestX: x,
            DestY: y,
            DestZ: z,
            Heading: self.state.heading,
            ..Default::default()
        }))
    }

    pub(crate) fn clear_reaction(&self) {
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.reaction = None;
        }
    }

    pub fn set_action_position(&mut self, xyz: [f32; 3], heading: i16) {
        self.state.xyz = xyz;
        self.state.heading = heading;
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.reaction = None;
            player.x = xyz[0];
            player.y = xyz[1];
            player.z = xyz[2];
            player.heading = heading;
        }
    }

    /// Discard map-local interactions immediately. The next topology may be
    /// the same zone and the player may still be within range of the old NPC.
    fn clear_interactions(&mut self) {
        (self.work_mailbox, self.work_inbox) = mpsc::channel(64);
        self.has_moved = false;
        self.dialogs.leave_space();
        self.gathering = Gathering::default();
        self.contracts.clear();
        self.companion_tick = None;
        self.item_sections.clear();
        self.work_objects.clear();
        self.visible_npcs.clear();
        self.encounter_deadline = None;
    }

    pub fn teleport_to(
        &mut self,
        zone: i32,
        xyz: [f32; 3],
        heading: i16,
    ) -> io::Result<Vec<Vec<u8>>> {
        // Like the historical teleport, the speed check measures its window first; the
        // teleport's own jump never counts.
        if self.movement_checks {
            let run_speed = f64::from(self.run_speed());
            let _ = self.speed_check.flush(|| run_speed);
        }
        self.unpublish();
        self.phase = VisitPhase::Transferring;
        self.clear_interactions();
        self.state.zone = zone;
        self.state.xyz = xyz;
        self.state.heading = heading;
        Ok(vec![
            S_LOAD_TOPO {
                Zone: zone,
                X: xyz[0],
                Y: xyz[1],
                Z: xyz[2],
                ..Default::default()
            }
            .encode()?,
        ])
    }

    pub fn set_mount(&mut self, vehicle_id: u32, skill_id: u32) -> io::Result<Vec<Vec<u8>>> {
        if self.mount_id == vehicle_id {
            return Ok(Vec::new());
        }
        // A run-speed change: the speed check measures the window at the old speed first.
        self.flush_speed_check()?;
        self.mount_id = vehicle_id;
        let frame = if vehicle_id == 0 {
            S_UNMOUNT_VEHICLE {
                GameId: self.game_id(),
                Skill: skill_id,
            }
            .encode()?
        } else {
            S_MOUNT_VEHICLE {
                GameId: self.game_id(),
                Id: vehicle_id,
                Skill: skill_id,
                ..Default::default()
            }
            .encode()?
        };
        self.broadcast_space_except(&frame);
        Ok(vec![frame])
    }

    pub fn set_companion(&mut self, companion: Option<S_SPAWN_NPC>) -> io::Result<Vec<Vec<u8>>> {
        let owner = self.character().Id;
        let mut online = self.online.lock();
        let Some(player) = online.players.get_mut(&owner) else {
            return Ok(Vec::new());
        };
        let mut frames = Vec::new();
        if let Some(previous) = &player.companion {
            frames.push(actors::despawn(previous).encode()?);
        }
        if let Some(actor) = &companion {
            frames.push(actor.encode()?);
        }
        player.companion = companion;
        self.companion_tick = None;
        online.reconcile_companions(owner)?;
        Ok(frames)
    }

    /// The player's companion actor, if one follows them.
    pub fn companion(&self) -> Option<S_SPAWN_NPC> {
        self.online
            .lock()
            .players
            .get(&self.character().Id)
            .and_then(|player| player.companion.clone())
    }

    pub fn move_companion(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let frame = companions::follow(&mut self.online.lock(), self.character().Id)?;
        self.companion_tick = frame.as_ref().map(|_| companions::next_tick());
        Ok(frame.into_iter().collect())
    }

    pub fn schedule_companion(&mut self) {
        if self.companion_tick.is_none()
            && self
                .online
                .lock()
                .players
                .get(&self.character().Id)
                .is_some_and(|player| player.companion.is_some())
        {
            self.companion_tick = Some(companions::next_tick());
        }
    }
}

/// The historical client–server gap: a report farther than this times the larger of the run
/// speed and 200 from the server's position is logged; the historical server does not refuse
/// it.
const POSITION_GAP: f32 = 1.5;
const POSITION_GAP_MIN_SPEED: f32 = 200.0;
/// A destination more than twice that gap from the reported position is logged too.
const DESTINATION_GAP: f32 = 2.0;
/// How far below the falling-out baseline a position must be to be recalled.
const FALL_BASELINE_MARGIN: f32 = 1.0;
/// Move types whose destination keeps its height (the historical server skips them).
const UNSNAPPED_MOVE_TYPES: [i32; 2] = [8, 9];

fn horizontal(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl Visit {
    pub(crate) fn set_movement_checks(&mut self, on: bool) {
        self.movement_checks = on;
    }

    /// Current run speed: the class base plus the stat, stance and mount bonuses.
    pub(crate) fn run_speed(&self) -> f32 {
        let (_, base) = crate::stat_sheet::class_base_speeds(self.character().Class);
        (i32::from(base) + self.run_speed_bonus()) as f32
    }

    /// Checks a movement report like the historical handler and returns the position to
    /// keep. Distances beyond the client–server gap are only logged; the height snaps to the
    /// floor within reach; the speed check samples the position and disconnects a speed hack
    /// (an error that closes the session), putting the player back first. Positions inside a
    /// reaction (`reaction`) are not sampled, like the historical reaction moves.
    pub(super) fn check_movement(
        &mut self,
        mut xyz: [f32; 3],
        destination: [f32; 3],
        move_type: i32,
        in_shuttle: bool,
        reaction: bool,
    ) -> io::Result<[f32; 3]> {
        let zone = self.state.zone;
        if self.movement_checks && !in_shuttle && !reaction && self.has_moved {
            let moved = horizontal(self.state.xyz, xyz);
            let ahead = horizontal(xyz, destination);
            let least = POSITION_GAP_MIN_SPEED * POSITION_GAP;
            if moved > least || ahead > least * DESTINATION_GAP {
                let gap = self.run_speed().max(POSITION_GAP_MIN_SPEED) * POSITION_GAP;
                if moved > gap {
                    tracing::info!(
                        character = self.character().Id,
                        moved,
                        gap,
                        "Movement report far from the server position"
                    );
                }
                if ahead > gap * DESTINATION_GAP {
                    tracing::info!(
                        character = self.character().Id,
                        ahead,
                        "Movement destination far from the reported position"
                    );
                }
            }
        }
        if !in_shuttle
            && !UNSNAPPED_MOVE_TYPES.contains(&move_type)
            && let Some(floor) = crate::game::terrain::snap_z(zone, xyz)
        {
            xyz[2] = floor;
        }
        if in_shuttle || reaction {
            // Boarding and reactions measure the window; their positions are not sampled.
            self.flush_speed_check()?;
        } else if self.movement_checks {
            // The run speed is only worked out when a window is measured.
            let mut check = std::mem::take(&mut self.speed_check);
            let verdict = check.sample(xyz, std::time::Instant::now(), || {
                f64::from(self.run_speed())
            });
            self.speed_check = check;
            self.speed_verdict(verdict)?;
        }
        Ok(xyz)
    }

    /// Measures the speed check's window, as skill starts, reactions and mount changes do.
    pub(crate) fn flush_speed_check(&mut self) -> io::Result<()> {
        if !self.movement_checks {
            return Ok(());
        }
        let run_speed = f64::from(self.run_speed());
        let verdict = self.speed_check.flush(|| run_speed);
        self.speed_verdict(verdict)
    }

    fn speed_verdict(&mut self, verdict: speed_check::Verdict) -> io::Result<()> {
        match verdict {
            speed_check::Verdict::Fine => Ok(()),
            speed_check::Verdict::Suspicious {
                window_speed,
                average,
            } => {
                tracing::info!(
                    character = self.character().Id,
                    window_speed,
                    average,
                    "Movement faster than the run speed"
                );
                Ok(())
            }
            speed_check::Verdict::Punish { back_to, average } => {
                tracing::warn!(
                    character = self.character().Id,
                    average,
                    "Disconnecting a speed hack"
                );
                self.set_action_position(back_to, self.state.heading);
                Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    "disconnected by the speed check",
                ))
            }
        }
    }

    /// Recalls a player who fell below a floating island (`area/fall_teleport.tsv`): like the
    /// historical falling-out check, a position more than a unit below the baseline teleports
    /// them at once, without damage.
    pub(super) fn fall_recall(&mut self, xyz: [f32; 3]) -> io::Result<Vec<Vec<u8>>> {
        let Some(fall) = tera_assets::fall_teleport(self.state.zone) else {
            return Ok(Vec::new());
        };
        if fall.check_height - xyz[2] <= FALL_BASELINE_MARGIN || self.vitals().hp <= 0 {
            return Ok(Vec::new());
        }
        if fall.recall_continent != self.state.zone {
            return self.teleport_to(fall.recall_continent, fall.recall, self.state.heading);
        }
        let _ = self.speed_check.flush(|| 0.0);
        self.set_action_position(fall.recall, self.state.heading);
        let moved = S_INSTANT_MOVE {
            GameId: self.game_id(),
            X: fall.recall[0],
            Y: fall.recall[1],
            Z: fall.recall[2],
            Heading: self.state.heading,
        }
        .encode()?;
        self.broadcast_space_except(&moved);
        Ok(vec![moved])
    }
}
