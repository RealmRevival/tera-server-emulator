// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::HashMap,
    f32::consts::PI,
    time::{Duration, Instant},
};

use tera_datacenter::{NpcAiAction, NpcAiCondition, NpcAiMove, NpcAiNext};

use crate::damage::Roll;

use super::SpawnedNpc;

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
        self.choose_work_for(distance, 0.0, None, now)
    }

    pub(super) fn choose_work_for(
        &mut self,
        distance: f32,
        target_angle_deg: f32,
        target_class: Option<i32>,
        now: Instant,
    ) -> Chosen {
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
            self.fire_trigger_for(distance, target_angle_deg, target_class, now);
        }
        let enraged = self.is_enraged(now);
        let behavior = &self.template.behavior;
        let Some(profile) = behavior.combat_ai.as_ref() else {
            return Chosen::Rules;
        };
        let elapsed = now.saturating_duration_since(self.combat_ai.started.unwrap_or(now));
        let health = self.hp as f32 / self.max_hp as f32;
        let fallback = behavior.attack_range.max(60.0);
        let mut selected = self
            .combat_ai
            .queued
            .take()
            .and_then(|id| profile.attack(id));
        if selected.is_none() {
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
                        elapsed,
                        health,
                        distance,
                        target_angle_deg,
                        target_class,
                        &self.attack_skills,
                        fallback,
                    )
                    && self.wander_rng.unit() < f64::from(work.probability)
            });
        }
        let Some(work) = selected else {
            return Chosen::Wait;
        };
        let action = work.action_for(enraged);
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
    pub(super) fn fire_trigger(&mut self, distance: f32, now: Instant) -> bool {
        self.fire_trigger_for(distance, 0.0, None, now)
    }

    pub(super) fn fire_trigger_for(
        &mut self,
        distance: f32,
        target_angle_deg: f32,
        target_class: Option<i32>,
        now: Instant,
    ) -> bool {
        let Some(profile) = self.template.behavior.combat_ai.as_ref() else {
            return false;
        };
        let elapsed = now.saturating_duration_since(self.combat_ai.started.unwrap_or(now));
        let health = self.hp as f32 / self.max_hp as f32;
        let fallback = self.template.behavior.attack_range.max(60.0);
        let trigger = profile.triggers.iter().find(|trigger| {
            self.combat_ai
                .trigger_ready
                .get(&trigger.id)
                .is_none_or(|&ready| now >= ready)
                && holds(
                    &trigger.conditions,
                    elapsed,
                    health,
                    distance,
                    target_angle_deg,
                    target_class,
                    &self.attack_skills,
                    fallback,
                )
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

#[allow(clippy::too_many_arguments)]
fn holds(
    conditions: &[NpcAiCondition],
    elapsed: Duration,
    health: f32,
    distance: f32,
    target_angle_deg: f32,
    target_class: Option<i32>,
    skills: &[tera_datacenter::NpcAttackSkill],
    fallback_range: f32,
) -> bool {
    conditions.iter().all(|cond| match cond {
        NpcAiCondition::CombatTimeBelow(ms) => elapsed < Duration::from_millis(*ms),
        NpcAiCondition::CombatTimeAbove(ms) => elapsed > Duration::from_millis(*ms),
        NpcAiCondition::HealthBelow(ratio) => health < *ratio,
        NpcAiCondition::HealthAbove(ratio) => health > *ratio,
        NpcAiCondition::TargetWithin(radius) => distance <= *radius,
        NpcAiCondition::TargetAngleBetween(min, max) => {
            target_angle_deg >= *min && target_angle_deg <= *max
        }
        NpcAiCondition::InSkillRange(skill_id, rate) => {
            distance <= scaled_range(skill_range(skills, *skill_id, fallback_range), *rate)
        }
        NpcAiCondition::TargetClassIn(classes) => {
            target_class.is_some_and(|class| classes.contains(&class))
        }
    })
}
