// SPDX-License-Identifier: AGPL-3.0-only
//! The MP that the targetings of a running skill cost (`Targeting/Cost`), besides what the skill
//! cost when it began. Each is paid when its targeting works, repeats included; whoever cannot
//! pay stops there. Glyphs and abnormalities change only the first cost.
//!
//! A lock-on skill pays for the targets it picked when it goes over into its shot: once, however
//! many they are, and nothing without any.
//!
//! A charge pays each stage as it begins. Without the MP for one the charge goes on, but gets no
//! further. In its last stage it is overcharged: each step costs HP or MP and makes the shot
//! stronger, and is skipped by who cannot pay it.

use super::*;
use tera_datacenter::{PlayerSkill, TargetingCost};

/// `S_ACTION_END` type of a skill whose next targeting cannot be paid.
const UNPAID: u32 = 13;

/// A cost of a running skill waiting for its targeting.
pub(super) struct PendingCost {
    pub(super) due_at: tokio::time::Instant,
    action_id: u32,
    mp: i32,
    /// Pause until it is due again, and when it no longer is.
    again: Option<(Duration, Option<tokio::time::Instant>)>,
    kind: Kind,
}

/// What a cost is for.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Targeting,
    /// A stage of a charge.
    Stage,
    /// A step of overcharging, which costs this HP too.
    Step(i64),
}

/// Puts the stages of a charge that starts at `now` on their time, `free` ones without a cost.
pub(super) fn schedule_stages(
    visit: &mut Visit,
    skill: &PlayerSkill,
    action_id: u32,
    now: tokio::time::Instant,
    speed: f32,
    (free, hp_scale): (bool, f64),
) {
    visit.combat.paid_stages = 0;
    visit.combat.overcharge_steps = 0;
    let mut begins = 0;
    for stage in &skill.charge_stages {
        visit.combat.pending_costs.push(PendingCost {
            due_at: now + Duration::from_millis(scale_ms(begins, speed).max(0) as u64),
            action_id,
            mp: if free { 0 } else { stage.mp },
            again: None,
            kind: Kind::Stage,
        });
        begins += stage.duration_ms;
    }
    let last = skill.charge_stages.last().map_or(0, |it| it.duration_ms);
    let Some(over) = skill.overcharge else {
        return;
    };
    let hp = if over.hp_share > 0.0 {
        visit.vitals().max_hp as f64 * f64::from(over.hp_share)
    } else {
        f64::from(over.hp)
    };
    for step in 1..=over.steps as i32 {
        let due = begins - last + step * over.interval_ms;
        visit.combat.pending_costs.push(PendingCost {
            due_at: now + Duration::from_millis(scale_ms(due, speed).max(0) as u64),
            action_id,
            mp: if free { 0 } else { over.mp },
            again: None,
            kind: Kind::Step((hp * hp_scale) as i64),
        });
    }
}

/// Begins the stages due by `now` and takes the steps of overcharging. The first stage that
/// cannot be paid ends the row, and what would follow it does not work.
fn begin_stages(visit: &mut Visit, now: tokio::time::Instant) -> io::Result<Vec<Vec<u8>>> {
    let running = visit
        .combat
        .active_skill
        .as_ref()
        .map(|active| active.action_id);
    let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut visit.combat.pending_costs)
        .into_iter()
        .partition(|pending| pending.kind != Kind::Targeting && pending.due_at <= now);
    visit.combat.pending_costs = waiting;
    let mut frames = Vec::new();
    for stage in due
        .into_iter()
        .filter(|stage| running == Some(stage.action_id))
    {
        let hp = match stage.kind {
            Kind::Step(hp) => hp,
            _ => 0,
        };
        let mut short = false;
        let paid = if stage.mp == 0 && hp == 0 {
            None
        } else {
            visit.change_vitals(|vitals| {
                short = stage.mp > vitals.mp || hp >= vitals.hp;
                if !short {
                    vitals.mp -= stage.mp;
                    vitals.hp -= hp;
                }
            })?
        };
        if let Kind::Step(_) = stage.kind {
            visit.combat.overcharge_steps += u32::from(!short);
            frames.extend(paid.into_iter().flatten());
            continue;
        }
        if short {
            visit
                .combat
                .pending_costs
                .retain(|pending| pending.kind == Kind::Targeting);
            visit
                .combat
                .pending_support
                .retain(|pending| pending.due_at <= stage.due_at);
            break;
        }
        visit.combat.paid_stages += 1;
        frames.extend(paid.into_iter().flatten());
    }
    Ok(frames)
}

/// Puts the costs of a skill that starts at `now` on their time.
pub(super) fn schedule(
    visit: &mut Visit,
    skill: &PlayerSkill,
    action_id: u32,
    now: tokio::time::Instant,
    speed: f32,
) {
    let scaled = |ms: i32| Duration::from_millis(scale_ms(ms, speed).max(0) as u64);
    let pending = |cost: &TargetingCost| PendingCost {
        due_at: now + scaled(cost.delay_ms),
        action_id,
        mp: cost.mp,
        again: (cost.interval_ms > 0).then(|| {
            let until = (cost.until_ms > 0).then(|| now + scaled(cost.until_ms));
            (
                scaled(cost.interval_ms).max(Duration::from_millis(1)),
                until,
            )
        }),
        kind: Kind::Targeting,
    };
    visit
        .combat
        .pending_costs
        .extend(skill.targeting_costs.iter().map(pending));
}

/// Whether the shot that is asked for now fires at targets the running lock-on skill picked and
/// the caster cannot pay for them.
pub(super) fn cannot_pay_locks(visit: &Visit) -> bool {
    owed_for_locks(visit) > visit.vitals().mp
}

/// Pays for the picked targets of the running lock-on skill.
pub(super) fn pay_locks(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let owed = owed_for_locks(visit);
    visit.combat.lock_mp = 0;
    if owed == 0 {
        return Ok(Vec::new());
    }
    let paid = visit.change_vitals(|vitals| vitals.mp = (vitals.mp - owed).max(0))?;
    Ok(paid.into_iter().flatten().collect())
}

fn owed_for_locks(visit: &Visit) -> i32 {
    let combat = &visit.combat;
    // Locks without an action wait for the cast that fires at them.
    let fired = combat.fired_locks.action_id == 0 && !combat.fired_locks.targets.is_empty();
    if fired || !combat.locked_targets.is_empty() {
        combat.lock_mp
    } else {
        0
    }
}

/// Ends the action whose next cost cannot be paid.
pub(super) fn stop_unpaid(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    visit.combat.pending_costs.clear();
    visit.combat.lock_mp = 0;
    stop_action(visit, UNPAID)
}

/// Takes the costs due by `now`. Those of an action that is over are forgotten.
pub(super) fn tick(visit: &mut Visit, now: tokio::time::Instant) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if visit
        .combat
        .pending_costs
        .iter()
        .all(|pending| pending.due_at > now)
    {
        return Ok(frames);
    }
    frames.extend(begin_stages(visit, now)?);
    let running = visit
        .combat
        .active_skill
        .as_ref()
        .map(|active| active.action_id);
    let mut owed = 0;
    visit.combat.pending_costs.retain_mut(|pending| {
        if running != Some(pending.action_id) {
            return false;
        }
        while pending.due_at <= now {
            owed += pending.mp;
            let Some((pause, until)) = pending.again else {
                return false;
            };
            pending.due_at += pause;
            if until.is_some_and(|until| pending.due_at > until) {
                return false;
            }
        }
        true
    });
    if owed == 0 {
        return Ok(frames);
    }
    let mut short = false;
    let paid = visit.change_vitals(|vitals| {
        short = owed > vitals.mp;
        if !short {
            vitals.mp -= owed;
        }
    })?;
    if short {
        return stop_unpaid(visit);
    }
    frames.extend(paid.into_iter().flatten());
    Ok(frames)
}
