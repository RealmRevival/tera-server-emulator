// SPDX-License-Identifier: AGPL-3.0-only
//! Active NPC attack lifecycle, per-stage root-motion resolution, telegraph area checks, and
//! deadline-driven impact dispatch.

mod hits;
mod launch;
use hits::{npc_hits, resolve_attack_hit};

use super::combat_ai::Chosen;
use super::{
    ImpactDeadline, NpcRegistry, Online, Players, ROOT_MOTION_STOP_SHORT, SpawnedNpc,
    broadcast_space, dist_sq_3d, game_id,
};
use crate::fallbacks::{Fallback, NpcReason, Usage};
use crate::game::hit_area::{self, Body};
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
    /// Zone of the attacker, whose ground and walls its areas meet.
    pub zone: i32,
    pub target_id: i32,
    pub skill_id: u64,
    pub categories: Vec<i32>,
    /// Authored `Skill@ignoreDefence`: blocks do not stop this attack.
    pub ignore_defence: bool,
    /// A block stops this attack from every side, not only from the front.
    pub blockable_all_around: bool,
    pub action_id: u32,
    pub started_at: Instant,
    /// Pace of the skill, fixed when it starts.
    pub speed: f32,
    /// NPC `Stat@atk` and level.
    pub attacker: crate::damage::Attacker,
    pub type_factors: tera_datacenter::TypeFactors,
    /// Latest first so the next impact can be removed before it is resolved.
    pub(super) impacts: Vec<NpcImpact>,
    pub ends_at: Instant,
    /// Position after the skill's root motion (`AnimationData`), applied when the action ends.
    pub end_xyz: [f32; 3],
    pub start_xyz: [f32; 3],
    pub heading: i16,
    /// Stage boundaries and the world position reached at each, starting at `(start, start_xyz)`.
    pub motion: Vec<(Instant, [f32; 3])>,
    /// Stages after the first, as `(stage index, start time, dest, animation)`, latest first.
    pub later_stages: Vec<(u32, Instant, [f32; 3], Vec<ActionStageAnimSeq>)>,
    /// The NPC this attack aims at, when it is not a player.
    pub target_npc: Option<u64>,
}

pub(super) struct NpcImpact {
    pub(super) at: Instant,
    /// Damage set by the gameplay rules, used without a power.
    pub(super) damage: i64,
    /// `totalAtk × Effect@atk`; zero for areas that only apply effects.
    pub(super) power: f64,
    pub(super) areas: Vec<SkillArea>,
    /// Abnormalities for the players it strikes.
    pub(super) abnormalities: Vec<tera_datacenter::TargetAbnormality>,
}

/// Resolves one NPC skill stage's root motion, wire `AnimSeq`, and `S_ACTION_STAGE` `Dest`:
/// - `AnimSeq.Distance` on the wire is always non-negative (`AnimationData@moveDir` gives the
///   direction on the client, while the server advances along `heading + move_dir`).
/// - Forward-only stages (`move_dir == 0`) stop short of a target in the front ±90° sector.
/// - Whenever a stage's distance is shortened (including to `0.0`), every authored `AnimSeq`
///   entry is sent so the client does not fall back to the full default `AnimationData` travel;
///   unmodified stages send an empty `AnimSeq` and `Dest = [0.0; 3]`.
pub(super) fn resolve_stage_motion(
    start_xyz: [f32; 3],
    heading: i16,
    target_xyz: [f32; 3],
    npc_scale: f32,
    skill_move_rate: f32,
    seqs: &[tera_datacenter::SkillAnimSeq],
) -> ([f32; 3], [f32; 3], Vec<ActionStageAnimSeq>) {
    let scale = if npc_scale.is_finite() && npc_scale > 0.0 {
        npc_scale
    } else {
        1.0
    };
    let move_rate = if skill_move_rate.is_finite() && skill_move_rate > 0.0 {
        skill_move_rate.max(0.0001)
    } else {
        1.0
    };
    let raw_total: f32 = seqs.iter().map(|seq| seq.distance.abs() * scale).sum();
    if raw_total <= 0.01 {
        return (start_xyz, [0.0; 3], Vec::new());
    }
    let pure_forward = seqs.iter().all(|seq| seq.move_dir == 0);
    let mut clamped_to_target = false;
    let clamped_total = if pure_forward {
        let to_target = super::heading_toward(start_xyz, target_xyz);
        let diff = to_target.wrapping_sub(heading);
        if diff.unsigned_abs() <= 0x3fff {
            let dist_2d = (target_xyz[0] - start_xyz[0]).hypot(target_xyz[1] - start_xyz[1]);
            let limit = (dist_2d - ROOT_MOTION_STOP_SHORT).max(0.0);
            if limit < raw_total {
                clamped_to_target = true;
                limit
            } else {
                raw_total
            }
        } else {
            raw_total
        }
    } else {
        raw_total
    };
    let allowed_total = clamped_total * move_rate;
    let shortened = raw_total - allowed_total > 0.01;
    let mut remaining = allowed_total;
    let mut end_xyz = start_xyz;
    let mut wire_seqs = if shortened {
        Vec::with_capacity(seqs.len())
    } else {
        Vec::new()
    };
    for seq in seqs {
        let raw = seq.distance.abs() * scale;
        let step = if shortened {
            let taken = raw.min(remaining).max(0.0);
            remaining = (remaining - taken).max(0.0);
            taken
        } else {
            raw
        };
        let rad = f32::from(heading.wrapping_add(seq.move_dir)) * (PI / 32_768.0);
        end_xyz[0] += rad.cos() * step;
        end_xyz[1] += rad.sin() * step;
        if shortened {
            wire_seqs.push(ActionStageAnimSeq {
                Duration: seq.duration_ms,
                XyRate: seq.xy_rate,
                ZRate: 1.0,
                Distance: step,
            });
        }
    }
    let dest = if clamped_to_target { end_xyz } else { [0.0; 3] };
    (end_xyz, dest, wire_seqs)
}

impl ActiveNpcAttack {
    /// Milliseconds of the skill that have played by `now`, at its own pace.
    pub(super) fn skill_time(&self, now: Instant) -> u64 {
        let elapsed = now.saturating_duration_since(self.started_at);
        (elapsed.as_millis() as f64 * f64::from(self.speed)) as u64
    }

    /// NPC position at `at`: interpolates linearly between stage start and end positions.
    pub(super) fn position_at(&self, at: Instant) -> [f32; 3] {
        let mut pos = self.start_xyz;
        for pair in self.motion.windows(2) {
            let ((from_at, from), (to_at, to)) = (pair[0], pair[1]);
            if at >= to_at {
                pos = to;
                continue;
            }
            if at > from_at {
                let span = to_at.duration_since(from_at).as_secs_f32();
                let part = at.duration_since(from_at).as_secs_f32() / span.max(0.001);
                pos = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part);
            }
            break;
        }
        pos
    }

    /// Whether `target` touches any authored area at the impact time.
    fn reaches(&self, impact: &NpcImpact, target: Body) -> bool {
        self.area_at(impact, target).is_some()
    }

    /// Whether a wide area of `impact` touches `target`. Those also reach players too far away
    /// to see the NPC; whether a wall shelters from another area is not known, so it has to
    /// see whom it strikes.
    fn reaches_unseen(&self, impact: &NpcImpact, scale: f32, target: Body) -> bool {
        let origin = self.position_at(impact.at);
        impact
            .areas
            .iter()
            .any(|area| area.is_wide(scale) && self.area_reaches(area, origin, target))
    }

    /// The first area of `impact` that reaches `target`.
    fn area_at<'a>(&self, impact: &'a NpcImpact, target: Body) -> Option<&'a SkillArea> {
        let origin = self.position_at(impact.at);
        impact
            .areas
            .iter()
            .find(|area| self.area_reaches(area, origin, target))
    }

    fn area_reaches(&self, area: &SkillArea, origin: [f32; 3], target: Body) -> bool {
        let facing = hit_area::facing(self.heading);
        let level = |area: &SkillArea| hit_area::touches(area, facing, origin, target);
        let touched = if area.on_ground {
            let above = SkillArea {
                height: None,
                ..*area
            };
            level(&above) && {
                let ground = crate::game::terrain::ground_from(self.zone, origin, target.center);
                hit_area::follows_ground(area, origin, ground, target)
            }
        } else {
            level(area)
        };
        touched && (!area.needs_sight || hit_area::in_sight(self.zone, area, origin, target))
    }
}

impl ActiveNpcAttack {
    /// How the first area of `impact` that touches `target` pushes it.
    fn push(&self, impact: &NpcImpact, target: Body) -> Option<tera_datacenter::AreaReaction> {
        self.area_at(impact, target)?.reaction
    }

    /// What the skill protects its caster, NPC template `npc`, from.
    pub(super) fn guard(
        &self,
        npc: tera_datacenter::QuestNpc,
    ) -> &'static tera_assets::ReactionGuard {
        tera_assets::npc_reaction_guard(
            npc.hunting_zone_id,
            npc.template_id,
            (self.skill_id & 0xFFFF) as u32,
        )
    }

    /// Whether `impact` passes through a block: the skill ignores defence, or an area that
    /// reaches `target` carries `subIgnoreDefence`.
    fn ignores_block(&self, impact: &NpcImpact, target: Body) -> bool {
        if self.ignore_defence {
            return true;
        }
        let origin = self.position_at(impact.at);
        impact
            .areas
            .iter()
            .any(|area| area.ignore_defence && self.area_reaches(area, origin, target))
    }
}

/// The hit cylinder of a player standing at `xyz`.
fn player_body(xyz: [f32; 3]) -> Body {
    Body {
        center: xyz,
        radius: super::PLAYER_BODY.0,
        height: super::PLAYER_BODY.1,
    }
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
            let Some((space, is_villager)) = self
                .npcs
                .get(&deadline.npc_id)
                .filter(|npc| deadline.matches(npc))
                .map(|npc| (npc.space, npc.template.is_villager))
            else {
                continue;
            };
            let opposing: Vec<(u64, Body)> = self
                .npcs
                .values()
                .filter(|other| {
                    other.game_id != deadline.npc_id
                        && other.alive
                        && other.space == space
                        && !other.returning
                        && (!other.template.is_villager && other.can_be_attacked()) == is_villager
                })
                .map(|other| (other.game_id, other.body()))
                .collect();
            let Some(npc) = self.npcs.get_mut(&deadline.npc_id) else {
                continue;
            };
            let mut attack = npc.active_attack.take().unwrap();
            let impact = attack.impacts.pop().unwrap();
            let npc_xyz = attack.position_at(impact.at);
            let mut npc_victims: Vec<(u64, f32)> = opposing
                .into_iter()
                .filter(|&(_, body)| attack.reaches(&impact, body))
                .map(|(id, body)| (id, dist_sq_3d(npc_xyz, body.center)))
                .collect();
            npc_victims.sort_by(|a, b| {
                a.1.total_cmp(&b.1).then_with(|| {
                    (Some(b.0) == attack.target_npc).cmp(&(Some(a.0) == attack.target_npc))
                })
            });
            let max_targets = impact
                .areas
                .iter()
                .map(|area| area.max_targets as usize)
                .max()
                .unwrap_or(0);
            if max_targets > 0 && npc_victims.len() > max_targets {
                npc_victims.truncate(max_targets);
            }
            for (target, _) in npc_victims {
                self.npc_hits.push(super::fights::PendingNpcHit {
                    attacker: npc.game_id,
                    target,
                    skill_id: attack.skill_id,
                    categories: attack.categories.clone(),
                    damage: impact.damage,
                    power: impact.power,
                    stats: attack.attacker,
                    type_factors: attack.type_factors,
                    from: npc_xyz,
                });
            }
            let hits = resolve_attack_hit(
                npc,
                &attack,
                &impact,
                &mut online,
                &mut self.next_hit_id,
                self.catalog.as_deref(),
                timing,
            );
            self.recoils.extend(hits.recoils);
            npc.combat_ai.note_hit(hits.landed);
            if hits.target_died {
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
        // jumps) play only when an authored work asks for them, and so do those nobody can
        // avoid: without authored AI nothing tells when the players earned one. A helper
        // that has nothing else still casts it.
        let damaging = || self.attack_skills.iter().filter(|s| s.deals_damage());
        let spared = damaging().any(|skill| !skill.is_inescapable());
        let attacks = || damaging().filter(move |skill| !(spared && skill.is_inescapable()));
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
            &mut Vec<super::fights::Recoil>,
        ),
        ctx: (
            Option<&tera_datacenter::RuntimeCatalog>,
            Option<&crate::timing::Trace>,
        ),
    ) -> bool {
        let (catalog, timing) = ctx;
        // Resolve an in-flight NPC attack animation (delayed impact + delayed S_ACTION_END).
        if let Some(mut attack) = self.active_attack.take() {
            let _attack = emu_telemetry::scope!("npc.tick.npcs.attack");
            let npc_gid = self.game_id;
            let npc_xyz = self.xyz;
            let npc_heading = self.heading;
            let npc_template_id = self.template.key.template_id;
            let mut target_died = false;

            while attack
                .later_stages
                .last()
                .is_some_and(|(_, at, _, _)| *at <= now)
            {
                let (index, start_at, dest, seqs) = attack.later_stages.pop().unwrap();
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
                    Speed: attack.speed,
                    ProjectileSpeed: 1.0,
                    ActionId: attack.action_id,
                    EffectScale: 1.0,
                    DestX: dest[0],
                    DestY: dest[1],
                    DestZ: dest[2],
                    Target: attack
                        .target_npc
                        .unwrap_or_else(|| game_id(attack.target_id)),
                    ..Default::default()
                })
                .encode()
                {
                    self.broadcast(online, &stage);
                }
            }

            while !use_deadlines && attack.impacts.last().is_some_and(|impact| impact.at <= now) {
                let impact = attack.impacts.pop().unwrap();
                npc_fight
                    .1
                    .extend(npc_hits(self, &attack, &impact, npc_fight.0));
                let hits = resolve_attack_hit(
                    self,
                    &attack,
                    &impact,
                    online,
                    next_hit_id,
                    catalog,
                    timing,
                );
                npc_fight.2.extend(hits.recoils);
                self.combat_ai.note_hit(hits.landed);
                if hits.target_died {
                    target_died = true;
                    attack.impacts.clear();
                }
            }

            let finished = attack.impacts.is_empty() && now >= attack.ends_at;
            if target_died {
                self.drop_aggro(attack.target_id);
                self.combat_ai.reset();
            }
            let end_xyz = if finished {
                // The move ends at the last walkable point,
                // and the action end reports where the NPC actually stands.
                self.xyz = crate::game::terrain::walk_reachable(
                    self.space.zone_id(),
                    self.xyz,
                    attack.end_xyz,
                    true,
                )
                .end;
                let roll = crate::damage::Roll::unit(&mut self.wander_rng);
                self.combat_ai.finish_work(roll);
                self.xyz
            } else {
                npc_xyz
            };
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
            rotate_angle: 90.0,
            max_targets: 1,
            atk: 1.0,
            height: None,
            exact: true,
            ..Default::default()
        };
        let hits = |x, y| {
            let body = Body {
                center: [x, y, 0.0],
                radius: 0.0,
                height: 0.0,
            };
            hit_area::touches(&area, 0.0, [0.0; 3], body)
        };
        assert!(hits(-50.0, 100.0));
        assert!(!hits(-20.0, 100.0)); // Inner radius.
        assert!(!hits(-90.0, 100.0)); // Just outside the outer radius.
        assert!(!hits(-50.0, 122.0)); // Just beyond the sector edge.
        assert!(!hits(50.0, 100.0)); // Opposite side.
    }

    fn standing(at: [f32; 3]) -> Body {
        player_body(at)
    }

    fn attack(areas: Vec<SkillArea>) -> (ActiveNpcAttack, NpcImpact) {
        let now = Instant::now();
        let attack = ActiveNpcAttack {
            zone: 5,
            target_id: 1,
            skill_id: 1308,
            categories: Vec::new(),
            ignore_defence: false,
            blockable_all_around: false,
            action_id: 1,
            started_at: now,
            speed: 1.0,
            attacker: crate::damage::Attacker::npc(0, 0, 1, 0.0, false),
            type_factors: Default::default(),
            impacts: Vec::new(),
            ends_at: now,
            end_xyz: [0.0; 3],
            start_xyz: [0.0; 3],
            heading: 0,
            motion: Vec::new(),
            later_stages: Vec::new(),
            target_npc: None,
        };
        let impact = NpcImpact {
            at: now,
            damage: 0,
            power: 0.0,
            areas,
            abnormalities: Vec::new(),
        };
        (attack, impact)
    }

    #[test]
    fn a_ring_far_behind_the_caster_is_a_beam_ahead() {
        // Skill 1107 of the hunting zone 3040: 500 units each way, about 190 wide.
        let beam = SkillArea {
            radius: 55_000.0,
            min_radius: 54_000.0,
            angle: 0.2,
            offset: -54_500.0,
            ..Default::default()
        };
        let (attack, impact) = attack(vec![beam]);
        let hits = |x, y| attack.reaches(&impact, standing([x, y, 0.0]));
        for x in [-480.0, 0.0, 250.0, 480.0] {
            assert!(hits(x, 0.0) && hits(x, 90.0) && hits(x, -90.0), "{x}");
            assert!(!hits(x, 160.0) && !hits(x, -160.0), "{x}");
        }
        assert!(!hits(600.0, 0.0) && !hits(-600.0, 0.0));
    }

    #[test]
    fn a_room_wide_circle_ends_at_its_height_and_the_limit_of_sight() {
        let room = SkillArea {
            radius: 20_000.0,
            angle: 360.0,
            height: Some((0.0, 60.0)),
            on_ground: true,
            ..Default::default()
        };
        let (attack, impact) = attack(vec![room]);
        let hits = |x, z| attack.reaches(&impact, standing([x, 0.0, z]));
        // Without ground data everybody stands on the ground, at most 1,000 up or down.
        assert!(hits(19_900.0, 0.0) && hits(5_000.0, 900.0) && hits(5_000.0, -900.0));
        assert!(!hits(20_100.0, 0.0) && !hits(5_000.0, 1_100.0));
        // On a ledge the height counts from the ledge: a jump of 70 leads over the area.
        let origin = [0.0; 3];
        let jumping = |z| hit_area::follows_ground(&room, origin, 300.0, standing([0.0, 0.0, z]));
        assert!(jumping(300.0) && jumping(355.0) && !jumping(370.0));
        let seen = SkillArea {
            needs_sight: true,
            ..room
        };
        let at = |x| hit_area::in_sight(5, &seen, origin, standing([x, 0.0, 0.0]));
        assert!(at(14_900.0) && !at(15_100.0));
    }

    #[test]
    fn stage_motion_clamped_to_zero_still_emits_anim_seq_entries() {
        let seqs = [tera_datacenter::SkillAnimSeq {
            duration_ms: 600,
            xy_rate: 1.5,
            z_rate: 1.0,
            distance: 300.0,
            move_dir: 0,
            pace: None,
        }];
        let (end, dest, wire) =
            resolve_stage_motion([100.0, 0.0, 0.0], 0, [130.0, 0.0, 0.0], 1.0, 1.0, &seqs);
        assert_eq!(end, [100.0, 0.0, 0.0]);
        assert_eq!(dest, end);
        assert_eq!(wire.len(), 1);
        assert_eq!((wire[0].Duration, wire[0].Distance), (600, 0.0));
    }

    #[test]
    fn stage_motion_consumes_clamped_distance_and_ignores_xy_rate() {
        let seqs = [
            tera_datacenter::SkillAnimSeq {
                duration_ms: 300,
                xy_rate: 2.0,
                z_rate: 1.0,
                distance: 100.0,
                move_dir: 0,
                pace: None,
            },
            tera_datacenter::SkillAnimSeq {
                duration_ms: 400,
                xy_rate: 0.5,
                z_rate: 1.0,
                distance: 200.0,
                move_dir: 0,
                pace: None,
            },
        ];
        // Target at x = 200 -> stop short at 200 - ROOT_MOTION_STOP_SHORT (40) = 160 units forward.
        let (end, dest, wire) =
            resolve_stage_motion([0.0; 3], 0, [200.0, 0.0, 0.0], 1.0, 1.0, &seqs);
        assert!((end[0] - 160.0).abs() < 0.01);
        assert_eq!(dest, end);
        assert_eq!(wire.len(), 2);
        assert!((wire[0].Distance - 100.0).abs() < 0.01);
        assert!((wire[1].Distance - 60.0).abs() < 0.01);
    }

    #[test]
    fn stage_motion_backward_keeps_positive_wire_distance_and_scales_by_npc_scale() {
        let seqs = [tera_datacenter::SkillAnimSeq {
            duration_ms: 500,
            xy_rate: 1.0,
            z_rate: 1.0,
            distance: 200.0,
            move_dir: i16::MIN,
            pace: None,
        }];
        // Unshortened back-jump with npc_scale = 1.5 -> moves -300 along X, empty wire AnimSeq, Dest = 0.
        let (end, dest, wire) =
            resolve_stage_motion([0.0; 3], 0, [50.0, 0.0, 0.0], 1.5, 1.0, &seqs);
        assert!((end[0] + 300.0).abs() < 0.1);
        assert_eq!(dest, [0.0; 3]);
        assert!(wire.is_empty());

        // Slowed by skill_move_rate = 0.5 -> moves -150 along X, positive wire Distance = 150.
        let (end, dest, wire) =
            resolve_stage_motion([0.0; 3], 0, [50.0, 0.0, 0.0], 1.5, 0.5, &seqs);
        assert!((end[0] + 150.0).abs() < 0.1);
        assert_eq!(dest, [0.0; 3]);
        assert_eq!(wire.len(), 1);
        assert!((wire[0].Distance - 150.0).abs() < 0.01);
    }
}
