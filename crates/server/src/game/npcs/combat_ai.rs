// SPDX-License-Identifier: AGPL-3.0-only
//! Data-driven NPC combat AI: work selection, direction/range/HP conditions, short-term triggers,
//! linked follow-up works, flee rules, and anger-mode actions.

use std::{
    collections::{HashMap, VecDeque},
    f32::consts::PI,
    time::{Duration, Instant},
};

use tera_datacenter::{NpcAiAction, NpcAiCondition, NpcAiMove, NpcAiNext, PICK_RANDOM};

use crate::damage::Roll;

use super::SpawnedNpc;

/// Radians to TERA angle units, as the historical server converts them (slightly below
/// `32768 / PI`).
const UNITS_PER_RADIAN: f32 = 10_430.219;

/// Where a player stands, as the AI conditions see it: the current target or a candidate of
/// the hate list for a target selector.
#[derive(Clone, Copy, Debug)]
pub(super) struct TargetView {
    pub(super) char_id: i32,
    pub(super) xyz: [f32; 3],
    pub(super) distance: f32,
    /// Direction from the NPC to the target in TERA angle units (65,536 per turn).
    pub(super) angle: i16,
    pub(super) class: Option<i32>,
    /// HP over maximum HP (`GetTargetHpRatio`); zero when unknown, like a missing target.
    pub(super) health: f32,
}

impl TargetView {
    pub(super) fn new(from: [f32; 3], to: [f32; 3], distance: f32, class: Option<i32>) -> Self {
        let radians = (to[1] - from[1]).atan2(to[0] - from[0]);
        Self {
            char_id: 0,
            xyz: to,
            distance,
            // Truncated to an integer, then wrapped to 16 bits like the historical server.
            angle: (radians * UNITS_PER_RADIAN) as i32 as i16,
            class,
            health: 0.0,
        }
    }

    pub(super) fn of(mut self, char_id: i32) -> Self {
        self.char_id = char_id;
        self
    }

    pub(super) fn with_health(mut self, hp: i64, max_hp: i64) -> Self {
        self.health = if max_hp > 0 {
            hp as f32 / max_hp as f32
        } else {
            0.0
        };
        self
    }
}

/// Historical target selection among the hate-list players a selector accepted: 0 the nearest
/// on the ground, 1 the farthest, 2 the smallest absolute world direction from the NPC, and
/// `PICK_RANDOM` one chosen by `roll` (`0..1`). Ties keep the earlier candidate.
fn pick(origin: [f32; 3], mode: u8, roll: f64, candidates: &[TargetView]) -> Option<TargetView> {
    if mode == PICK_RANDOM {
        let index = (roll * candidates.len() as f64) as usize;
        return candidates
            .get(index.min(candidates.len().saturating_sub(1)))
            .copied();
    }
    let ground = |view: &TargetView| super::dist_sq_2d(origin, view.xyz);
    candidates.iter().copied().reduce(|best, next| {
        let better = match mode {
            0 => ground(&next) < ground(&best),
            1 => ground(&next) > ground(&best),
            2 => i32::from(next.angle).abs() < i32::from(best.angle).abs(),
            _ => false,
        };
        if better { next } else { best }
    })
}

/// Historical `GetTargetDir()`: the target direction minus the NPC heading, converted to
/// degrees with truncation toward zero. The difference is not wrapped, so a target just across
/// the rear seam reads close to `-360` or `360`.
fn target_dir(angle: i16, heading: i16) -> i32 {
    (i32::from(angle) - i32::from(heading)) * 360 / 65_536
}

/// Historical sector test of `PcTargetByDirectionEx`: the sector center is the heading plus the
/// authored direction, wrapped to 16 bits, and spans half the authored range on each side. The
/// target angle may match directly or one full turn up or down.
pub(super) fn in_sector(angle: i16, heading: i16, direction: i32, range: i32) -> bool {
    let offset = ((direction * 65_536 / 360) & 0xffff) as u16 as i16;
    let center = i32::from(heading.wrapping_add(offset));
    let half = ((range * 65_536 / 360) as u32 >> 1) as i32;
    let (low, high) = (center - half, center + half);
    let angle = i32::from(angle);
    [angle, angle + 65_536, angle - 65_536]
        .iter()
        .any(|angle| (low..=high).contains(angle))
}

#[derive(Default)]
pub(super) struct CombatAiState {
    pub(super) started: Option<Instant>,
    pub(super) flee_remaining: f32,
    flee_checked: bool,
    work_ready: HashMap<u32, Instant>,
    trigger_ready: HashMap<u32, Instant>,
    /// Work a trigger or the previous work selected; it runs next whatever its conditions.
    queued: Option<u32>,
    /// Link to follow when the current attack or move ends.
    after: Option<NpcAiNext>,
    /// Destination of a scripted move (`activeMove`).
    pub(super) moving: Option<[f32; 3]>,
    /// Event group an AI work started, for the registry to run.
    pub(super) pending_event: Option<u32>,
    /// The last ten works started (`IsPrevAttack`).
    recent: RecentWorks,
    /// The player a target selector chose for the queued trigger work.
    queued_target: Option<TargetView>,
    /// The player the chosen work aims at, when a selector picked someone other than the
    /// aggro target.
    pub(super) aimed: Option<TargetView>,
    /// When the NPC took its recent hits (`GetDamagedCount`).
    damaged: DamagedHits,
}

/// The hits an NPC took in the last 64 seconds, the span of the historical per-second ring
/// that `GetDamagedCount(seconds)` sums.
#[derive(Default)]
struct DamagedHits(VecDeque<Instant>);

impl DamagedHits {
    const SPAN: Duration = Duration::from_secs(64);

    fn record(&mut self, now: Instant) {
        while self
            .0
            .front()
            .is_some_and(|&at| now.saturating_duration_since(at) >= Self::SPAN)
        {
            self.0.pop_front();
        }
        self.0.push_back(now);
    }

    fn within(&self, seconds: u32, now: Instant) -> u32 {
        let span = Duration::from_secs(u64::from(seconds.min(64)));
        self.0
            .iter()
            .filter(|&&at| now.saturating_duration_since(at) < span)
            .count() as u32
    }
}

/// The historical AI attack history: a ring of the last ten work IDs. The slot index starts
/// at zero and advances before each write, so the first work lands in slot one.
#[derive(Default, Clone, Copy)]
struct RecentWorks {
    ids: [u32; 10],
    last: usize,
}

impl RecentWorks {
    fn push(&mut self, work: u32) {
        self.last = (self.last + 1) % self.ids.len();
        self.ids[self.last] = work;
    }

    fn matches(&self, last_only: bool, work: u32) -> bool {
        if last_only {
            self.ids[self.last] == work
        } else {
            self.ids.contains(&work)
        }
    }
}

impl CombatAiState {
    pub(super) fn reset(&mut self) {
        if self.started.is_some() || self.queued.is_some() || self.moving.is_some() {
            let pending_event = self.pending_event.take();
            *self = Self {
                pending_event,
                ..Self::default()
            };
        }
    }

    /// Counts a hit the NPC took, for `GetDamagedCount`.
    pub(super) fn record_damaged(&mut self, now: Instant) {
        self.damaged.record(now);
    }

    /// Whether a chained or triggered work waits to run regardless of range and cooldown.
    pub(super) fn has_queued(&self) -> bool {
        self.queued.is_some()
    }

    /// Follows the link of the work that just ended.
    pub(super) fn finish_work(&mut self, roll: f64) {
        if let Some(next) = self.after.take()
            && roll < f64::from(next.probability)
        {
            self.queued = Some(next.attack);
        }
    }
}

/// What the authored AI chose to do.
pub(super) enum Chosen {
    /// Use the general attack rules.
    Rules,
    /// Wait: no authored work applies now.
    Wait,
    Act(NpcAiAction),
}

impl SpawnedNpc {
    pub(super) fn combat_attack_range(&self) -> f32 {
        let fallback = self.template.behavior.attack_range.max(60.0);
        self.template
            .behavior
            .combat_ai
            .as_ref()
            .map_or(fallback, |profile| {
                profile
                    .attacks
                    .iter()
                    .filter(|work| work.probability > 0.0)
                    .filter_map(|work| match work.action {
                        NpcAiAction::Skill(id) => Some(scaled_range(
                            skill_range(&self.attack_skills, id, fallback),
                            work.distance_rate,
                        )),
                        NpcAiAction::Flee(_) => Some(fallback),
                        NpcAiAction::Move(_) | NpcAiAction::Event(_) | NpcAiAction::Social(_) => {
                            None
                        }
                    })
                    .reduce(f32::max)
                    .unwrap_or(fallback)
            })
    }

    pub(super) fn check_flee(&mut self) {
        if self.combat_ai.flee_checked || self.combat_ai.flee_remaining > 0.0 {
            return;
        }
        if let Some(flee) = self
            .template
            .behavior
            .combat_ai
            .as_ref()
            .and_then(|profile| profile.flee)
            && self.hp as f32 / self.max_hp as f32 <= flee.health_ratio
        {
            self.combat_ai.flee_checked = true;
            if self.wander_rng.unit() < f64::from(flee.probability) {
                self.combat_ai.flee_remaining = flee.distance;
            }
        }
    }

    /// Picks the next work: a queued link first, then a short-term trigger whose conditions
    /// hold, then the first tension work that is in range, ready and wins its roll. An absent
    /// profile uses the general attack rules.
    #[cfg(test)]
    pub(super) fn choose_work(&mut self, distance: f32, now: Instant) -> Chosen {
        let ahead = TargetView {
            char_id: 0,
            xyz: self.xyz,
            distance,
            angle: self.heading,
            class: None,
            health: 1.0,
        };
        self.choose_work_for(ahead, &[], now)
    }

    pub(super) fn choose_work_for(
        &mut self,
        target: TargetView,
        candidates: &[TargetView],
        now: Instant,
    ) -> Chosen {
        self.combat_ai.aimed = None;
        let distance = target.distance;
        let behavior = &self.template.behavior;
        if !behavior.attack_priority.is_empty()
            || !behavior.attack_phases.is_empty()
            || behavior
                .combat_ai
                .as_ref()
                .is_none_or(|profile| profile.attacks.is_empty())
        {
            return Chosen::Rules;
        }
        if self.combat_ai.queued.is_none() {
            self.fire_trigger(target, candidates, now);
        }
        let enraged = self.is_enraged(now);
        let behavior = &self.template.behavior;
        let Some(profile) = behavior.combat_ai.as_ref() else {
            return Chosen::Rules;
        };
        let elapsed = now.saturating_duration_since(self.combat_ai.started.unwrap_or(now));
        let health = self.hp as f32 / self.max_hp as f32;
        let fallback = behavior.attack_range.max(60.0);
        let roll = self.wander_rng.unit();
        let mut aimed = self.combat_ai.queued_target.take();
        let mut selected = self
            .combat_ai
            .queued
            .take()
            .and_then(|id| profile.attack(id));
        if selected.is_none() {
            aimed = None;
            selected = profile.attacks.iter().find(|work| {
                let action = work.action_for(enraged);
                let range = match action {
                    NpcAiAction::Skill(id) => skill_range(&self.attack_skills, id, fallback),
                    NpcAiAction::Flee(_) => fallback,
                    NpcAiAction::Move(_) | NpcAiAction::Event(_) | NpcAiAction::Social(_) => {
                        f32::INFINITY
                    }
                };
                work.probability > 0.0
                    && distance <= scaled_range(range, work.distance_rate)
                    && self
                        .combat_ai
                        .work_ready
                        .get(&work.id)
                        .is_none_or(|&ready| now >= ready)
                    && holds(
                        &work.conditions,
                        &Situation {
                            elapsed,
                            health,
                            origin: self.xyz,
                            heading: self.heading,
                            target,
                            candidates,
                            skills: &self.attack_skills,
                            fallback_range: fallback,
                            recent: &self.combat_ai.recent,
                            enraged,
                            damaged: &self.combat_ai.damaged,
                            now,
                            roll,
                        },
                    )
                    .is_some_and(|chosen| {
                        aimed = Some(chosen);
                        true
                    })
                    && self.wander_rng.unit() < f64::from(work.probability)
            });
        }
        self.combat_ai.aimed = aimed.filter(|chosen| chosen.char_id != target.char_id);
        let Some(work) = selected else {
            return Chosen::Wait;
        };
        let action = work.action_for(enraged);
        self.combat_ai.recent.push(work.id);
        self.combat_ai.work_ready.insert(
            work.id,
            now + Duration::from_millis(u64::from(work.cooldown_ms)),
        );
        self.combat_ai.after = work.next;
        match action {
            NpcAiAction::Move(point) => {
                self.combat_ai.moving = Some(self.move_destination(point));
            }
            NpcAiAction::Event(group) => {
                self.combat_ai.pending_event = Some(group);
                let roll = self.wander_rng.unit();
                self.combat_ai.finish_work(roll);
            }
            NpcAiAction::Social(_) => {
                let roll = self.wander_rng.unit();
                self.combat_ai.finish_work(roll);
            }
            NpcAiAction::Skill(_) | NpcAiAction::Flee(_) => {}
        }
        Chosen::Act(action)
    }

    /// Checks the short-term triggers and queues the work of the first that fires. Like the
    /// historical `ShorttermTarget`, this runs whenever the NPC is free to act, before the
    /// pause between ordinary attacks.
    pub(super) fn fire_trigger(
        &mut self,
        target: TargetView,
        candidates: &[TargetView],
        now: Instant,
    ) -> bool {
        let Some(profile) = self.template.behavior.combat_ai.as_ref() else {
            return false;
        };
        let elapsed = now.saturating_duration_since(self.combat_ai.started.unwrap_or(now));
        let health = self.hp as f32 / self.max_hp as f32;
        let fallback = self.template.behavior.attack_range.max(60.0);
        let enraged = self.is_enraged(now);
        let roll = self.wander_rng.unit();
        let mut aimed = None;
        let trigger = profile.triggers.iter().find(|trigger| {
            self.combat_ai
                .trigger_ready
                .get(&trigger.id)
                .is_none_or(|&ready| now >= ready)
                && holds(
                    &trigger.conditions,
                    &Situation {
                        elapsed,
                        health,
                        origin: self.xyz,
                        heading: self.heading,
                        target,
                        candidates,
                        skills: &self.attack_skills,
                        fallback_range: fallback,
                        recent: &self.combat_ai.recent,
                        enraged,
                        damaged: &self.combat_ai.damaged,
                        now,
                        roll,
                    },
                )
                .is_some_and(|chosen| {
                    aimed = Some(chosen);
                    true
                })
                && self.wander_rng.unit() < f64::from(trigger.probability)
        });
        let Some(trigger) = trigger else {
            return false;
        };
        self.combat_ai.trigger_ready.insert(
            trigger.id,
            now + Duration::from_millis(u64::from(trigger.cooldown_ms)),
        );
        self.combat_ai.queued = Some(trigger.attack);
        self.combat_ai.queued_target = aimed;
        true
    }

    /// The point a scripted move walks to: fixed, or (forward, left, up) from the NPC.
    fn move_destination(&self, point: NpcAiMove) -> [f32; 3] {
        if !point.relative {
            return [point.x, point.y, point.z];
        }
        let (sin, cos) = (f32::from(self.heading) * (PI / 32_768.0)).sin_cos();
        [
            self.xyz[0] + cos * point.x - sin * point.y,
            self.xyz[1] + sin * point.x + cos * point.y,
            self.xyz[2] + point.z,
        ]
    }
}

fn skill_range(skills: &[tera_datacenter::NpcAttackSkill], id: u32, fallback: f32) -> f32 {
    skills
        .iter()
        .find(|skill| skill.skill_id == id)
        .map(|skill| skill.attack_range)
        .filter(|&range| range > 0.0)
        .unwrap_or(fallback)
}

fn scaled_range(range: f32, rate: f32) -> f32 {
    if rate > 0.0 { range * rate } else { range }
}

/// What the AI conditions are checked against.
struct Situation<'a> {
    elapsed: Duration,
    health: f32,
    origin: [f32; 3],
    heading: i16,
    target: TargetView,
    /// The players of the hate list, highest aggro first, for target selectors.
    candidates: &'a [TargetView],
    skills: &'a [tera_datacenter::NpcAttackSkill],
    fallback_range: f32,
    recent: &'a RecentWorks,
    enraged: bool,
    damaged: &'a DamagedHits,
    now: Instant,
    /// A uniform roll in `0..1` for random target selectors.
    roll: f64,
}

/// Checks `conditions` in order and returns the player the work aims at when they all hold.
/// Like the historical AI, a target selector (`PcTargetByDirection`, `...Ex`) chooses a player
/// of the hate list, and the conditions after it look at that player.
fn holds(conditions: &[NpcAiCondition], at: &Situation<'_>) -> Option<TargetView> {
    let range = |skill_id: u32, rate: f32| {
        scaled_range(skill_range(at.skills, skill_id, at.fallback_range), rate)
    };
    let select = |direction: i32, spread: i32, near: f32, far: f32, mode: u8| {
        let accepted: Vec<_> = at
            .candidates
            .iter()
            .copied()
            .filter(|view| {
                let ground = super::dist_sq_2d(at.origin, view.xyz).sqrt();
                (near..=far).contains(&ground)
                    && in_sector(view.angle, at.heading, direction, spread)
            })
            .collect();
        pick(at.origin, mode, at.roll, &accepted)
    };
    let mut target = at.target;
    for condition in conditions {
        let distance = target.distance;
        let holds = match condition {
            NpcAiCondition::CombatTimeBelow(ms) => at.elapsed < Duration::from_millis(*ms),
            NpcAiCondition::CombatTimeAbove(ms) => at.elapsed > Duration::from_millis(*ms),
            NpcAiCondition::HealthBelow(ratio) => at.health < *ratio,
            NpcAiCondition::HealthAbove(ratio) => at.health > *ratio,
            NpcAiCondition::TargetDirAbove(degrees) => {
                target_dir(target.angle, at.heading) > *degrees
            }
            NpcAiCondition::TargetDirBelow(degrees) => {
                target_dir(target.angle, at.heading) < *degrees
            }
            NpcAiCondition::TargetInArea {
                direction,
                range: spread,
                min_distance,
                max_distance,
                pick: mode,
            } => match select(*direction, *spread, *min_distance, *max_distance, *mode) {
                Some(chosen) => {
                    target = chosen;
                    true
                }
                None => false,
            },
            NpcAiCondition::TargetInSector {
                direction,
                range: spread,
                skill_id,
                max_rate,
                pick: mode,
            } => match select(*direction, *spread, 0.0, range(*skill_id, *max_rate), *mode) {
                Some(chosen) => {
                    target = chosen;
                    true
                }
                None => false,
            },
            NpcAiCondition::InSkillRange(skill_id, rate) => distance <= range(*skill_id, *rate),
            NpcAiCondition::TargetClassIn(classes) => {
                target.class.is_some_and(|class| classes.contains(&class))
            }
            NpcAiCondition::PrevAttack {
                last_only,
                work,
                expected,
            } => at.recent.matches(*last_only, *work) == *expected,
            NpcAiCondition::TargetDistance { compare, value } => compare.test(
                f64::from(super::dist_sq_3d(at.origin, target.xyz).sqrt()),
                f64::from(*value),
            ),
            NpcAiCondition::TargetHealth { compare, value } => {
                compare.test(f64::from(target.health), f64::from(*value))
            }
            NpcAiCondition::InAnger(expected) => at.enraged == *expected,
            NpcAiCondition::DamagedCount {
                seconds,
                compare,
                value,
            } => compare.test(
                f64::from(at.damaged.within(*seconds, at.now)),
                f64::from(*value),
            ),
        };
        if !holds {
            return None;
        }
    }
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEG: i32 = 65_536 / 360;

    #[test]
    fn target_dir_is_an_unwrapped_heading_difference_truncated_toward_zero() {
        assert_eq!(target_dir(0, 0), 0);
        // 59.99 degrees to the left reads 59, to the right -59.
        assert_eq!(target_dir((60 * DEG - 1) as i16, 0), 59);
        assert_eq!(target_dir((-60 * DEG + 1) as i16, 0), -59);
        // Facing +170 degrees with the target at -170 degrees: about -340, not +20.
        let heading = (170 * DEG) as i16;
        assert_eq!(target_dir((-170 * DEG) as i16, heading), -339);
    }

    #[test]
    fn sector_is_centered_on_heading_plus_direction_and_wraps_the_seam() {
        // `PcTargetByDirectionEx(270, 120, ...)`: 210..=330 degrees to the left, i.e. the right.
        assert!(in_sector((-90 * DEG) as i16, 0, 270, 120));
        assert!(!in_sector((90 * DEG) as i16, 0, 270, 120));
        // Centered on 10 degrees, the sector reaches back across 0 to -50.
        assert!(in_sector((-40 * DEG) as i16, 0, 10, 120));
        assert!(!in_sector((-80 * DEG) as i16, 0, 10, 120));
        // Heading near the seam: the center wraps to 16 bits.
        let heading = (175 * DEG) as i16;
        assert!(in_sector((-175 * DEG) as i16, heading, 10, 60));
    }

    #[test]
    fn selectors_pick_nearest_farthest_or_smallest_world_direction() {
        let at = |char_id, xyz: [f32; 3]| TargetView::new([0.0; 3], xyz, 0.0, None).of(char_id);
        let views = [
            at(1, [300.0, 0.0, 0.0]),
            at(2, [100.0, 100.0, 0.0]),
            at(3, [0.0, -500.0, 0.0]),
        ];
        assert_eq!(pick([0.0; 3], 0, 0.0, &views).unwrap().char_id, 2);
        assert_eq!(pick([0.0; 3], 1, 0.0, &views).unwrap().char_id, 3);
        assert_eq!(
            pick([0.0; 3], 2, 0.0, &views).unwrap().char_id,
            1,
            "angle 0 is smallest"
        );
        assert!(pick([0.0; 3], 0, 0.0, &[]).is_none());
        // `PcTargetByAreaRandom`: the roll indexes the accepted players.
        let random = |roll| pick([0.0; 3], PICK_RANDOM, roll, &views).unwrap().char_id;
        assert_eq!((random(0.0), random(0.5), random(0.999)), (1, 2, 3));
        assert!(pick([0.0; 3], PICK_RANDOM, 0.5, &[]).is_none());
    }

    #[test]
    fn numeric_queries_compare_distance_target_health_anger_and_recent_hits() {
        use tera_datacenter::Compare;
        let now = Instant::now();
        let mut damaged = DamagedHits::default();
        for ago in [70, 8, 2, 1] {
            damaged.record(now - Duration::from_secs(ago));
        }
        damaged.record(now);
        // The 70 s old hit left the 64 s ring when the later ones arrived.
        assert_eq!(damaged.within(64, now), 4);
        assert_eq!(damaged.within(3, now), 3);
        let recent = RecentWorks::default();
        let target = TargetView::new([0.0; 3], [300.0, 0.0, 400.0], 300.0, None)
            .of(7)
            .with_health(30, 100);
        let at = Situation {
            elapsed: Duration::ZERO,
            health: 1.0,
            origin: [0.0; 3],
            heading: 0,
            target,
            candidates: &[],
            skills: &[],
            fallback_range: 60.0,
            recent: &recent,
            enraged: true,
            damaged: &damaged,
            now,
            roll: 0.0,
        };
        let check = |condition| holds(&[condition], &at).is_some();
        // 3D distance: 500 although the ground distance is 300.
        assert!(check(NpcAiCondition::TargetDistance {
            compare: Compare::Greater,
            value: 450.0
        }));
        assert!(check(NpcAiCondition::TargetHealth {
            compare: Compare::Less,
            value: 0.5
        }));
        assert!(!check(NpcAiCondition::InAnger(false)));
        assert!(check(NpcAiCondition::DamagedCount {
            seconds: 3,
            compare: Compare::Equal,
            value: 3
        }));
        assert!(!check(NpcAiCondition::DamagedCount {
            seconds: 10,
            compare: Compare::Less,
            value: 2
        }));
    }

    #[test]
    fn recent_works_hold_the_last_ten_and_start_in_slot_one() {
        let mut recent = RecentWorks::default();
        assert!(recent.matches(true, 0), "slot zero starts empty");
        for work in 1..=11 {
            recent.push(work);
        }
        assert!(recent.matches(true, 11));
        assert!(!recent.matches(true, 10));
        assert!(recent.matches(false, 2));
        assert!(
            !recent.matches(false, 1),
            "the eleventh push overwrote the first"
        );
    }

    #[test]
    fn target_view_uses_the_historical_angle_conversion() {
        let view = TargetView::new([0.0; 3], [0.0, 100.0, 0.0], 100.0, None);
        assert_eq!(
            view.angle,
            (std::f32::consts::FRAC_PI_2 * UNITS_PER_RADIAN) as i16
        );
        let behind = TargetView::new([0.0; 3], [-100.0, 0.0, 0.0], 100.0, None);
        assert_eq!(behind.angle, (PI * UNITS_PER_RADIAN) as i32 as i16);
    }
}
