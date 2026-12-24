// SPDX-License-Identifier: AGPL-3.0-only
//! Position changes, teleports, mounts and followers.

use super::*;
use crate::followers::{self, Follower, FollowerKind};

impl Visit {
    pub(crate) fn reaction_motion(
        &mut self,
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
        let Some(mut reaction) = self.last_reaction(false) else {
            return Ok(None);
        };
        let zone = self.state.zone;
        let now = tokio::time::Instant::now();
        let free = |from, to| crate::game::terrain::thrown_reaches(zone, from, to);
        if !reaction.accept(id, seq, xyz, now, free) {
            return Ok(None);
        }
        {
            let mut online = self.online.lock();
            let player = online.players.get_mut(&self.character().Id);
            // Another hit may have started a new one meanwhile.
            let Some(running) = player
                .filter(|player| player.hp > 0)
                .and_then(|player| player.reaction.as_mut())
                .filter(|running| (running.id, running.ends) == (reaction.id, reaction.ends))
            else {
                return Ok(None);
            };
            *running = reaction;
        }
        // A stagger or knockback breaks off the reading of a scroll.
        self.combat.stop_reading();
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

    /// The stagger or knockdown the character is in or was in last; `take` it away.
    pub(crate) fn last_reaction(&self, take: bool) -> Option<crate::game::reactions::Reaction> {
        let mut online = self.online.lock();
        let player = online.players.get_mut(&self.character().Id)?;
        if take {
            player.reaction.take()
        } else {
            player.reaction
        }
    }

    /// The action other actors see the character play.
    pub(crate) fn published_action(&self) -> Option<crate::online::PlayerAction> {
        let online = self.online.lock();
        online.players.get(&self.character().Id)?.action.clone()
    }

    /// Whether other actors left work the session has not taken up yet.
    pub(crate) fn has_work(&self) -> bool {
        !self.work_inbox.is_empty()
    }

    /// Where other actors see the character: a hit puts it on the way of its skill before the
    /// session knows.
    pub(crate) fn published_place(&self) -> [f32; 3] {
        let online = self.online.lock();
        online
            .players
            .get(&self.character().Id)
            .map_or(self.state.xyz, |player| [player.x, player.y, player.z])
    }

    pub fn set_action_position(&mut self, xyz: [f32; 3], heading: i16) {
        self.falling_from = None;
        self.state.xyz = xyz;
        self.state.heading = heading;
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            player.x = xyz[0];
            player.y = xyz[1];
            player.z = xyz[2];
            player.heading = heading;
        }
    }

    /// Whether the player is moving. The client reports a movement at least once a second and its
    /// end with a stop. A movement that a skill cuts short ends without one, so an older report
    /// says nothing any more.
    pub(crate) fn moving(&self) -> bool {
        self.moving_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
    }

    /// Discard map-local interactions immediately. The next topology may be
    /// the same zone and the player may still be within range of the old NPC.
    fn clear_interactions(&mut self) {
        (self.work_mailbox, self.work_inbox) = mpsc::channel(64);
        self.has_moved = false;
        self.moving_at = None;
        self.fall_recall_at = None;
        self.fall_last = None;
        self.falling_from = None;
        self.dialogs.leave_space();
        crate::gathering::let_go(self);
        self.gathering = Gathering::default();
        self.contracts.clear();
        self.follower_tick = None;
        self.outing.end();
        self.item_sections.clear();
        self.work_objects.clear();
        self.visible_npcs.clear();
        self.encounter_deadline = None;
    }

    /// Takes the character to a place and lets its client load the map. A dungeon is entered from
    /// outside only: whoever is in a copy that is not its own any more comes out instead of
    /// moving about in it.
    pub fn teleport_to(
        &mut self,
        zone: i32,
        xyz: [f32; 3],
        heading: i16,
    ) -> io::Result<Vec<Vec<u8>>> {
        let (zone, xyz, heading) = if zone == self.state.zone && self.is_stranger_here() {
            crate::dungeons::exit_of(zone)
        } else {
            (zone, xyz, heading)
        };
        let mut frames = crate::fishing::stop(self)?;
        // The client loads the map on foot.
        frames.extend(self.set_mount(0, 0)?);
        self.stand();
        frames.extend(self.cancel_abnormalities(CancelCondition::Teleported)?);
        // The journey ends the running skill, and what lasts as long as it.
        if let Some(skill) = self.combat.active_skill_id() {
            frames.extend(self.skill_ended(crate::combat::skill_template(skill))?);
        }
        frames.extend(self.leave_auras_of_others()?);
        // Within a zone the territories themselves notice who left.
        if zone != self.state.zone {
            frames.extend(self.leave_abnormal_territories()?);
        }
        self.unpublish();
        self.phase = VisitPhase::Transferring;
        self.reviving_here = false;
        self.clear_interactions();
        self.flight = None;
        self.jump = None;
        self.count_rest();
        self.rest = None;
        self.landed = false;
        self.state.zone = zone;
        self.state.xyz = xyz;
        self.state.heading = heading;
        // What the client reports after loading the map comes from there.
        self.way.arrived(None);
        let id = self.character().Id;
        let copy = self.parties.lock().moved(id, zone)?;
        let mut online = self.online.lock();
        let match_copy = online.battlegrounds.copy_for(id, zone);
        if match_copy.is_none() && online.battlegrounds.fights_somewhere(id) {
            online.leave_battleground(id, tokio::time::Instant::now())?;
        }
        let copy = copy.or(match_copy);
        match copy {
            Some(copy) => online.instances.insert(id, (zone, copy)),
            None => online.instances.remove(&id),
        };
        drop(online);
        frames.push(
            S_LOAD_TOPO {
                Zone: zone,
                X: xyz[0],
                Y: xyz[1],
                Z: xyz[2],
                ..Default::default()
            }
            .encode()?,
        );
        Ok(frames)
    }

    /// Mounts `vehicle_id`, or gets off with 0.
    pub fn set_mount(&mut self, vehicle_id: u32, skill_id: u32) -> io::Result<Vec<Vec<u8>>> {
        if self.mount_id == vehicle_id && (vehicle_id == 0 || self.mount_skill == skill_id) {
            return Ok(Vec::new());
        }
        // Nobody gets on in the air.
        if vehicle_id != 0 && self.airborne() {
            return Ok(Vec::new());
        }
        self.pace_changed();
        let mut frames = self.fold_wings()?;
        self.mount_id = vehicle_id;
        self.mount_skill = skill_id;
        // Whoever comes near from now on sees the player in the saddle.
        if let Some(player) = self.online.lock().players.get_mut(&self.character().Id) {
            Arc::make_mut(&mut player.avatar).Mount = vehicle_id as i32;
        }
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
        // The client runs at the speed of its stats.
        frames.extend([frame, self.build_stat_update().encode()?]);
        frames.extend(self.spread_wings()?);
        Ok(frames)
    }

    /// Replaces the follower of one kind; the frames are for its owner.
    pub fn set_follower(
        &mut self,
        kind: FollowerKind,
        follower: Option<Follower>,
    ) -> io::Result<Vec<Vec<u8>>> {
        let owner = self.character().Id;
        let mut online = self.online.lock();
        let Some(player) = online.players.get_mut(&owner) else {
            return Ok(Vec::new());
        };
        let mut frames = Vec::new();
        if let Some(index) = player.followers.iter().position(|old| old.kind() == kind) {
            let old = player.followers.remove(index);
            frames.push(old.dismiss()?);
        }
        if let Some(new) = follower {
            frames.push(new.spawn(followers::SUMMON)?);
            player.followers.push(new);
        }
        online.reconcile_followers(owner)?;
        Ok(frames)
    }

    /// Everyone who follows the player now.
    pub(crate) fn followers(&self) -> Vec<Follower> {
        let online = self.online.lock();
        let player = online.players.get(&self.character().Id);
        player.map_or_else(Vec::new, |player| player.followers.clone())
    }

    fn follower<T>(&self, read: impl Fn(&Follower) -> Option<T>) -> Option<T> {
        let online = self.online.lock();
        let player = online.players.get(&self.character().Id)?;
        player.followers.iter().find_map(read)
    }

    /// The NPC the player escorts.
    pub fn escorted(&self) -> Option<S_SPAWN_NPC> {
        self.follower(|follower| match follower {
            Follower::Escort(actor) => Some(actor.clone()),
            Follower::Companion(_) => None,
        })
    }

    /// The companion that is out, by its own ID.
    pub fn companion_id(&self) -> Option<u64> {
        self.companion().map(|actor| actor.CompanionId)
    }

    /// The companion that is out.
    pub(crate) fn companion(&self) -> Option<S_REQUEST_SPAWN_SERVANT> {
        self.follower(|follower| match follower {
            Follower::Companion(actor) => Some(actor.clone()),
            Follower::Escort(_) => None,
        })
    }

    /// Changes what everybody who meets the companion from now on is told about it.
    pub(crate) fn change_companion(&self, change: impl FnOnce(&mut S_REQUEST_SPAWN_SERVANT)) {
        let mut online = self.online.lock();
        let player = online.players.get_mut(&self.character().Id);
        let followers = player.into_iter().flat_map(|player| &mut player.followers);
        let mut companions = followers.filter_map(|follower| match follower {
            Follower::Companion(actor) => Some(actor),
            Follower::Escort(_) => None,
        });
        if let Some(actor) = companions.next() {
            change(actor);
        }
    }

    pub fn move_followers(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let frames = followers::follow(
            &mut self.online.lock(),
            self.character().Id,
            self.outing.goal(),
        )?;
        self.follower_tick = (!frames.is_empty()).then(followers::next_tick);
        Ok(frames)
    }

    pub fn schedule_followers(&mut self) {
        if self.follower_tick.is_none()
            && self
                .online
                .lock()
                .players
                .get(&self.character().Id)
                .is_some_and(|player| !player.followers.is_empty())
        {
            self.follower_tick = Some(followers::next_tick());
        }
    }
}

/// Allowed client–server gap: a report farther than this times the larger of the run
/// speed and 200 from the server's position is logged without refusing it.
const POSITION_GAP: f32 = 1.5;
const POSITION_GAP_MIN_SPEED: f32 = 200.0;
/// A destination more than twice that gap from the reported position is logged too.
const DESTINATION_GAP: f32 = 2.0;
/// How far below the falling-out baseline a position must be to be recalled, and how much
/// lower than the previous report it must be to count as falling.
const FALL_BASELINE_MARGIN: f32 = 1.0;
/// Maximum fall speed (units per second).
pub(crate) const FALL_SPEED: f32 = 600.0;
/// Falling, and falling after a jump.
const FALL_MOVE_TYPES: [i32; 2] = [2, 10];
/// The move type of a report that ends a movement.
pub(super) const MOVE_STOP: i32 = 7;
/// Swimming, and leaving the water.
const SWIM_MOVE_TYPES: [i32; 2] = [8, 9];
/// Fall damage: the height that is free (`MoveConfig@fallingDamageHeight` in the client's
/// `WorldData`), then the share of the maximum HP each further unit of height costs.
const FALL_DAMAGE_HEIGHT: f32 = 400.0;
const FALL_DAMAGE_UNIT: f32 = 30.0;
const FALL_DAMAGE_RATE: f64 = 0.03;

/// The HP a fall from `height` costs.
pub(super) fn fall_cost(height: f32, max_hp: i64) -> i64 {
    let units = ((height - FALL_DAMAGE_HEIGHT) / FALL_DAMAGE_UNIT).floor();
    let share = f64::from(units.max(0.0)) * FALL_DAMAGE_RATE;
    (max_hp as f64 * share).ceil() as i64
}

/// Whether a report of this kind comes from somebody who falls.
pub(super) fn is_fall(move_type: i32) -> bool {
    FALL_MOVE_TYPES.contains(&move_type)
}

/// Whether a report of this kind comes from somebody in the water. Its height is its own.
pub(super) fn is_swimming(move_type: i32) -> bool {
    SWIM_MOVE_TYPES.contains(&move_type)
}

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

    /// Checks a movement report and returns the position to keep, its way, and whether a floor is
    /// in reach there. The height snaps to that floor. Distances beyond the client–server gap
    /// are only logged. A player who is faster than it can be is disconnected (an error that
    /// closes the session). Shuttles and reactions (`carried`) move the player by themselves.
    pub(super) fn check_movement(
        &mut self,
        mut xyz: [f32; 3],
        destination: [f32; 3],
        move_type: i32,
        in_shuttle: bool,
        carried: bool,
    ) -> io::Result<([f32; 3], Option<way::Leg>, bool)> {
        let zone = self.state.zone;
        if self.movement_checks && !carried && self.has_moved {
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
        let floor = (!in_shuttle && !is_swimming(move_type))
            .then(|| crate::game::terrain::snap_z(zone, xyz))
            .flatten();
        if let Some(floor) = floor {
            xyz[2] = floor;
        }
        let leg = if carried || self.flying() {
            self.way.arrived(Some(xyz));
            None
        } else {
            self.go(xyz, false)?
        };
        Ok((xyz, leg, floor.is_some()))
    }

    /// Something has changed how fast the player is.
    pub(crate) fn pace_changed(&mut self) {
        self.way.pace_changed();
    }

    /// The player starts a skill, which may carry it farther than the server knows.
    pub(crate) fn carried_by_skill(&mut self) {
        self.way.cast();
    }

    /// The server has put the player where it is now, and the client may not know it yet.
    pub(crate) fn moved_by_server(&mut self) {
        self.way.moved(self.state.xyz, Instant::now());
    }

    /// Puts the player somewhere else on its map, for everybody to see.
    pub(super) fn move_at_once(&mut self, to: [f32; 3]) -> io::Result<Vec<u8>> {
        self.set_action_position(to, self.state.heading);
        self.moved_by_server();
        let moved = S_INSTANT_MOVE {
            GameId: self.game_id(),
            X: to[0],
            Y: to[1],
            Z: to[2],
            Heading: self.state.heading,
        }
        .encode()?;
        self.broadcast_space_except(&moved);
        Ok(moved)
    }

    /// Follows a fall through the movement reports and applies its damage on landing: past
    /// [`FALL_DAMAGE_HEIGHT`], each [`FALL_DAMAGE_UNIT`] costs [`FALL_DAMAGE_RATE`] of the
    /// maximum HP. Water, shuttles and reactions (`carried`) break a fall.
    pub(super) fn fall_damage(
        &mut self,
        z: f32,
        move_type: i32,
        carried: bool,
    ) -> io::Result<Vec<Vec<u8>>> {
        if carried || is_swimming(move_type) {
            self.falling_from = None;
            return Ok(Vec::new());
        }
        if FALL_MOVE_TYPES.contains(&move_type) {
            self.falling_from = Some(self.falling_from.map_or(z, |top| top.max(z)));
            return Ok(Vec::new());
        }
        let Some(top) = self.falling_from.take() else {
            return Ok(Vec::new());
        };
        self.pay_fall(top - z)
    }

    /// The damage of a fall from `height`.
    pub(super) fn pay_fall(&mut self, height: f32) -> io::Result<Vec<Vec<u8>>> {
        let mut vitals = self.vitals();
        let damage = fall_cost(height, vitals.max_hp);
        let spared = self.carries(tera_assets::effects::AbnormalityEffectType::FallImmunity);
        if damage <= 0 || vitals.hp <= 0 || spared {
            return Ok(Vec::new());
        }
        let softer = self
            .catalog
            .passive_fall_damage(&self.active_passivity_ids());
        let damage = (damage as f64 * softer).ceil() as i64;
        let damage = self.damage_guard.limit(damage, vitals.hp);
        let damage = match self.online.lock().players.get_mut(&self.character().Id) {
            Some(player) => player.spare(damage, vitals.hp),
            None => damage,
        };
        if damage <= 0 {
            return Ok(Vec::new());
        }
        vitals.hp = (vitals.hp - damage).max(0);
        self.suffer(damage);
        let died = vitals.hp == 0;
        let mut frames = self.apply_vitals(vitals)?;
        if died {
            self.fell = true;
            frames.extend(self.show_death()?);
        }
        Ok(frames)
    }

    /// Recalls a player who fell below a floating island (`area/fall_teleport.tsv`):
    /// a position more than a unit below the baseline teleports
    /// them at once, without damage. A player falling above it (lower than the previous
    /// report) is expected to cross at the maximum fall speed; when that is at least the
    /// minimum delay away, a recall is reserved at the crossing, within the delay bounds, so it
    /// comes even if the client stops reporting. Landing cancels the reservation.
    pub(super) fn fall_recall(&mut self, xyz: [f32; 3]) -> io::Result<Vec<Vec<u8>>> {
        let now = tokio::time::Instant::now();
        let previous = self.fall_last.replace((now, xyz[2]));
        let Some(fall) = tera_assets::fall_teleport(self.state.zone) else {
            self.fall_recall_at = None;
            return Ok(Vec::new());
        };
        if self.vitals().hp <= 0 {
            return Ok(Vec::new());
        }
        if fall.check_height - xyz[2] > FALL_BASELINE_MARGIN {
            return self.recall_fallen(fall);
        }
        match previous {
            Some((then, before)) if before - xyz[2] > FALL_BASELINE_MARGIN => {
                if self.fall_recall_at.is_none() {
                    let above = (before - fall.check_height).max(0.0);
                    let crossing = Duration::from_secs_f32(above / FALL_SPEED);
                    let (least, most) = (
                        Duration::from_millis(u64::from(fall.delay_min_ms)),
                        Duration::from_millis(u64::from(fall.delay_max_ms)),
                    );
                    if then + crossing <= now {
                        return self.recall_fallen(fall);
                    }
                    if crossing >= least {
                        self.fall_recall_at = Some(then + crossing.clamp(least, most));
                    }
                }
            }
            _ => self.fall_recall_at = None,
        }
        Ok(Vec::new())
    }

    /// The reserved recall of a player still falling when it comes due.
    pub(crate) fn reserved_fall_recall(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.fall_recall_at = None;
        match tera_assets::fall_teleport(self.state.zone) {
            Some(fall) if self.vitals().hp > 0 => self.recall_fallen(fall),
            _ => Ok(Vec::new()),
        }
    }

    fn recall_fallen(&mut self, fall: tera_assets::FallTeleport) -> io::Result<Vec<Vec<u8>>> {
        self.fall_recall_at = None;
        self.fall_last = None;
        // Whatever carried the player ends with the fall.
        let _ = self.last_reaction(true);
        if fall.recall_continent != self.state.zone {
            return self.teleport_to(fall.recall_continent, fall.recall, self.state.heading);
        }
        self.stand();
        Ok(vec![self.move_at_once(fall.recall)?])
    }
}
