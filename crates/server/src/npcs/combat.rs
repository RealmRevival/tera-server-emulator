// SPDX-License-Identifier: AGPL-3.0-only

use super::combat_ai::Chosen;
use super::{
    ImpactDeadline, NpcRegistry, Online, Players, ROOT_MOTION_STOP_SHORT, SpawnedNpc,
    broadcast_space, dist_sq_3d, game_id,
};
use crate::fallbacks::{Fallback, NpcReason, Usage};
use std::{
    cmp::Reverse,
    collections::BinaryHeap,
    f32::consts::PI,
    time::{Duration, Instant},
};
use tera_datacenter::NpcAiAction;
use tera_datacenter::{NpcAttackSkill, SkillArea};
use tera_protocol::{packets::*, wire::Packet};

pub struct ActiveNpcAttack {
    pub reaction_skill_id: Option<u32>,
    pub target_id: i32,
    pub skill_id: u64,
    pub categories: Vec<i32>,
    /// Authored `Skill@ignoreDefence`: blocks do not stop this attack.
    pub ignore_defence: bool,
    pub action_id: u32,
    pub hit_range: f32,
    /// NPC `Stat@atk` and level.
    pub attacker: crate::damage::Attacker,
    /// Latest first so the next impact can be removed before it is resolved.
    pub(super) impacts: Vec<NpcImpact>,
    pub ends_at: Instant,
    /// Position after the skill's root motion (`AnimationData`), applied when the action ends.
    pub end_xyz: [f32; 3],
    pub start_xyz: [f32; 3],
    pub heading: i16,
    /// Stage boundaries and the root-motion distance covered at each, starting at (start, 0).
    pub motion: Vec<(Instant, f32)>,
    /// Stages after the first, as (stage index, start time, animation), latest first.
    pub later_stages: Vec<(u32, Instant, Vec<ActionStageAnimSeq>)>,
    pub target_xyz: [f32; 3],
    /// The NPC this attack aims at, when it is not a player.
    pub target_npc: Option<u64>,
}

pub(super) struct NpcImpact {
    pub(super) at: Instant,
    pub(super) damage: i64,
    pub(super) power: f64,
    pub(super) areas: Vec<SkillArea>,
}

/// Wire form of authored animation sequences; empty when the stage has no root motion.
fn wire_anim_seq(seqs: &[tera_datacenter::SkillAnimSeq]) -> Vec<ActionStageAnimSeq> {
    if !seqs.iter().any(|seq| seq.distance.abs() > 0.01) {
        return Vec::new();
    }
    seqs.iter()
        .map(|seq| ActionStageAnimSeq {
            Duration: seq.duration_ms,
            XyRate: seq.xy_rate,
            ZRate: seq.z_rate,
            Distance: seq.distance,
        })
        .collect()
}

impl ActiveNpcAttack {
    /// NPC position at `at`: the travelled distance grows linearly within each stage
    /// (`motion` holds the stage boundaries and the distance covered by then).
    fn position_at(&self, at: Instant) -> [f32; 3] {
        let mut travelled = 0.0;
        for pair in self.motion.windows(2) {
            let ((from_at, from), (to_at, to)) = (pair[0], pair[1]);
            if at >= to_at {
                travelled = to;
                continue;
            }
            if at > from_at {
                let span = to_at.duration_since(from_at).as_secs_f32();
                let part = at.duration_since(from_at).as_secs_f32() / span.max(0.001);
                travelled = from + (to - from) * part;
            }
            break;
        }
        let rad = f32::from(self.heading) * (PI / 32_768.0);
        [
            self.start_xyz[0] + rad.cos() * travelled,
            self.start_xyz[1] + rad.sin() * travelled,
            self.start_xyz[2],
        ]
    }

    /// Whether `target` stands inside any authored area at the impact time.
    fn reaches(&self, impact: &NpcImpact, target: [f32; 3]) -> bool {
        let origin = self.position_at(impact.at);
        if impact.areas.is_empty() {
            return dist_sq_3d(origin, target) <= self.hit_range * self.hit_range;
        }
        let facing = f32::from(self.heading) * (PI / 32_768.0);
        impact
            .areas
            .iter()
            .any(|area| reaches_area(area, facing, origin, target))
    }
}

impl ActiveNpcAttack {
    /// Whether `impact` passes through a block: the skill ignores defence, or an area that
    /// reaches `target` carries `subIgnoreDefence`.
    fn ignores_block(&self, impact: &NpcImpact, target: [f32; 3]) -> bool {
        if self.ignore_defence {
            return true;
        }
        let origin = self.position_at(impact.at);
        let facing = f32::from(self.heading) * (PI / 32_768.0);
        impact
            .areas
            .iter()
            .any(|area| area.ignore_defence && reaches_area(area, facing, origin, target))
    }
}

fn reaches_area(area: &SkillArea, facing: f32, origin: [f32; 3], target: [f32; 3]) -> bool {
    let (offset_y, offset_x) = (facing + area.offset_angle.to_radians()).sin_cos();
    let dx = target[0] - (origin[0] + offset_x * area.offset);
    let dy = target[1] - (origin[1] + offset_y * area.offset);
    let distance = dx.hypot(dy);
    if distance < area.min_radius || distance > area.radius {
        return false;
    }
    if area.angle >= 359.0 || distance <= f32::EPSILON {
        return true;
    }
    let (fy, fx) = (facing + area.rotate_angle.to_radians()).sin_cos();
    (dx * fx + dy * fy) / distance >= (area.angle.to_radians() * 0.5).cos()
}

impl NpcRegistry {
    pub(crate) fn enable_impact_deadlines(&mut self) {
        self.impact_deadlines = Some(BinaryHeap::new());
    }

    pub(crate) fn next_impact_deadline(&mut self) -> Option<Instant> {
        let queue = self.impact_deadlines.as_mut()?;
        while let Some(&Reverse(deadline)) = queue.peek() {
            if self
                .npcs
                .get(&deadline.npc_id)
                .is_some_and(|npc| deadline.matches(npc))
            {
                return Some(deadline.at);
            }
            queue.pop();
        }
        None
    }

    pub(crate) fn dispatch_impacts(
        &mut self,
        players: &Players,
        timing: Option<&crate::timing::Trace>,
    ) {
        let Some(queue) = self.impact_deadlines.as_mut() else {
            return;
        };
        let now = Instant::now();
        let mut online = players.lock();
        while let Some(&Reverse(deadline)) = queue.peek() {
            if deadline.at > now {
                break;
            }
            queue.pop();
            let Some(npc) = self
                .npcs
                .get_mut(&deadline.npc_id)
                .filter(|npc| deadline.matches(npc))
            else {
                continue;
            };
            let mut attack = npc.active_attack.take().unwrap();
            let impact = attack.impacts.pop().unwrap();
            // Deadline dispatch has no snapshot: the NPC target is checked where it stood when
            // the attack began.
            if let Some(target) = attack.target_npc
                && let Some(hit) = npc_hit_at(npc, &attack, &impact, target, attack.target_xyz)
            {
                self.npc_hits.push(hit);
            }
            if resolve_attack_hit(
                npc,
                &attack,
                &impact,
                &mut online,
                &mut self.next_hit_id,
                timing,
            ) {
                // The killed player leaves the hate list; the next entry becomes the target.
                npc.drop_aggro(attack.target_id);
                npc.combat_ai.reset();
                attack.impacts.clear();
            } else if let Some(next) = attack.impacts.last() {
                queue.push(Reverse(ImpactDeadline {
                    at: next.at,
                    ..deadline
                }));
            }
            npc.active_attack = Some(attack);
        }
        self.apply_npc_hits(&online, now);
    }
}

impl SpawnedNpc {
    pub(super) fn select_attack(
        &self,
        distance: f32,
        attack_range: f32,
    ) -> Option<&NpcAttackSkill> {
        let behavior = &self.template.behavior;
        let health = i128::from(self.hp) * 100;
        let max_hp = i128::from(self.max_hp);
        let phase = behavior
            .attack_phases
            .iter()
            .filter(|phase| {
                (1..=100).contains(&phase.health_percent_at_most)
                    && health <= max_hp * i128::from(phase.health_percent_at_most)
            })
            .min_by_key(|phase| phase.health_percent_at_most);
        let priority = phase
            .into_iter()
            .flat_map(|phase| &phase.attack_priority)
            .chain(&behavior.attack_priority);
        for id in priority {
            if let Some(skill) = self.attack_skills.iter().find(|skill| {
                skill.skill_id == *id
                    && (skill.attack_range <= 0.0 || distance <= skill.attack_range)
            }) {
                return Some(skill);
            }
        }
        // Without authored priorities, rotate through the attacks that reach the target so the
        // NPC does not repeat the first catalog entry forever. Motion-only skills (roars, back
        // jumps) play only when an authored work asks for them.
        let attacks = || {
            self.attack_skills
                .iter()
                .filter(|skill| skill.deals_damage())
        };
        let in_range: Vec<&NpcAttackSkill> = attacks()
            .filter(|skill| {
                skill.attack_range <= 0.0 || distance <= skill.attack_range.max(attack_range)
            })
            .collect();
        in_range
            .get(self.attacks_started % in_range.len().max(1))
            .copied()
            .or_else(|| attacks().next())
    }

    pub(super) fn advance_attack(
        &mut self,
        online: &mut Online,
        now: Instant,
        use_deadlines: bool,
        next_hit_id: &mut u32,
        npc_fight: (
            &super::fights::NpcIndex,
            &mut Vec<super::fights::PendingNpcHit>,
        ),
        timing: Option<&crate::timing::Trace>,
    ) -> bool {
        // Resolve an in-flight NPC attack animation (delayed impact + delayed S_ACTION_END).
        if let Some(mut attack) = self.active_attack.take() {
            let _attack = tera_profile::scope!("npc.tick.npcs.attack");
            let npc_gid = self.game_id;
            let npc_xyz = self.xyz;
            let npc_heading = self.heading;
            let npc_template_id = self.template.key.template_id;
            let mut target_died = false;

            while attack
                .later_stages
                .last()
                .is_some_and(|(_, at, _)| *at <= now)
            {
                let (index, start_at, seqs) = attack.later_stages.pop().unwrap();
                let xyz = attack.position_at(start_at);
                if let Ok(stage) = (S_ACTION_STAGE {
                    AnimSeq: seqs,
                    GameId: npc_gid,
                    X: xyz[0],
                    Y: xyz[1],
                    Z: xyz[2],
                    Heading: attack.heading,
                    TemplateId: npc_template_id,
                    SkillId: attack.skill_id,
                    Stage: index,
                    Speed: 1.0,
                    ProjectileSpeed: 1.0,
                    ActionId: attack.action_id,
                    EffectScale: 1.0,
                    DestX: attack.target_xyz[0],
                    DestY: attack.target_xyz[1],
                    DestZ: attack.target_xyz[2],
                    Target: game_id(attack.target_id),
                    ..Default::default()
                })
                .encode()
                {
                    self.broadcast(online, &stage);
                }
            }

            while !use_deadlines && attack.impacts.last().is_some_and(|impact| impact.at <= now) {
                let impact = attack.impacts.pop().unwrap();
                if let Some(hit) = npc_hit(self, &attack, &impact, npc_fight.0) {
                    npc_fight.1.push(hit);
                }
                if resolve_attack_hit(self, &attack, &impact, online, next_hit_id, timing) {
                    target_died = true;
                    attack.impacts.clear();
                }
            }

            let finished = attack.impacts.is_empty() && now >= attack.ends_at;
            if target_died {
                self.drop_aggro(attack.target_id);
                self.combat_ai.reset();
            }
            let end_xyz = if finished { attack.end_xyz } else { npc_xyz };
            if finished {
                self.xyz = end_xyz;
                let roll = crate::damage::Roll::unit(&mut self.wander_rng);
                self.combat_ai.finish_work(roll);
            }
            let (skill_id, action_id) = (attack.skill_id, attack.action_id);
            self.active_attack = if finished { None } else { Some(attack) };
            if finished
                && let Ok(end) = (S_ACTION_END {
                    GameId: npc_gid,
                    X: end_xyz[0],
                    Y: end_xyz[1],
                    Z: end_xyz[2],
                    Heading: npc_heading,
                    TemplateId: npc_template_id,
                    SkillId: skill_id,
                    ActionId: action_id,
                    ..Default::default()
                })
                .encode()
            {
                self.broadcast(online, &end);
            }
            return true;
        }

        false
    }

    pub(super) fn start_attack(
        &mut self,
        online: &Online,
        now: Instant,
        target: (i32, Option<u64>, [f32; 3]),
        ranges: (f32, f32),
        scheduler: (&mut u32, &mut Option<BinaryHeap<Reverse<ImpactDeadline>>>),
        fallback_usage: &Usage,
    ) -> bool {
        if self.effects.silenced || self.ai_off {
            return false;
        }
        let (target_id, target_npc, target_xyz) = target;
        let (dist, attack_range) = ranges;
        let (next_action_id, impact_deadlines) = scheduler;
        // A linked work follows the previous one at once, like the historical next attack, and
        // a short-term trigger interrupts the pause between attacks.
        let target = super::combat_ai::TargetView::new(
            self.xyz,
            target_xyz,
            dist,
            online.players.get(&target_id).map(|p| p.class),
        )
        .of(target_id);
        let candidates = self.hate_list_views(online);
        if self.next_attack_at.is_some_and(|at| now < at)
            && !self.combat_ai.has_queued()
            && !self.fire_trigger(target, &candidates, now)
        {
            return true;
        }
        let chosen = self.choose_work_for(target, &candidates, now);
        // A target selector aims this work at another player of the hate list.
        let (target_id, target_npc, target_xyz, dist) = match self.combat_ai.aimed.take() {
            Some(aimed) => (aimed.char_id, None, aimed.xyz, aimed.distance),
            None => (target_id, target_npc, target_xyz, dist),
        };
        let (authored, chosen_skill) = match chosen {
            Chosen::Act(NpcAiAction::Flee(distance)) => {
                self.combat_ai.flee_remaining = distance;
                return true;
            }
            Chosen::Act(NpcAiAction::Social(social_id)) => {
                if let Ok(frame) = (S_SOCIAL {
                    Target: self.game_id,
                    Animation: social_id,
                    ..Default::default()
                })
                .encode()
                {
                    self.broadcast(online, &frame);
                }
                return true;
            }
            Chosen::Act(NpcAiAction::Move(_) | NpcAiAction::Event(_)) => return true,
            Chosen::Act(NpcAiAction::Skill(id)) => (
                true,
                self.attack_skills.iter().find(|skill| skill.skill_id == id),
            ),
            Chosen::Wait => return false,
            Chosen::Rules => (false, self.select_attack(dist, attack_range)),
        };
        let reaction_skill_id = chosen_skill
            .and_then(|s| s.reaction_skill_id)
            .filter(|id| (1..1 << 28).contains(id));
        let raw_skill_id = chosen_skill.map_or(1101u32, |s| s.skill_id);
        let record_fallback = |reason| {
            fallback_usage.record(Fallback::NpcAttack {
                hunting_zone_id: self.template.key.hunting_zone_id,
                template_id: self.template.key.template_id,
                skill_id: raw_skill_id,
                reason,
            })
        };
        match chosen_skill {
            None => record_fallback(NpcReason::MissingAttackDefinition),
            Some(skill) => {
                if skill.hit_delay_ms == 0 || skill.fallbacks.hit_delay {
                    record_fallback(NpcReason::MissingHitDelay);
                }
                if skill.attack_range <= 0.0 || skill.fallbacks.range {
                    record_fallback(NpcReason::MissingAttackRange);
                }
            }
        }
        let duration_ms = chosen_skill
            .map_or(1_400, |s| s.duration_ms)
            .clamp(600, 10_000);
        let hit_delay_ms = chosen_skill
            .map_or(500, |s| {
                if s.hit_delay_ms > 0 {
                    s.hit_delay_ms
                } else {
                    400
                }
            })
            .clamp(150, duration_ms.saturating_sub(100).max(150));
        let skill_range = chosen_skill.map_or(attack_range, |s| s.attack_range.max(attack_range));
        let hit_range = (skill_range + 90.0).max(180.0);
        let mult = chosen_skill.map_or(1.0, |s| s.damage_multiplier.clamp(0.25, 4.0));
        let base_damage = if self.template.behavior.attack_damage > 0 {
            self.template.behavior.attack_damage
        } else {
            record_fallback(NpcReason::EstimatedDamage);
            (i64::from(self.template.level) * 18 + 25).max(15)
        };
        let damage = ((base_damage as f32) * mult).round().max(10.0) as i64;
        let attacker = crate::damage::Attacker::npc(
            self.template.key.hunting_zone_id,
            self.template.key.template_id,
            self.template.level,
            self.template.attack,
        );
        let npc_gid = self.game_id;
        let npc_xyz = self.xyz;
        let npc_heading = self.heading;
        let npc_template_id = self.template.key.template_id;
        let npc_hz = u64::from(self.template.key.hunting_zone_id);
        let skill_id = (1u64 << 32)
            | (1u64 << 28)
            | ((npc_hz & 0xFFF) << 16)
            | (u64::from(raw_skill_id) & 0xFFFF);
        let target_gid = target_npc.unwrap_or_else(|| game_id(target_id));
        // Every authored stage is played in order; later stages start when the previous
        // stage's duration has elapsed (a jump's landing is its own stage).
        // Forward root motion is shortened so the NPC lands at its target instead of
        // overshooting it; the client follows the distance in each animation sequence.
        let authored_travel = chosen_skill.map_or(0.0, |s| s.root_motion_distance);
        let scale = if authored_travel > 1.0 {
            ((dist - ROOT_MOTION_STOP_SHORT).max(0.0) / authored_travel).min(1.0)
        } else {
            1.0
        } * self.effects.skill_move_rate;
        let mut stages: Vec<(Duration, Vec<ActionStageAnimSeq>)> = Vec::new();
        let mut motion = vec![(now, 0.0_f32)];
        let mut stage_offset = Duration::ZERO;
        let mut travel = 0.0_f32;
        if let Some(skill) = chosen_skill {
            for (index, seqs) in skill.stage_anim_seqs.iter().enumerate() {
                let scaled: Vec<tera_datacenter::SkillAnimSeq> = seqs
                    .iter()
                    .map(|seq| tera_datacenter::SkillAnimSeq {
                        distance: seq.distance * scale,
                        ..*seq
                    })
                    .collect();
                stages.push((stage_offset, wire_anim_seq(&scaled)));
                let stage_ms = skill.stage_durations_ms.get(index).copied().unwrap_or(0);
                stage_offset += Duration::from_millis(stage_ms.clamp(0, 10_000) as u64);
                travel += scaled
                    .iter()
                    .map(|seq| seq.distance * seq.xy_rate)
                    .sum::<f32>();
                motion.push((now + stage_offset, travel));
            }
        }
        if stages.is_empty() {
            stages.push((Duration::ZERO, Vec::new()));
        }
        let duration_ms = duration_ms.max(stage_offset.as_millis() as u64);
        let rad = f32::from(self.heading) * (PI / 32_768.0);
        let end_xyz = [
            self.xyz[0] + rad.cos() * travel,
            self.xyz[1] + rad.sin() * travel,
            self.xyz[2],
        ];
        let mut impacts: Vec<_> = chosen_skill
            .into_iter()
            .flat_map(|skill| &skill.impacts)
            .map(|impact| NpcImpact {
                at: now + Duration::from_millis(impact.delay_ms.max(0) as u64),
                damage: (damage as f32 * impact.damage_multiplier.clamp(0.25, 4.0)).round() as i64,
                power: impact.power,
                areas: impact.areas.clone(),
            })
            .collect();
        let authored_non_damage = authored
            && chosen_skill.is_some_and(|skill| skill.total_atk <= 0.0)
            && impacts.is_empty();
        if impacts.is_empty() && !authored_non_damage {
            impacts.push(NpcImpact {
                at: now + Duration::from_millis(hit_delay_ms),
                damage,
                power: 0.0,
                areas: Vec::new(),
            });
        }
        impacts.sort_by_key(|impact| impact.at);
        let hit_at = impacts.first().map(|impact| impact.at);
        let ends_at = (now + Duration::from_millis(duration_ms))
            .max(impacts.last().map_or(now, |impact| impact.at));
        let cooldown =
            Duration::from_millis(self.template.behavior.attack_cooldown_ms).max(ends_at - now);
        impacts.reverse();
        let categories = chosen_skill.map_or_else(Vec::new, |skill| skill.categories.clone());
        let ignore_defence = chosen_skill.is_some_and(|skill| skill.ignore_defence);
        self.next_attack_at = Some(now + cooldown);
        self.attacks_started = self.attacks_started.wrapping_add(1);
        *next_action_id = next_action_id.wrapping_add(1).max(1);
        let action_id = *next_action_id;
        {
            self.active_attack = Some(ActiveNpcAttack {
                reaction_skill_id,
                target_id,
                skill_id,
                categories,
                ignore_defence,
                action_id,
                hit_range,
                attacker,
                impacts,
                ends_at,
                end_xyz,
                start_xyz: npc_xyz,
                heading: npc_heading,
                motion,
                later_stages: stages
                    .drain(1..)
                    .enumerate()
                    .map(|(index, (offset, seqs))| (index as u32 + 1, now + offset, seqs))
                    .rev()
                    .collect(),
                target_xyz,
                target_npc,
            });
            if let (Some(queue), Some(hit_at)) = (impact_deadlines, hit_at) {
                queue.push(Reverse(ImpactDeadline {
                    at: hit_at,
                    npc_id: self.game_id,
                    action_id,
                }));
            }
        }

        let first_seq = stages.pop().map(|(_, seqs)| seqs).unwrap_or_default();
        if let Ok(stage) = (S_ACTION_STAGE {
            AnimSeq: first_seq,
            GameId: npc_gid,
            X: npc_xyz[0],
            Y: npc_xyz[1],
            Z: npc_xyz[2],
            Heading: npc_heading,
            TemplateId: npc_template_id,
            SkillId: skill_id,
            Speed: 1.0,
            ProjectileSpeed: 1.0,
            ActionId: action_id,
            EffectScale: 1.0,
            DestX: target_xyz[0],
            DestY: target_xyz[1],
            DestZ: target_xyz[2],
            Target: target_gid,
            ..Default::default()
        })
        .encode()
        {
            self.broadcast(online, &stage);
        }
        true
    }
}

impl ImpactDeadline {
    pub(super) fn matches(self, npc: &SpawnedNpc) -> bool {
        npc.alive
            && npc.active_attack.as_ref().is_some_and(|attack| {
                attack.action_id == self.action_id
                    && attack
                        .impacts
                        .last()
                        .is_some_and(|impact| impact.at == self.at)
            })
    }
}

fn resolve_attack_hit(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    impact: &NpcImpact,
    online: &mut Online,
    next_hit_id: &mut u32,
    timing: Option<&crate::timing::Trace>,
) -> bool {
    let space = npc.space;
    let npc_gid = npc.game_id;
    let npc_xyz = attack.position_at(impact.at);
    let npc_hz_u16 = npc.template.key.hunting_zone_id;
    let npc_template_id = npc.template.key.template_id;
    let dispatch = timing.map(|_| Instant::now());
    if let Some(target) = online.players.get_mut(&attack.target_id)
        && space.contains_player(target.id, target.zone)
        && target.hp > 0
        && target.visible_npcs.contains(&npc_gid)
        && !target
            .skill_hit_invincibility
            .as_ref()
            .is_some_and(|window| window.blocks(impact.at, &attack.categories))
        && attack.reaches(impact, [target.x, target.y, target.z])
    {
        let target_gid = target.game_id();
        let target_xyz = [target.x, target.y, target.z];
        let blocked = target.block.stance.filter(|stance| {
            stance.covers(target_xyz, target.heading, npc_xyz)
                && !attack.ignores_block(impact, target_xyz)
        });
        let block_cap = target.incoming_stats.block_damage_reduction;
        let defend_frame = blocked.and_then(|stance| {
            target.block.succeeded_at = Some(impact.at);
            S_DEFEND_SUCCESS {
                GameId: target_gid,
                SkillId: stance.skill_id,
                ..Default::default()
            }
            .encode()
            .ok()
        });
        if blocked.is_some() && block_cap <= 0 {
            if let Some(frame) = defend_frame {
                npc.broadcast(online, &frame);
            }
            // Without an authored block cap, a held block absorbs the entire hit.
            return false;
        }
        *next_hit_id = next_hit_id.wrapping_add(1).max(1);
        let hit_id = *next_hit_id;
        let before_hp = target.hp;
        let sheet = target.incoming_stats.sheet();
        let damage = if impact.power > 0.0 {
            let defender = crate::damage::Defender::player(
                target.class,
                target.level,
                target.incoming_stats.gear_defense,
                target.incoming_stats.endurance_bonus(),
            )
            .with_stats(&sheet);
            let hit = crate::damage::Hit {
                power: impact.power,
                physical_factor: 1.0,
                magical_factor: 1.0,
                damage_type: tera_datacenter::DamageType::None,
                ignore_defence_rate: 0.0,
                critical_rate: 1.0,
                direction: crate::damage::Direction::from_positions(
                    target_xyz,
                    target.heading,
                    npc_xyz,
                ),
            };
            let seed = (u64::from(hit_id) << 32) ^ npc_gid ^ attack.skill_id;
            let amount = crate::damage::resolve(
                &attack.attacker,
                &defender,
                &hit,
                &mut crate::damage::SplitMix(seed),
            )
            .amount;
            let guards = crate::passive_conditions::incoming(
                &target.incoming_stats.guards,
                &crate::passive_conditions::Defence {
                    direction: crate::damage::Direction::from_positions(
                        target_xyz,
                        target.heading,
                        npc_xyz,
                    ),
                    attacker_size: Some(npc.template.size),
                    own_hp: target.hp as f64 / target.max_hp.max(1) as f64,
                    attacker_enraged: npc.is_enraged(impact.at),
                    attacker_has_aggro_on_self: npc.aggro_target == Some(target.id),
                    self_in_reaction: target.reaction.is_some(),
                },
            );
            let amount = (amount as f64 * guards).round() as i64;
            crate::stats::taken(&sheet, amount.max(i64::from(amount > 0)))
        } else {
            target.incoming_stats.damage(target.level, impact.damage)
        };
        let damage = if blocked.is_some() {
            let bleed = damage.saturating_sub(block_cap);
            if bleed <= 0 {
                if let Some(frame) = defend_frame {
                    npc.broadcast(online, &frame);
                }
                return false;
            }
            bleed
        } else {
            damage
        };
        let absorbed = target.absorb(damage);
        if absorbed > 0
            && let Ok(frame) = (S_ABNORMALITY_DAMAGE_ABSORB {
                Target: target.game_id(),
                Damage: u32::try_from(absorbed).unwrap_or(u32::MAX),
            })
            .encode()
        {
            let _ = target.mailbox.try_send(frame);
        }
        let damage = target.damage_guard.limit(damage - absorbed, target.hp);
        target.hp = (target.hp - damage).max(0);
        if let Some((trace, dispatch)) = timing.zip(dispatch) {
            trace.record(crate::timing::Sample {
                event: "npc_hit",
                space: Some(space),
                due: impact.at,
                dispatch,
                applied: Instant::now(),
            });
        }
        let new_hp = target.hp;
        let max_hp = target.max_hp;
        let applied = before_hp - new_hp;
        let died = new_hp == 0 && before_hp > 0;
        let target_mailbox = target.mailbox.clone();
        let reaction = attack
            .reaction_skill_id
            .filter(|_| applied > 0 && !died)
            .and_then(|skill| {
                crate::online::Reaction::new(hit_id, npc_xyz, target_xyz)
                    .map(|state| (skill, state))
            });
        if applied > 0 {
            target.reaction = reaction.map(|(_, state)| state);
        }
        let reaction_heading = target.heading;

        if let Some(frame) = defend_frame {
            npc.broadcast(online, &frame);
        }
        // A fully absorbed hit still lands: the client shows the hit and the absorb text.
        if applied > 0 || absorbed > 0 {
            tracing::debug!(
                target: "combat",
                "NPC {}:{} (gid={:#x}) hit player {} for {} at npc=({:.0},{:.0},{:.0}) player=({:.0},{:.0},{:.0})",
                npc_hz_u16,
                npc_template_id,
                npc_gid,
                attack.target_id,
                applied,
                npc_xyz[0],
                npc_xyz[1],
                npc_xyz[2],
                target_xyz[0],
                target_xyz[1],
                target_xyz[2]
            );
            if let Ok(result) = (S_EACH_SKILL_RESULT {
                Source: npc_gid,
                Target: target_gid,
                TemplateId: npc_template_id,
                SkillId: attack.skill_id,
                OriginSkill: attack.skill_id,
                Id: hit_id,
                Value: applied,
                ReactionEnable: reaction.is_some(),
                ReactionPush: reaction.is_some(),
                ReactionId: reaction.map_or(0, |_| hit_id),
                ReactionSkillId: reaction.map_or(0, |(skill, _)| {
                    (1u64 << 32) | (2u64 << 28) | u64::from(skill)
                }),
                ReactionHeading: if reaction.is_some() {
                    reaction_heading
                } else {
                    0
                },
                ReactionX: reaction.map_or(0.0, |_| target_xyz[0]),
                ReactionY: reaction.map_or(0.0, |_| target_xyz[1]),
                ReactionZ: reaction.map_or(0.0, |_| target_xyz[2]),
                Type: 1,
                DamageType: 1,
                ..Default::default()
            })
            .encode()
            {
                npc.broadcast(online, &result);
            }
            if let Ok(hp_pkt) = (S_CREATURE_CHANGE_HP {
                CurHp: new_hp,
                MaxHp: max_hp,
                Diff: -applied,
                Type: 0,
                Target: target_gid,
                Source: npc_gid,
                ..Default::default()
            })
            .encode()
            {
                npc.broadcast(online, &hp_pkt);
            }
        }
        if died {
            if let Ok(life) = (S_CREATURE_LIFE {
                GameId: target_gid,
                X: target_xyz[0],
                Y: target_xyz[1],
                Z: target_xyz[2],
                Alive: false,
                ..Default::default()
            })
            .encode()
            {
                broadcast_space(online, space, &life);
            }
            if let Ok(revive_ui) = S_SHOW_REVIVE_UI::default().encode() {
                let _ = target_mailbox.try_send(revive_ui);
            }
            if let Ok(clear_aggro) = (S_NPC_TARGET_USER {
                Target: npc_gid,
                Status: 0,
            })
            .encode()
            {
                let _ = target_mailbox.try_send(clear_aggro);
            }
        }
        return died;
    }
    false
}

/// The NPC-on-NPC hit of an impact whose area reaches the targeted NPC.
fn npc_hit(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    impact: &NpcImpact,
    index: &super::fights::NpcIndex,
) -> Option<super::fights::PendingNpcHit> {
    let target = attack.target_npc?;
    let at = index
        .get(&target)
        .filter(|other| other.space == npc.space)?;
    npc_hit_at(npc, attack, impact, target, at.xyz)
}

fn npc_hit_at(
    npc: &SpawnedNpc,
    attack: &ActiveNpcAttack,
    impact: &NpcImpact,
    target: u64,
    xyz: [f32; 3],
) -> Option<super::fights::PendingNpcHit> {
    attack
        .reaches(impact, xyz)
        .then(|| super::fights::PendingNpcHit {
            attacker: npc.game_id,
            target,
            skill_id: attack.skill_id,
            damage: impact.damage,
            power: impact.power,
            stats: attack.attacker,
            from: attack.position_at(impact.at),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_telegraph_respects_rotated_sector_and_both_radii() {
        let area = SkillArea {
            radius: 80.0,
            min_radius: 30.0,
            angle: 40.0,
            offset: 100.0,
            offset_angle: 90.0,
            rotate_angle: 180.0,
            max_targets: 1,
            atk: 1.0,
            ignore_defence: false,
        };
        let hits = |x, y| reaches_area(&area, 0.0, [0.0; 3], [x, y, 0.0]);
        assert!(hits(-50.0, 100.0));
        assert!(!hits(-20.0, 100.0)); // Inner radius.
        assert!(!hits(-90.0, 100.0)); // Just outside the outer radius.
        assert!(!hits(-50.0, 122.0)); // Just beyond the sector edge.
        assert!(!hits(50.0, 100.0)); // Opposite side.
    }
}
