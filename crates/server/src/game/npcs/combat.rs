// SPDX-License-Identifier: AGPL-3.0-only
//! Active NPC attack lifecycle, per-stage root-motion resolution, telegraph area checks, and
//! deadline-driven impact dispatch.

mod hits;
mod launch;
mod projectiles;
pub(super) use hits::HEALED;
use hits::{Candidate, npc_candidates, npc_hits, resolve_attack_hit};
pub(super) use projectiles::{Launched, Projectiles};

use super::combat_ai::Chosen;
use super::{
    ImpactDeadline, NpcRegistry, Obstacles, Online, Players, SpawnedNpc, broadcast_space,
    dist_sq_3d, game_id,
};
use crate::fallbacks::{Fallback, NpcReason, Usage};
use crate::game::target_count::{self, Crowd};
use crate::game::{
    hit_area::{self, Body},
    hp_change::{FixedChange, ends_fight},
    target_condition::Subject,
};
use std::{cmp::Reverse, collections::BinaryHeap, f32::consts::PI, time::Duration};
use tera_datacenter::NpcAiAction;
use tera_datacenter::{AreasAt, NpcAttackSkill, NpcLaunch, OwnSide, SkillArea};
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

/// How far above the feet of its target an arrow ends for the client.
const ARROW_END_RAISE: f32 = 25.0;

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
    /// No immunity of the target helps against this attack.
    pub breaks_immunity: bool,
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
    /// What it gives to its caster and its side, latest first.
    pub(super) gifts: Vec<super::gifts::DueGift>,
    /// Whom it calls, latest first.
    pub(super) calls: Vec<super::summons::DueCall>,
    /// Stages after the first, as `(stage index, start time, dest, animation)`, latest first.
    pub later_stages: Vec<(u32, Instant, [f32; 3], Vec<ActionStageAnimSeq>)>,
    /// The NPC this attack aims at, when it is not a player.
    pub target_npc: Option<u64>,
    /// Where its areas lie, unless they go with the caster.
    pub(super) areas_at: Option<[f32; 3]>,
    /// Where the middle of its target was when it began: its projectiles fly there.
    pub(super) aim: [f32; 3],
    /// When the arrow of a shot leaves, until it has.
    pub(super) arrow_at: Option<Instant>,
    /// The owner of the summon, whom a shot for its own side is meant for.
    pub(super) helps: Option<i32>,
    /// Whom the areas with a shared `Targeting@id` have struck already.
    pub(super) struck: Vec<(i32, u64)>,
    /// Where a projectile started. A block faces that place, wherever the projectile is by now;
    /// whether it strikes from behind depends on where it is.
    pub(super) thrown_from: Option<[f32; 3]>,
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
    /// Set when it only changes the HP of the attacker's own side; it strikes nobody then.
    pub(super) own_side: Option<OwnSide>,
    /// What its areas ask of their targets, by [`SkillArea::place`].
    pub(super) conditions: Vec<((u32, u32), &'static tera_assets::TargetCondition)>,
    /// It strikes again each time this long passes, up to the given moment.
    pub(super) repeats: Option<(Duration, Instant)>,
    /// `Targeting@id` over zero: all areas with this ID strike a target once per cast.
    pub(super) once: Option<i32>,
    /// Set when it launches a projectile and strikes nobody itself.
    pub(super) launch: Option<NpcLaunch>,
    /// The arrow of a shot: it strikes the target of the attack, wherever it is, and nobody
    /// else. For the own side it is meant for the owner of a summon.
    pub(super) shot: bool,
}

/// An area that takes a creature as its target.
struct Taken<'a> {
    area: &'a SkillArea,
    /// It does something to it; else its condition fails.
    strikes: bool,
}

impl NpcImpact {
    /// Whether one of its areas pushes or pulls whom it staggers.
    fn pushes(&self) -> bool {
        let mut reactions = self.areas.iter().filter_map(|area| area.reaction);
        reactions.any(|reaction| reaction.push.is_some())
    }

    /// A single strike of `areas` for enemies, without power.
    pub(super) fn new(at: Instant, areas: Vec<SkillArea>) -> Self {
        Self {
            at,
            damage: 0,
            power: 0.0,
            areas,
            abnormalities: Vec::new(),
            own_side: None,
            conditions: Vec::new(),
            repeats: None,
            once: None,
            launch: None,
            shot: false,
        }
    }

    /// The moment of its last strike.
    fn last_at(&self) -> Instant {
        let Some((every, until)) = self.repeats else {
            return self.at;
        };
        let left = until.saturating_duration_since(self.at);
        let times = left.as_nanos() / every.as_nanos().max(1);
        self.at + every * u32::try_from(times).unwrap_or(0)
    }

    /// Itself at its next strike.
    fn again(mut self) -> Option<Self> {
        let (every, until) = self.repeats?;
        self.at += every;
        (self.at <= until).then_some(self)
    }

    fn condition(&self, area: &SkillArea) -> Option<&'static tera_assets::TargetCondition> {
        let place = area.place?;
        let found = self.conditions.iter().find(|&&(at, _)| at == place);
        found.map(|&(_, condition)| condition)
    }

    /// The power against a target that `areas` strike. Without conditions everybody takes that
    /// of the strongest area.
    fn power_of(&self, areas: &[&SkillArea]) -> f64 {
        if self.conditions.is_empty() {
            return self.power;
        }
        let strongest = self.areas.iter().fold(0.0, |most, area| area.atk.max(most));
        let own = areas.iter().fold(0.0, |most, area| area.atk.max(most));
        if own > 0.0 {
            self.power * f64::from(own / strongest)
        } else {
            0.0
        }
    }

    /// The place of each of `victims`, whose striking areas these are, among those that the first
    /// of its areas takes. An emulator choice: players and NPCs count apart.
    fn places<'a>(&self, victims: impl Iterator<Item = &'a [Taken<'a>]>) -> Vec<Crowd> {
        let index = |area: &SkillArea| self.areas.iter().position(|it| std::ptr::eq(it, area));
        let first = |taken: &'a [Taken<'a>]| {
            let striking = taken.iter().find(|it| it.strikes);
            striking.or(taken.first()).and_then(|it| index(it.area))
        };
        target_count::places(&victims.map(first).collect::<Vec<_>>(), 0)
    }

    /// The most targets of the widest area, `None` without a limit.
    fn most_targets(&self) -> Option<usize> {
        let most = self.areas.iter().map(|area| area.max_targets).max();
        most.and_then(|most| usize::try_from(most).ok())
            .filter(|&most| most > 0)
    }

    /// Whether it can cost a target HP.
    fn harms(&self) -> bool {
        let loses = |area: &SkillArea| {
            area.hp_change
                .is_some_and(|change| change.points < 0.0 || change.share < 0.0)
        };
        self.power > 0.0 || self.damage > 0 || self.areas.iter().any(loses)
    }
}

/// Resolves one NPC skill stage's root motion, wire `AnimSeq`, and `S_ACTION_STAGE` `Dest`:
/// - `AnimSeq.Distance` on the wire is always non-negative (`AnimationData@moveDir` gives the
///   direction on the client, while the server advances along `heading + move_dir`).
/// - Forward-only stages (`move_dir == 0`) stop `gap` short of a target in the front ±90°
///   sector, where the two bodies touch.
/// - Whenever a stage's distance is shortened (including to `0.0`), every authored `AnimSeq`
///   entry is sent so the client does not fall back to the full default `AnimationData` travel;
///   unmodified stages send an empty `AnimSeq` and `Dest = [0.0; 3]`.
pub(super) fn resolve_stage_motion(
    start_xyz: [f32; 3],
    heading: i16,
    (target_xyz, gap): ([f32; 3], f32),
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
            let limit = (dist_2d - gap).max(0.0);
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
    /// When its next impact strikes, or the arrow of its shot leaves.
    fn next_due(&self) -> Option<Instant> {
        let strikes = self.impacts.last().map(|impact| impact.at);
        self.arrow_at.into_iter().chain(strikes).min()
    }

    /// Puts an impact that has struck back in line for its next strike.
    fn put_back(&mut self, impact: NpcImpact) {
        if let Some(next) = impact.again() {
            let place = self.impacts.partition_point(|other| other.at > next.at);
            self.impacts.insert(place, next);
        }
    }

    /// Whether `target` has had the one strike it takes from the areas of `impact`.
    fn is_spared(&self, impact: &NpcImpact, target: u64) -> bool {
        impact
            .once
            .is_some_and(|id| self.struck.contains(&(id, target)))
    }

    fn note_struck(&mut self, impact: &NpcImpact, targets: impl IntoIterator<Item = u64>) {
        if let Some(id) = impact.once {
            self.struck
                .extend(targets.into_iter().map(|target| (id, target)));
        }
    }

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

    /// Where its areas have their center at `at`.
    pub(super) fn center_at(&self, at: Instant) -> [f32; 3] {
        self.areas_at.unwrap_or_else(|| self.position_at(at))
    }

    /// The areas of `impact` that take `target`, who is `subject`, at the impact time. Only
    /// `wide` ones, at this scale, reach players too far away to see the NPC; whether a wall
    /// shelters from another area is not known, so it has to see whom it strikes.
    fn taking<'a>(
        &self,
        impact: &'a NpcImpact,
        target: Body,
        subject: Option<&Subject>,
        wide: Option<f32>,
    ) -> Vec<Taken<'a>> {
        let origin = self.center_at(impact.at);
        let mut taken: Vec<Taken<'a>> = Vec::new();
        for area in &impact.areas {
            // Of the areas of one targeting only the first that takes a target counts.
            let targeting = |area: &SkillArea| area.place.map(|(targeting, _)| targeting);
            let again = targeting(area).is_some()
                && taken.iter().any(|it| targeting(it.area) == targeting(area));
            let asked = impact.condition(area).zip(subject);
            if again
                || wide.is_some_and(|scale| !area.is_wide(scale))
                || asked.is_some_and(|(condition, subject)| !subject.is_taken(condition))
                || !match impact.shot {
                    true => self.arrow_reaches(area, self.position_at(impact.at), target),
                    false => self.area_reaches(area, origin, target),
                }
            {
                continue;
            }
            taken.push(Taken {
                area,
                strikes: asked.is_none_or(|(condition, subject)| subject.is_struck(condition)),
            });
        }
        taken
    }

    /// Whether the arrow of a shot gets from `origin` to `target`. Walls stop only those that
    /// ask for sight.
    fn arrow_reaches(&self, area: &SkillArea, origin: [f32; 3], target: Body) -> bool {
        !area.needs_sight || hit_area::in_sight(self.zone, area, origin, target)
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
    /// What the skill protects its caster, NPC template `npc`, from.
    pub(super) fn guard(
        &self,
        npc: tera_datacenter::QuestNpc,
    ) -> &'static tera_assets::ReactionGuard {
        let npc = npc.skill_lender();
        tera_assets::npc_reaction_guard(
            npc.hunting_zone_id,
            npc.template_id,
            (self.skill_id & 0xFFFF) as u32,
        )
    }

    /// Whether the attack passes through the block of a target that `areas` strike: the skill
    /// ignores defence, or one of them carries `subIgnoreDefence`.
    fn ignores_block(&self, areas: &[&SkillArea]) -> bool {
        self.ignore_defence || areas.iter().any(|area| area.ignore_defence)
    }
}

/// The hit cylinder of a player standing at `xyz`.
pub(super) fn player_body(xyz: [f32; 3]) -> Body {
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
        let projectile = self.projectiles.next_due();
        while let Some(&Reverse(deadline)) = queue.peek() {
            if self
                .npcs
                .get(&deadline.npc_id)
                .is_some_and(|npc| deadline.matches(npc))
            {
                return Some(projectile.map_or(deadline.at, |at| at.min(deadline.at)));
            }
            queue.pop();
        }
        projectile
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
            // The arrow of a shot leaves before it strikes.
            let shooter = self.npcs.get_mut(&deadline.npc_id);
            if let Some(attack) = shooter.and_then(|npc| npc.active_attack.as_mut())
                && attack.arrow_at == Some(deadline.at)
            {
                attack.arrow_at = None;
                if let Some(at) = attack.next_due() {
                    queue.push(Reverse(ImpactDeadline { at, ..deadline }));
                }
                let npc = &self.npcs.get(&deadline.npc_id).unwrap();
                let attack = npc.active_attack.as_ref().unwrap();
                npc.send_arrow(&online, attack, |id| {
                    let target = self.npcs.get(&id).filter(|npc| npc.alive);
                    target.map(|npc| (npc.space, npc.xyz))
                });
                continue;
            }
            let catalog = self.catalog.clone();
            let catalog = catalog.as_deref();
            let asks = |npc: &SpawnedNpc| {
                let attack = npc.active_attack.as_ref();
                attack
                    .and_then(|attack| attack.impacts.last())
                    .is_some_and(|impact| !impact.conditions.is_empty())
            };
            let conditional = self.npcs.get(&deadline.npc_id).is_some_and(asks);
            let pushes = |npc: &SpawnedNpc| {
                let attack = npc.active_attack.as_ref();
                attack
                    .and_then(|attack| attack.impacts.last())
                    .is_some_and(NpcImpact::pushes)
            };
            let obstacles = match self.npcs.get(&deadline.npc_id).is_some_and(pushes) {
                true => Obstacles::of(self.npcs.within(space)),
                false => Obstacles::default(),
            };
            let side = self.npcs.get(&deadline.npc_id).map(SpawnedNpc::side);
            let fighters: Vec<(Candidate, bool)> = self
                .npcs
                .within(space)
                .filter(|other| other.game_id != deadline.npc_id && other.alive && !other.returning)
                .filter(|other| side.is_some_and(|side| side.meets(other.side())))
                .map(|other| {
                    let hostile = !other.template.is_villager && other.can_be_attacked();
                    let candidate = Candidate {
                        id: other.game_id,
                        body: other.body(),
                        subject: conditional.then(|| other.subject(now, catalog)),
                    };
                    (candidate, hostile == is_villager)
                })
                .collect();
            let Some(npc) = self.npcs.get_mut(&deadline.npc_id) else {
                continue;
            };
            let mut attack = npc.active_attack.take().unwrap();
            let impact = attack.impacts.pop().unwrap();
            self.launched.extend(Launched::by(npc, &attack, &impact));
            let own = impact.own_side.is_some();
            let candidates = fighters
                .into_iter()
                .filter(|&(_, opposes)| opposes != own)
                .map(|(candidate, _)| candidate);
            let on_npcs = npc_hits(npc, &attack, &impact, candidates, catalog);
            attack.note_struck(&impact, on_npcs.iter().map(|hit| hit.target));
            self.npc_hits.extend(on_npcs);
            let hits = resolve_attack_hit(
                npc,
                &attack,
                &impact,
                (&mut online, &obstacles),
                &mut self.next_hit_id,
                catalog,
                timing,
            );
            self.recoils.extend(hits.recoils);
            npc.combat_ai.note_hit(hits.landed, now);
            attack.note_struck(&impact, hits.struck);
            if hits.target_died {
                // The killed player leaves the hate list; the next entry becomes the target.
                npc.drop_aggro(attack.target_id);
                attack.impacts.clear();
            } else {
                attack.put_back(impact);
                if let Some(at) = attack.next_due() {
                    queue.push(Reverse(ImpactDeadline { at, ..deadline }));
                }
            }
            npc.active_attack = Some(attack);
        }
        self.advance_projectiles(&mut online, now);
        self.apply_npc_hits(&online, now);
    }
}

/// The number of the enraged version of an NPC's attack, if it has one: 1,000 more. Inferred
/// from the authored AIs, which play 99 of 100 such skills in rage only.
fn enraged_version(skill_id: u32) -> Option<u32> {
    (1_001..2_000).contains(&skill_id).then(|| skill_id + 1_000)
}

impl SpawnedNpc {
    /// Whether it has arrows for its enemies.
    pub(super) fn shoots(&self) -> bool {
        let mut skills = self.attack_skills.iter();
        skills.any(|skill| skill.arrow_ms.is_some() && skill.own_side.is_empty())
    }

    /// Tells the clients that the arrow of `attack` leaves, if its target is still there.
    /// `place` finds a living NPC.
    fn send_arrow(
        &self,
        online: &Online,
        attack: &ActiveNpcAttack,
        place: impl Fn(u64) -> Option<(crate::npcs::WorldSpace, [f32; 3])>,
    ) {
        let of_player = |id| {
            let player = online.players.get(&id)?;
            let there = player.hp > 0 && player.targetable() && self.space.contains_player(player);
            there.then(|| (game_id(id), [player.x, player.y, player.z]))
        };
        let of_npc = |id| {
            let (space, xyz) = place(id)?;
            (space == self.space).then_some((id, xyz))
        };
        let target = match (attack.helps, attack.target_npc) {
            (Some(owner), _) => of_player(owner),
            (None, Some(id)) => of_npc(id),
            (None, None) => of_player(attack.target_id),
        };
        let Some((target, [x, y, z])) = target else {
            return;
        };
        let arrow = S_INSTANCE_ARROW {
            Targets: vec![ArrowTarget {
                Index: 0,
                Target: target,
            }],
            Ends: vec![ArrowEnd {
                X: x,
                Y: y,
                Z: z + ARROW_END_RAISE,
            }],
            Source: self.game_id,
            TemplateId: self.template.key.skill_lender().template_id,
            SkillId: attack.skill_id,
            ActionId: attack.action_id,
        };
        if let Ok(arrow) = arrow.encode() {
            self.broadcast(online, &arrow);
        }
    }

    /// The attack of an NPC without an authored choice, against a player with `target_max_hp`.
    pub(super) fn select_attack(
        &self,
        distance: f32,
        attack_range: f32,
        target_max_hp: Option<i64>,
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
        // that has nothing else still casts it, and still blows itself up.
        let damaging = || {
            self.attack_skills.iter().filter(|skill| {
                skill.deals_damage() && !ends_fight(skill, target_max_hp, self.max_hp)
            })
        };
        // Skill 2xxx is what an enraged NPC plays instead of its skill 1xxx.
        let enraged = self.is_enraged(Instant::now());
        let of_its_mood = || {
            damaging().filter(|skill| {
                if enraged {
                    let version = enraged_version(skill.skill_id);
                    !damaging().any(|other| Some(other.skill_id) == version)
                } else {
                    let is_version = |other: &NpcAttackSkill| {
                        enraged_version(other.skill_id) == Some(skill.skill_id)
                    };
                    !self.attack_skills.iter().any(is_version)
                }
            })
        };
        let last = |skill: &NpcAttackSkill| {
            skill.is_inescapable() || self.suicides.contains(&skill.skill_id)
        };
        let spared = of_its_mood().any(|skill| !last(skill));
        let attacks = || of_its_mood().filter(move |skill| !(spared && last(skill)));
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
            &mut Vec<Launched>,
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
            let skills_of = self.template.key.skill_lender().template_id;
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
                    TemplateId: skills_of,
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
                self.mark_target(online, &attack, index);
            }

            if !use_deadlines && attack.arrow_at.is_some_and(|at| at <= now) {
                attack.arrow_at = None;
                self.send_arrow(online, &attack, |id| {
                    npc_fight.0.get(&id).map(|npc| (npc.space(), npc.xyz))
                });
            }

            while !use_deadlines && attack.impacts.last().is_some_and(|impact| impact.at <= now) {
                let impact = attack.impacts.pop().unwrap();
                npc_fight.3.extend(Launched::by(self, &attack, &impact));
                let candidates = npc_candidates(self, &impact, npc_fight.0, catalog);
                let on_npcs = npc_hits(self, &attack, &impact, candidates, catalog);
                attack.note_struck(&impact, on_npcs.iter().map(|hit| hit.target));
                npc_fight.1.extend(on_npcs);
                let obstacles = match impact.pushes() {
                    true => Obstacles::among(npc_fight.0, self.space),
                    false => Obstacles::default(),
                };
                let hits = resolve_attack_hit(
                    self,
                    &attack,
                    &impact,
                    (&mut *online, &obstacles),
                    next_hit_id,
                    catalog,
                    timing,
                );
                npc_fight.2.extend(hits.recoils);
                self.combat_ai.note_hit(hits.landed, now);
                attack.note_struck(&impact, hits.struck);
                if hits.target_died {
                    target_died = true;
                    attack.impacts.clear();
                } else {
                    attack.put_back(impact);
                }
            }

            while attack.gifts.last().is_some_and(|due| due.at <= now) {
                let due = attack.gifts.pop().unwrap();
                self.aftermath.push(super::gifts::Aftermath::Gift {
                    origin: attack.center_at(due.at),
                    heading: attack.heading,
                    due: Box::new(due),
                });
            }

            while let Some(due) = attack.calls.pop_if(|due| due.at <= now) {
                let aim = attack.target_id;
                self.aftermath
                    .push(super::gifts::Aftermath::Call(due.call, aim));
            }

            let finished = attack.impacts.is_empty() && now >= attack.ends_at;
            if target_died {
                self.drop_aggro(attack.target_id);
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
                self.combat_ai.finish_work();
                self.xyz
            } else {
                npc_xyz
            };
            let (skill_id, action_id) = (attack.skill_id, attack.action_id);
            self.active_attack = Some(attack);
            if finished {
                self.drop_attack();
            }
            if finished
                && let Ok(end) = (S_ACTION_END {
                    GameId: npc_gid,
                    X: end_xyz[0],
                    Y: end_xyz[1],
                    Z: end_xyz[2],
                    Heading: npc_heading,
                    TemplateId: skills_of,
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
        (npc.alive || npc.last_act.is_some())
            && npc.active_attack.as_ref().is_some_and(|attack| {
                attack.action_id == self.action_id && attack.next_due() == Some(self.at)
            })
    }
}

#[cfg(test)]
mod shot_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_areas_of_an_aimed_skill_lie_where_its_target_stood() {
        let (mut attack, impact) = attack(vec![SkillArea {
            radius: 40.0,
            angle: 360.0,
            ..Default::default()
        }]);
        let from = attack.start_xyz;
        let mut skill: NpcAttackSkill = serde_json::from_value(serde_json::json!({
            "SkillId": 1101, "AttackRange": 200.0, "AttackRangeMax": 400.0
        }))
        .unwrap();
        let target = [300.0, 0.0, 30.0];
        let place = |skill: &NpcAttackSkill, target| launch::areas_place(skill, 5, from, target);
        assert_eq!(place(&skill, target), None);
        // Without a farthest reach, or with one of 0, `attackRange` is the limit.
        for max in [None, Some(0.0)] {
            let limited = NpcAttackSkill {
                attack_range_max: max,
                areas_at: AreasAt::Target,
                ..skill.clone()
            };
            assert_eq!(
                place(&limited, [150.0, 0.0, 30.0]),
                Some([150.0, 0.0, 30.0])
            );
            assert_eq!(place(&limited, target), Some([200.0, 0.0, 0.0]));
        }
        for places in [AreasAt::Target, AreasAt::TowardTarget] {
            skill.areas_at = places;
            assert_eq!(place(&skill, target), Some(target));
            // No farther than the skill is made for.
            assert_eq!(place(&skill, [0.0, 900.0, 30.0]), Some([0.0, 400.0, 0.0]));
        }
        let mut strikes = |at, areas_at| {
            attack.areas_at = areas_at;
            let taken = attack.taking(&impact, standing(at), None, None);
            !taken.is_empty()
        };
        assert!(!strikes(target, None), "too far from the caster");
        assert!(strikes(target, Some(target)));
        // It is settled when the skill begins: who has gone on is safe, also beside the caster.
        assert!(!strikes([300.0, 100.0, 30.0], Some(target)));
        assert!(!strikes([10.0, 0.0, 0.0], Some(target)));
    }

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
            gifts: Vec::new(),
            calls: Vec::new(),
            zone: 5,
            target_id: 1,
            skill_id: 1308,
            categories: Vec::new(),
            ignore_defence: false,
            blockable_all_around: false,
            breaks_immunity: false,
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
            areas_at: None,
            aim: [0.0; 3],
            arrow_at: None,
            helps: None,
            struck: Vec::new(),
            thrown_from: None,
        };
        (attack, NpcImpact::new(now, areas))
    }

    fn reaches(attack: &ActiveNpcAttack, impact: &NpcImpact, at: [f32; 3]) -> bool {
        !attack.taking(impact, standing(at), None, None).is_empty()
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
        let hits = |x, y| reaches(&attack, &impact, [x, y, 0.0]);
        for x in [-480.0, 0.0, 250.0, 480.0] {
            assert!(hits(x, 0.0) && hits(x, 90.0) && hits(x, -90.0), "{x}");
            assert!(!hits(x, 160.0) && !hits(x, -160.0), "{x}");
        }
        assert!(!hits(600.0, 0.0) && !hits(-600.0, 0.0));
    }

    #[test]
    fn an_arrow_finds_its_target_anywhere_and_a_wall_stops_only_that_of_a_summon() {
        let near = SkillArea {
            radius: 50.0,
            angle: 0.0,
            height: Some((29.0, 29.0)),
            ..Default::default()
        };
        let shot = |needs_sight| {
            let area = SkillArea {
                needs_sight,
                ..near
            };
            let (mut attack, impact) = attack(vec![area]);
            attack.zone = crate::game::terrain::walled_continent();
            let shot = NpcImpact {
                shot: true,
                ..impact
            };
            (attack, shot)
        };
        let (attack, of_monster) = shot(false);
        let (mut summon, of_summon) = shot(true);
        for at in [[600.0, 0.0, 0.0], [-600.0, 300.0, 0.0], [20.0, 0.0, 0.0]] {
            assert!(reaches(&attack, &of_monster, at), "{at:?}");
            assert!(reaches(&summon, &of_summon, at), "{at:?}");
        }
        // The wall stands at 1,000, but not between two who touch.
        let behind = [1_100.0, 0.0, 0.0];
        assert!(reaches(&attack, &of_monster, behind));
        assert!(!reaches(&summon, &of_summon, behind));
        summon.start_xyz = [990.0, 0.0, 0.0];
        assert!(!reaches(&summon, &of_summon, behind));
        assert!(reaches(&summon, &of_summon, [1_012.0, 0.0, 0.0]));
        // The storey above keeps it off, though it lies straight overhead.
        summon.start_xyz = [-1_250.0, -1_250.0, 0.0];
        assert!(!reaches(&summon, &of_summon, [-1_250.0, -1_250.0, 300.0]));
        // An area does not reach that far.
        let strike = NpcImpact {
            shot: false,
            ..of_monster
        };
        assert!(!reaches(&attack, &strike, [600.0, 0.0, 0.0]));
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
        let hits = |x, z| reaches(&attack, &impact, [x, 0.0, z]);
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
    fn a_repeating_impact_keeps_its_place_among_the_others_until_it_ends() {
        let (mut attack, impact) = attack(Vec::new());
        let start = impact.at;
        let ms = |ms| start + Duration::from_millis(ms);
        let every = NpcImpact {
            repeats: Some((Duration::from_millis(300), ms(1_000))),
            ..NpcImpact::new(start, Vec::new())
        };
        assert_eq!(every.last_at(), ms(900));
        attack.impacts = vec![
            NpcImpact::new(ms(700), Vec::new()),
            NpcImpact::new(ms(300), Vec::new()),
            every,
        ];
        let mut struck = Vec::new();
        while let Some(impact) = attack.impacts.pop() {
            struck.push((
                impact.at.duration_since(start).as_millis(),
                impact.repeats.is_some(),
            ));
            attack.put_back(impact);
        }
        let again = [
            (0, true),
            (300, false),
            (300, true),
            (600, true),
            (700, false),
            (900, true),
        ];
        assert_eq!(struck, again);
    }

    #[test]
    fn areas_with_a_shared_id_strike_a_target_once() {
        let (mut attack, mut impact) = attack(Vec::new());
        attack.note_struck(&impact, [7]);
        assert!(
            !attack.is_spared(&impact, 7),
            "without an ID every strike counts"
        );
        impact.once = Some(1);
        attack.note_struck(&impact, [7]);
        assert!(attack.is_spared(&impact, 7) && !attack.is_spared(&impact, 8));
        impact.once = Some(2);
        assert!(!attack.is_spared(&impact, 7));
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
        let (end, dest, wire) = resolve_stage_motion(
            [100.0, 0.0, 0.0],
            0,
            ([130.0, 0.0, 0.0], 40.0),
            1.0,
            1.0,
            &seqs,
        );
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
        // Target at x = 200, bodies touch at 40 -> 160 units forward.
        let (end, dest, wire) =
            resolve_stage_motion([0.0; 3], 0, ([200.0, 0.0, 0.0], 40.0), 1.0, 1.0, &seqs);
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
            resolve_stage_motion([0.0; 3], 0, ([50.0, 0.0, 0.0], 40.0), 1.5, 1.0, &seqs);
        assert!((end[0] + 300.0).abs() < 0.1);
        assert_eq!(dest, [0.0; 3]);
        assert!(wire.is_empty());

        // Slowed by skill_move_rate = 0.5 -> moves -150 along X, positive wire Distance = 150.
        let (end, dest, wire) =
            resolve_stage_motion([0.0; 3], 0, ([50.0, 0.0, 0.0], 40.0), 1.5, 0.5, &seqs);
        assert!((end[0] + 150.0).abs() < 0.1);
        assert_eq!(dest, [0.0; 3]);
        assert_eq!(wire.len(), 1);
        assert!((wire[0].Distance - 150.0).abs() < 0.01);
    }
}
