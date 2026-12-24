// SPDX-License-Identifier: AGPL-3.0-only
//! Projectiles of NPC skills (`ProjectileSkill`): objects of their own that fly, follow their
//! target or lie on the ground, strike on their own clock and outlive the skill that made them.
//!
//! ```text
//! way of a flying one = from the muzzle towards where the target stood when the skill began
//! place of one for a target = the ground under that target when it is launched
//! ```

use super::super::fights::Side;
use super::super::gifts::{Aftermath, DueGift};
use super::super::summons::DueCall;
use super::*;
use crate::game::{hit_area::facing, npcs::WorldSpace, terrain};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tera_datacenter::NpcProjectile;

#[cfg(test)]
mod tests;

/// A projectile that follows its target ends this close to it.
const ARRIVAL: f32 = 50.0;
/// Farthest the ground may lie from where a projectile is put for it to lie on the ground.
const GROUND_REACH: f32 = 200.0;
/// Projectiles act together at least this long apart, so that many of them do not wake the
/// simulation one by one (emulator choice). Their places are those of their own moments.
const PAUSE: Duration = Duration::from_millis(20);
/// A new destination is told to the client once it is this far from the last one (emulator
/// choice).
const NOTABLE_TURN: f32 = 20.0;

/// The middle of a body: what projectiles are aimed at.
pub(super) fn middle(body: Body) -> [f32; 3] {
    let [x, y, z] = body.center;
    [x, y, z + body.height * 0.5]
}

/// What a projectile follows, or is put under: a player, or an NPC.
#[derive(Clone, Copy)]
struct Target(i32, Option<u64>);

/// A projectile an NPC sends off now.
pub(in crate::game::npcs) struct Launched {
    npc: u64,
    launch: NpcLaunch,
    projectile: Arc<NpcProjectile>,
    /// The skill, for the condition of its launch.
    skill: (u16, u32, u32),
    at: Instant,
    xyz: [f32; 3],
    heading: i16,
    aim: [f32; 3],
    target: Option<Target>,
}

impl Launched {
    /// The projectile `impact` of the attack launches, if it does.
    pub(super) fn by(
        npc: &SpawnedNpc,
        attack: &ActiveNpcAttack,
        impact: &NpcImpact,
    ) -> Option<Self> {
        let launch = impact.launch?;
        let skill_id = (attack.skill_id & 0xFFFF) as u32;
        let mut skills = npc.attack_skills.iter();
        let skill = skills.find(|skill| skill.skill_id == skill_id)?;
        let key = npc.template.key.skill_lender();
        Some(Self {
            npc: npc.game_id,
            launch,
            projectile: skill.projectile(launch.skill_id)?.clone(),
            skill: (key.hunting_zone_id, key.template_id, skill_id),
            at: impact.at,
            xyz: attack.position_at(impact.at),
            heading: attack.heading,
            aim: attack.aim,
            target: Some(Target(attack.target_id, attack.target_npc)),
        })
    }
}

/// A projectile in the world.
struct Projectile {
    /// It strikes from where it is; its impacts are those of the projectile, latest first.
    strike: ActiveNpcAttack,
    space: WorldSpace,
    owner: u64,
    data: Arc<NpcProjectile>,
    /// Direction and speed; one that lies still has no speed.
    way: [f32; 3],
    speed: f32,
    /// When it was last moved.
    moved_at: Instant,
    ends_at: Instant,
    follows: Option<Target>,
    told: [f32; 3],
    through_walls: bool,
    /// The players whose client has it.
    seen_by: HashSet<i32>,
}

/// The bodies of the villagers and of the other NPCs that a side may meet, looked up once for all
/// projectiles that act together.
type Bodies = HashMap<(Side, bool), Vec<(u64, Body)>>;

/// What became of a projectile after a step.
enum Step {
    Goes(Instant),
    Ends { hit: bool },
}

impl Projectile {
    fn lies(&self) -> bool {
        self.speed <= 0.0
    }

    /// Its next strike or its end.
    fn next_at(&self) -> Instant {
        let strike = self.strike.impacts.last().map(|impact| impact.at);
        let gift = self.strike.gifts.last().map(|due| due.at);
        let gift = gift
            .into_iter()
            .chain(self.strike.calls.last().map(|due| due.at))
            .min();
        let next = strike.into_iter().chain(gift).min();
        next.map_or(self.ends_at, |at| at.min(self.ends_at))
    }

    /// Flies on until `at`, unless it does not see the end of that stretch: a wall stops it.
    fn advance(&mut self, at: Instant, sees: impl Fn([f32; 3], [f32; 3]) -> bool) -> bool {
        let time = at.saturating_duration_since(self.moved_at).as_secs_f32();
        self.moved_at = at;
        if self.lies() || time <= 0.0 {
            return true;
        }
        let from = self.strike.start_xyz;
        let to = ahead(from, self.way, self.speed * time);
        if !self.through_walls && !sees(from, to) {
            return false;
        }
        self.strike.start_xyz = to;
        true
    }

    fn tell(&self, online: &Online, frame: &[u8]) {
        self.tell_these(online, &self.seen_by, frame);
    }

    fn tell_these<'a>(
        &self,
        online: &Online,
        players: impl IntoIterator<Item = &'a i32>,
        frame: &[u8],
    ) {
        for id in players {
            if let Some(player) = online.players.get(id)
                && self.space.contains_player(player)
            {
                let _ = player.mailbox.try_send(frame.to_vec());
            }
        }
    }

    fn spawn_frame(&self, id: u64, npc: &SpawnedNpc, dest: [f32; 3]) -> std::io::Result<Vec<u8>> {
        let [x, y, z] = self.strike.start_xyz;
        S_SPAWN_PROJECTILE {
            Id: id,
            HuntingZone: u32::from(npc.template.key.hunting_zone_id),
            SkillId: self.strike.skill_id,
            X: x,
            Y: y,
            Z: z,
            DestX: dest[0],
            DestY: dest[1],
            DestZ: dest[2],
            Moving: !self.lies(),
            Speed: self.speed,
            Owner: self.owner,
            TemplateId: npc.template.key.skill_lender().template_id as i32,
            VelocityType: 0,
            Acceleration: 0.0,
            Heading: self.strike.heading,
            ProjectileSpeed: self.data.rate,
            FlyingDistance: self.speed * (self.ends_at - self.moved_at).as_secs_f32(),
            EffectScale: npc.template.scale,
        }
        .encode()
    }
}

fn ahead(from: [f32; 3], way: [f32; 3], distance: f32) -> [f32; 3] {
    std::array::from_fn(|axis| from[axis] + way[axis] * distance)
}

/// The direction from one point to another, `None` when they are the same.
fn direction(from: [f32; 3], to: [f32; 3]) -> Option<[f32; 3]> {
    let way: [f32; 3] = std::array::from_fn(|axis| to[axis] - from[axis]);
    let length = way.iter().map(|part| part * part).sum::<f32>().sqrt();
    (length > 0.01).then(|| way.map(|part| part / length))
}

/// `way` turned by `degrees` around the upright axis.
fn turned(way: [f32; 3], degrees: f32) -> [f32; 3] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [
        way[0] * cos - way[1] * sin,
        way[0] * sin + way[1] * cos,
        way[2],
    ]
}

/// The projectiles of all NPCs.
#[derive(Default)]
pub(in crate::game::npcs) struct Projectiles {
    live: HashMap<u64, Projectile>,
    due: BinaryHeap<Reverse<(Instant, u64)>>,
    /// When they last acted.
    acted_at: Option<Instant>,
}

impl Projectiles {
    /// When the next of them acts.
    pub(super) fn next_due(&self) -> Option<Instant> {
        let &Reverse((at, _)) = self.due.peek()?;
        Some(self.acted_at.map_or(at, |acted| at.max(acted + PAUSE)))
    }

    fn insert(&mut self, id: u64, projectile: Projectile) {
        self.due.push(Reverse((projectile.next_at(), id)));
        self.live.insert(id, projectile);
    }
}

impl NpcRegistry {
    /// Sends off the projectiles NPCs have launched and lets all of them act until `now`.
    pub(in crate::game::npcs) fn advance_projectiles(&mut self, online: &mut Online, now: Instant) {
        if self.launched.is_empty()
            && self
                .projectiles
                .due
                .peek()
                .is_none_or(|&Reverse((at, _))| at > now)
        {
            return;
        }
        self.projectiles.acted_at = Some(now);
        let catalog = self.catalog.clone();
        let mut bodies = Bodies::new();
        loop {
            for launched in std::mem::take(&mut self.launched) {
                self.launch(online, &launched, catalog.as_deref());
            }
            let Some(&Reverse((at, id))) = self.projectiles.due.peek() else {
                break;
            };
            if at > now {
                break;
            }
            self.projectiles.due.pop();
            let Some(mut projectile) = self.projectiles.live.remove(&id) else {
                continue;
            };
            let own = (id, &mut projectile);
            match self.act(online, own, at, catalog.as_deref(), &mut bodies) {
                Step::Goes(next) => {
                    self.projectiles.live.insert(id, projectile);
                    self.projectiles.due.push(Reverse((next, id)));
                }
                Step::Ends { hit } => end(online, id, &projectile, hit),
            }
        }
    }

    /// Lets the projectiles go whose NPC is gone or fights no more. Whether one lies on after
    /// the death of its NPC is an emulator choice: it goes, and one in the air still arrives.
    pub(in crate::game::npcs) fn drop_abandoned_projectiles(&mut self, online: &Online) {
        let npcs = &self.npcs;
        self.projectiles.live.retain(|&id, projectile| {
            let kept = npcs.get(&projectile.owner).is_some_and(|npc| {
                let fights = npc.aggro_target.is_some() || npc.npc_target.is_some();
                !projectile.lies() || (npc.alive && (fights || npc.active_attack.is_some()))
            });
            if !kept {
                end(online, id, projectile, false);
            }
            kept
        });
    }

    /// Shows what lies on the ground to the players who see its NPC now but do not have it yet, and
    /// takes it from those who no longer do. What flies is over before it matters.
    pub(in crate::game::npcs) fn show_lying_projectiles(&mut self, online: &Online) {
        let npcs = &self.npcs;
        for (&id, projectile) in &mut self.projectiles.live {
            let Some(npc) = npcs.get(&projectile.owner) else {
                continue;
            };
            if !projectile.lies() {
                continue;
            }
            let space = projectile.space;
            let sees = |player: &crate::online::Player| {
                space.contains_player(player) && player.visible_npcs.contains(&projectile.owner)
            };
            let gone: Vec<i32> = projectile
                .seen_by
                .iter()
                .copied()
                .filter(|id| !online.players.get(id).is_some_and(sees))
                .collect();
            let new: Vec<i32> = online
                .players
                .within(space)
                .filter(|player| !projectile.seen_by.contains(&player.id) && sees(player))
                .map(|player| player.id)
                .collect();
            if !gone.is_empty()
                && let Ok(frame) = end_frame(id, false)
            {
                projectile.tell_these(online, &gone, &frame);
            }
            if !new.is_empty()
                && let Ok(frame) = projectile.spawn_frame(id, npc, projectile.strike.start_xyz)
            {
                projectile.tell_these(online, &new, &frame);
            }
            for id in gone {
                projectile.seen_by.remove(&id);
            }
            projectile.seen_by.extend(new);
        }
    }

    /// The client of `player` gets these NPCs anew, after a loading screen or from afar: it has
    /// none of their projectiles any more.
    pub fn forget_projectiles(&mut self, player: i32, npcs: &HashSet<u64>) {
        for projectile in self.projectiles.live.values_mut() {
            if npcs.contains(&projectile.owner) {
                projectile.seen_by.remove(&player);
            }
        }
    }

    /// The body of a target that can still be struck. What `owner` sends off follows nobody
    /// through the air whom the owner cannot reach itself.
    fn target_body(
        &self,
        online: &Online,
        (space, owner): (WorldSpace, Option<&SpawnedNpc>),
        target: Target,
    ) -> Option<Body> {
        if let Some(id) = target.1 {
            let npc = self.npcs.get(&id)?;
            return (npc.alive && npc.space == space).then(|| npc.body());
        }
        let player = online.players.get(&target.0)?;
        let reached = owner.map_or(player.targetable(), |npc| npc.can_reach(player));
        (reached && space.contains_player(player))
            .then(|| player_body([player.x, player.y, player.z]))
    }

    /// Whom a launch is for: the target, or every player in range who meets its condition.
    fn launch_targets(
        &self,
        online: &Online,
        (npc, launched): (&SpawnedNpc, &Launched),
        catalog: Option<&tera_datacenter::RuntimeCatalog>,
    ) -> Vec<([f32; 3], Option<Target>)> {
        let within = launched.launch.everyone_within;
        if within <= 0.0 {
            return vec![(launched.aim, launched.target)];
        }
        let place = launched.launch.place;
        let condition = place.and_then(|at| tera_assets::npc_target_condition(launched.skill, at));
        online
            .players
            .within(npc.space)
            .filter(|player| {
                let at = [player.x, player.y, player.z];
                npc.can_reach(player)
                    && player.visible_npcs.contains(&npc.game_id)
                    && dist_sq_3d(launched.xyz, at) <= within * within
                    && condition.is_none_or(|condition| {
                        let subject = Subject::player(player, catalog);
                        subject.is_taken(condition) && subject.is_struck(condition)
                    })
            })
            .map(|player| {
                let body = player_body([player.x, player.y, player.z]);
                (middle(body), Some(Target(player.id, None)))
            })
            .collect()
    }

    fn launch(
        &mut self,
        online: &Online,
        launched: &Launched,
        catalog: Option<&tera_datacenter::RuntimeCatalog>,
    ) {
        let Some(npc) = self.npcs.get(&launched.npc) else {
            return;
        };
        let launch = &launched.launch;
        let zone = npc.space.zone_id();
        let scale = npc.template.scale;
        let side = facing(launched.heading) + launch.angle.to_radians();
        let [x, y, z] = ahead(
            launched.xyz,
            [side.cos(), side.sin(), 0.0],
            launch.distance * scale,
        );
        let muzzle = [x, y, z + launch.height * scale];
        let mut sent = Vec::new();
        for (aim, target) in self.launch_targets(online, (npc, launched), catalog) {
            let body = target
                .filter(|_| launch.homing)
                .map(|target| self.target_body(online, (npc.space, Some(npc)), target));
            // Nobody is there to follow any more.
            if matches!(body, Some(None)) {
                continue;
            }
            let from;
            let mut way = [0.0; 3];
            let mut heading = launched.heading;
            if launch.speed > 0.0 {
                // It leaves only when nothing stands between it and its aim.
                if !launch.through_walls && !terrain::sees(zone, muzzle, aim) {
                    continue;
                }
                let straight = facing(launched.heading);
                let line = direction(muzzle, aim);
                way = turned(
                    line.unwrap_or([straight.cos(), straight.sin(), 0.0]),
                    launch.turn,
                );
                heading = super::super::heading_toward([0.0; 3], way);
                from = muzzle;
            } else if let Some(Some(body)) = body {
                let ground = terrain::ground_below(zone, middle(body))
                    .filter(|ground| (ground - body.center[2]).abs() <= GROUND_REACH);
                let [x, y, z] = body.center;
                from = [x, y, ground.unwrap_or(z)];
            } else {
                from = terrain::walk_reachable(zone, launched.xyz, muzzle, false).end;
            }
            sent.push(launched.projectile(npc, (from, way, heading), target));
        }
        for projectile in sent {
            let Some(npc) = self.npcs.get(&launched.npc) else {
                return;
            };
            let id = crate::game::combat::next_projectile_id();
            let mut projectile = projectile;
            projectile.seen_by = online
                .players
                .within(npc.space)
                .filter(|player| player.visible_npcs.contains(&npc.game_id))
                .map(|player| player.id)
                .collect();
            let from = projectile.strike.start_xyz;
            let dest = match launch.homing && !projectile.lies() {
                true => launched.aim,
                false => ahead(from, projectile.way, launch.range),
            };
            projectile.told = dest;
            if let Ok(frame) = projectile.spawn_frame(id, npc, dest) {
                projectile.tell(online, &frame);
            }
            self.projectiles.insert(id, projectile);
        }
    }

    /// Moves `projectile` to where it is at `at` and lets it strike when it is time. It strikes only
    /// where it is at its beats: a fast one passes over whoever stands between two of them.
    fn act(
        &mut self,
        online: &mut Online,
        (id, projectile): (u64, &mut Projectile),
        at: Instant,
        catalog: Option<&tera_datacenter::RuntimeCatalog>,
        bodies: &mut Bodies,
    ) -> Step {
        let over = Step::Ends { hit: false };
        let zone = projectile.strike.zone;
        if !projectile.advance(at, |from, to| terrain::sees(zone, from, to)) {
            return over;
        }
        // What it gives is told with the next tick, and only while its NPC lives.
        while let Some(due) = projectile.strike.gifts.pop_if(|due| due.at <= at) {
            if due.at <= projectile.ends_at
                && let Some(npc) = self.npcs.get_mut(&projectile.owner)
            {
                npc.aftermath.push(Aftermath::Gift {
                    origin: projectile.strike.start_xyz,
                    heading: projectile.strike.heading,
                    due: Box::new(due),
                });
            }
        }
        while let Some(due) = projectile.strike.calls.pop_if(|due| due.at <= at) {
            if due.at <= projectile.ends_at
                && let Some(npc) = self.npcs.get_mut(&projectile.owner)
            {
                let aim = projectile.strike.target_id;
                npc.aftermath.push(Aftermath::Call(due.call, aim));
            }
        }
        let due = |it: &NpcImpact| it.at <= at && it.at <= projectile.ends_at;
        if !projectile.strike.impacts.last().is_some_and(due) {
            return if at >= projectile.ends_at {
                over
            } else {
                Step::Goes(projectile.next_at())
            };
        }
        let impact = projectile.strike.impacts.pop().unwrap();
        let Some(npc) = self.npcs.get(&projectile.owner) else {
            return over;
        };
        let strike = &projectile.strike;
        if let Some(launch) = impact.launch
            && let Some(next) = projectile.data.skill.projectile(launch.skill_id)
        {
            let key = npc.template.key.skill_lender();
            let skill = projectile.data.skill.skill_id;
            self.launched.push(Launched {
                npc: npc.game_id,
                launch,
                projectile: next.clone(),
                skill: (key.hunting_zone_id, key.template_id, skill),
                at,
                xyz: strike.start_xyz,
                heading: strike.heading,
                aim: ahead(strike.start_xyz, projectile.way, 100.0),
                target: None,
            });
        }
        let on_npcs = if impact.areas.is_empty() {
            Vec::new()
        } else {
            let candidates = self.candidates(npc, &impact, catalog, bodies);
            npc_hits(npc, strike, &impact, candidates, catalog)
        };
        let obstacles = match impact.pushes() {
            true => self.obstacles(npc.space, None),
            false => Obstacles::default(),
        };
        let hits = resolve_attack_hit(
            npc,
            strike,
            &impact,
            (online, &obstacles),
            &mut self.next_hit_id,
            catalog,
            None,
        );
        self.recoils.extend(hits.recoils);
        if let Some(npc) = self.npcs.get_mut(&projectile.owner) {
            npc.combat_ai.note_hit(hits.landed, at);
        }
        let mut struck = hits.struck;
        struck.extend(on_npcs.iter().map(|hit| hit.target));
        self.npc_hits.extend(on_npcs);
        let hit = !struck.is_empty();
        projectile.strike.note_struck(&impact, struck);
        if hit && projectile.data.vanishes {
            return Step::Ends { hit: true };
        }
        projectile.strike.put_back(impact);
        if let Some(target) = projectile.follows.filter(|_| !projectile.lies())
            && let owner = self.npcs.get(&projectile.owner)
            && let Some(body) = self.target_body(online, (projectile.space, owner), target)
        {
            let (from, dest) = (projectile.strike.start_xyz, middle(body));
            if let Some(way) = direction(from, dest) {
                projectile.way = way;
            }
            if dist_sq_3d(dest, projectile.told) > NOTABLE_TURN * NOTABLE_TURN {
                projectile.told = dest;
                let turn = S_CHANGE_DESTPOS_PROJECTILE {
                    Id: id,
                    X: dest[0],
                    Y: dest[1],
                    Z: dest[2],
                    Speed: projectile.speed,
                };
                if let Ok(frame) = turn.encode() {
                    projectile.tell(online, &frame);
                }
            }
            if super::super::dist_sq_2d(from, dest) < ARRIVAL * ARRIVAL {
                return over;
            }
        }
        Step::Goes(projectile.next_at())
    }

    /// The NPCs `impact` of a projectile of `npc` may strike, or help when it is for its own side.
    fn candidates<'a>(
        &self,
        npc: &SpawnedNpc,
        impact: &NpcImpact,
        catalog: Option<&'a tera_datacenter::RuntimeCatalog>,
        bodies: &mut Bodies,
    ) -> Vec<Candidate<'a>> {
        let now = Instant::now();
        let conditional = !impact.conditions.is_empty();
        // Its own side fights for the same people.
        let villagers = npc.template.is_villager == impact.own_side.is_some();
        bodies
            .entry((npc.side(), villagers))
            .or_insert_with(|| {
                self.npcs
                    .within(npc.space)
                    .filter(|other| {
                        other.template.is_villager == villagers
                            && other.alive
                            && !other.returning
                            && npc.side().meets(other.side())
                    })
                    .map(|other| (other.game_id, other.body()))
                    .collect()
            })
            .iter()
            .filter(|&&(id, _)| id != npc.game_id)
            .map(|&(id, body)| Candidate {
                id,
                body,
                subject: conditional.then(|| self.npcs[&id].subject(now, catalog)),
            })
            .collect()
    }
}

fn end_frame(id: u64, hit: bool) -> std::io::Result<Vec<u8>> {
    S_DESPAWN_PROJECTILE {
        Id: id,
        Hit: hit,
        Followed: false,
    }
    .encode()
}

/// Tells who sees it that a projectile is over.
fn end(online: &Online, id: u64, projectile: &Projectile, hit: bool) {
    if let Ok(frame) = end_frame(id, hit) {
        projectile.tell(online, &frame);
    }
}

impl Launched {
    /// The projectile itself, at its place and on its way.
    fn projectile(
        &self,
        npc: &SpawnedNpc,
        (from, way, heading): ([f32; 3], [f32; 3], i16),
        target: Option<Target>,
    ) -> Projectile {
        let skill = &self.projectile.skill;
        let clock = |delay_ms: i32| self.at + Duration::from_millis(delay_ms.max(0) as u64);
        let flight = if self.launch.speed > 0.0 {
            (self.launch.range / self.launch.speed * 1_000.0) as i32
        } else {
            0
        };
        let ends = [self.projectile.life_ms, flight];
        let end_ms = ends.into_iter().filter(|&ms| ms > 0).min();
        // A targeting goes on until the next one begins or the projectile ends, whatever its
        // own end says; without any of them that end counts.
        let begins: Vec<i32> = [
            skill.impacts.iter().map(|it| it.delay_ms).collect(),
            skill.own_side.iter().map(|it| it.delay_ms).collect(),
            skill.launches.iter().map(|it| it.delay_ms).collect(),
        ]
        .into_iter()
        .flat_map(|delays: Vec<i32>| delays)
        .collect();
        let until = |delay: i32, until: i32| {
            let next = begins.iter().filter(|&&other| other > delay).min();
            let next = next.map(|next| next - 1);
            next.into_iter().chain(end_ms).min().unwrap_or(until)
        };
        let mut impacts = npc.impacts_of(skill, 0, &clock, &until);
        impacts.sort_by_key(|impact| impact.at);
        impacts.reverse();
        let own = npc.template.key;
        let key = own.skill_lender();
        let giver = (key.hunting_zone_id, key.template_id, skill.skill_id);
        let gifts = DueGift::of(giver, &skill.gifts, self.at, |ms| ms);
        let ends = impacts.iter().map(NpcImpact::last_at);
        let calls = DueCall::of(own, skill.skill_id, self.at, |ms| ms);
        let last = ends.chain(gifts.first().map(|due| due.at));
        let last = last.chain(calls.first().map(|due| due.at)).max();
        let wire = (1u64 << 32)
            | (1u64 << 28)
            | ((u64::from(key.hunting_zone_id) & 0xFFF) << 16)
            | (u64::from(skill.skill_id) & 0xFFFF);
        let strike = ActiveNpcAttack {
            zone: npc.space.zone_id(),
            target_id: target.map_or(0, |target| target.0),
            skill_id: wire,
            categories: skill.categories.clone(),
            ignore_defence: skill.ignore_defence,
            blockable_all_around: tera_assets::npc_blockable_all_around(
                key.hunting_zone_id,
                key.template_id,
                skill.skill_id,
            ),
            breaks_immunity: skill.breaks_immunity,
            action_id: 0,
            started_at: self.at,
            speed: 1.0,
            attacker: crate::damage::Attacker::npc(
                own.hunting_zone_id,
                own.template_id,
                npc.template.level,
                npc.template.attack,
                npc.template.elite,
            ),
            type_factors: skill.type_factors,
            impacts,
            ends_at: self.at,
            end_xyz: from,
            start_xyz: from,
            heading,
            motion: Vec::new(),
            gifts,
            calls,
            later_stages: Vec::new(),
            target_npc: target.and_then(|target| target.1),
            areas_at: None,
            aim: self.aim,
            arrow_at: None,
            helps: None,
            struck: Vec::new(),
            thrown_from: Some(from),
        };
        Projectile {
            strike,
            space: npc.space,
            owner: npc.game_id,
            data: self.projectile.clone(),
            way,
            speed: self.launch.speed,
            moved_at: self.at,
            ends_at: end_ms.map_or_else(|| last.unwrap_or(self.at), clock),
            follows: target.filter(|_| self.launch.homing),
            told: from,
            through_walls: self.launch.through_walls,
            seen_by: HashSet::new(),
        }
    }
}
