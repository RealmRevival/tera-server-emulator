// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    timing: Option<&crate::timing::Trace>,
) -> io::Result<Vec<Vec<u8>>> {
    let now = tokio::time::Instant::now();
    let mut frames = Vec::new();

    if let Some(due) = visit.combat.stamina_due
        && due <= now
    {
        let pool = visit.class_resource();
        let (previous, max) = visit.stamina();
        let per_tick = pool.map_or(0, |pool| pool.recovery_per_tick());
        // A recent spend holds regeneration back; the pool ticks again once the delay ends.
        let held_until = visit
            .combat
            .stamina_recovers_at
            .filter(|&until| until > now);
        let current = if held_until.is_some() || visit.combat.no_stamina_recovery {
            previous
        } else if visit.vitals().hp > 0 {
            (previous + per_tick).min(max)
        } else {
            previous
        };
        visit.combat.stamina = Some(current);
        visit.combat.stamina_due = pool.filter(|_| current < max && per_tick > 0).map(|pool| {
            let next = now + Duration::from_millis(pool.tick_ms.max(1));
            held_until.map_or(next, |until| until.max(next))
        });
        if current != previous {
            frames.push(stamina_frame(current, max)?);
        }
    }
    frames.extend(target_bars::tick(&npcs, visit, now)?);
    if visit
        .combat
        .pending_self_buffs
        .iter()
        .any(|&(_, _, due)| due <= now)
    {
        let (due, pending): (Vec<_>, Vec<_>) = visit
            .combat
            .pending_self_buffs
            .drain(..)
            .partition(|&(_, _, due)| due <= now);
        visit.combat.pending_self_buffs = pending;
        for (action_id, abnormality, _) in due {
            // A cancelled action does not reach its targeting time.
            if visit.vitals().hp > 0
                && visit
                    .combat
                    .active_skill
                    .as_ref()
                    .is_some_and(|action| action.action_id == action_id)
                && let Some(duration) = catalog.abnormality_duration(abnormality)
            {
                frames.extend(visit.apply_abnormality(abnormality, duration)?);
            }
        }
    }

    if visit
        .combat
        .pending_summons
        .iter()
        .any(|&(_, _, due)| due <= now)
    {
        let (due, pending): (Vec<_>, Vec<_>) = visit
            .combat
            .pending_summons
            .drain(..)
            .partition(|&(_, _, due)| due <= now);
        visit.combat.pending_summons = pending;
        for (action_id, skill_id, _) in due {
            // A cancelled action does not reach its summoning time.
            if visit
                .combat
                .active_skill
                .as_ref()
                .is_some_and(|action| action.action_id == action_id)
            {
                frames.extend(summon_for_skill(&catalog, &npcs, visit, skill_id)?);
            }
        }
    }

    if !visit.combat.flights.is_empty() {
        let active = visit
            .combat
            .active_skill
            .as_ref()
            .filter(|_| visit.vitals().hp > 0)
            .map(|action| action.action_id);
        for frame in visit.combat.advance_flights(now, active) {
            visit.broadcast_space_except(&frame);
            frames.push(frame);
        }
    }

    // 1. Resolve any delayed skill impacts whose windup time has elapsed.
    if visit.combat.pending_hits.iter().any(|h| h.due_at <= now) {
        let mut remaining = Vec::new();
        let mut due = Vec::new();
        for hit in visit.combat.pending_hits.drain(..) {
            if hit.due_at <= now {
                due.push(hit);
            } else {
                remaining.push(hit);
            }
        }
        visit.combat.pending_hits = remaining;
        let active_id = visit.combat.active_skill.as_ref().map(|a| a.action_id);
        for hit in due {
            if visit.vitals().hp <= 0
                || (!hit.reach.explicit_only && active_id != Some(hit.action_id))
            {
                continue;
            }
            let (_, location) = visit.location();
            let xyz = hit.origin.unwrap_or(location);
            let heading = visit.heading();
            frames.extend(
                resolve_skill_hits(
                    db.clone(),
                    catalog.clone(),
                    npcs.clone(),
                    visit,
                    Strike {
                        action_id: Some(hit.action_id),
                        skill_id: hit.skill_id,
                        xyz,
                        heading,
                        reach: hit.reach,
                        spec: hit.spec,
                        target: hit.target,
                    },
                    timing.map(|trace| (trace, hit.due_at.into_std(), std::time::Instant::now())),
                )
                .await?,
            );
        }
    }

    // A held block spends stamina at each authored interval and breaks when the pool cannot
    // pay the next charge.
    let mut out_of_stamina = false;
    if let Some(active) = visit.combat.active_skill.as_ref()
        && let Some((drain, due)) = active.stamina_drain
        && due <= now
    {
        let recovery_delay_ms = active.stamina_recovery_delay_ms;
        let pool = visit.class_resource();
        let (current, max) = visit.stamina();
        if max > 0 && current >= drain.amount {
            frames.push(
                visit
                    .combat
                    .spend_stamina(pool, drain.amount, recovery_delay_ms)?,
            );
            if let Some(active) = visit.combat.active_skill.as_mut() {
                active.stamina_drain = Some((
                    drain,
                    due + Duration::from_millis(u64::from(drain.interval_ms.max(1))),
                ));
            }
        } else {
            out_of_stamina = true;
        }
    }

    if let Some(active) = visit.combat.active_skill.as_mut()
        && (now >= active.next_stage_at || out_of_stamina)
    {
        let next_index = (active.stage as usize) + 1;
        if next_index < active.stage_durations_ms.len() && !active.pressed && !out_of_stamina {
            active.stage = next_index as u32;
            let delay = stage_delay_ms(&active.stage_durations_ms, next_index);
            active.next_stage_at = now + Duration::from_millis(delay);
            let anim_seq = to_wire_anim_seq(&active.stage_anim_seqs, next_index);
            let skill_id = active.skill_id;
            let stage = active.stage;
            let action_id = active.action_id;
            let moving = active.moving;
            let dest = active.dest;
            let target = active.target;
            let speed = active.speed;
            let (_, [x, y, z]) = visit.location();
            let stage_pkt = S_ACTION_STAGE {
                AnimSeq: anim_seq,
                GameId: visit.game_id(),
                X: x,
                Y: y,
                Z: z,
                Heading: visit.heading(),
                TemplateId: visit.template_id(),
                SkillId: skill_id,
                Stage: stage,
                Speed: speed,
                ProjectileSpeed: 1.0,
                ActionId: action_id,
                EffectScale: 1.0,
                Moving: moving,
                DestX: dest[0],
                DestY: dest[1],
                DestZ: dest[2],
                Target: target,
            }
            .encode()?;
            visit.broadcast_space_except(&stage_pkt);
            frames.push(stage_pkt);
        } else {
            let finished = visit.combat.active_skill.take().unwrap();
            visit.set_block_stance(None);
            let (_, current_xyz) = visit.location();
            if finished.moves_caster && dist_sq(finished.origin, current_xyz) < 25.0 {
                let dest_dist_sq = dist_sq(finished.origin, finished.dest);
                if (100.0..=800.0 * 800.0).contains(&dest_dist_sq) && is_valid_coord(finished.dest)
                {
                    visit.set_action_position(finished.dest, visit.heading());
                } else if (10.0..=800.0).contains(&finished.root_motion_distance.abs()) {
                    let rad = f32::from(visit.heading()) * (std::f32::consts::PI / 32768.0);
                    let end_xyz = [
                        current_xyz[0] + rad.cos() * finished.root_motion_distance,
                        current_xyz[1] + rad.sin() * finished.root_motion_distance,
                        current_xyz[2],
                    ];
                    visit.set_action_position(end_xyz, visit.heading());
                }
            }
            let (_, [x, y, z]) = visit.location();
            let end = S_ACTION_END {
                GameId: visit.game_id(),
                X: x,
                Y: y,
                Z: z,
                Heading: visit.heading(),
                TemplateId: visit.template_id(),
                SkillId: finished.skill_id,
                Type: 0,
                ActionId: finished.action_id,
            }
            .encode()?;
            visit.broadcast_space_except(&end);
            frames.push(end);
            // A dash that reached its target strikes with `Dash@dashRedirectSkill`.
            if let Some((follow_up, target)) = finished.follow_up
                && visit.vitals().hp > 0
            {
                let (_, xyz) = visit.location();
                let heading = visit.heading();
                frames.extend(
                    play_skill(
                        db.clone(),
                        catalog.clone(),
                        npcs.clone(),
                        visit,
                        SkillCast {
                            skill_id: encode_action_skill_id(follow_up),
                            xyz,
                            heading,
                            moving: false,
                            dest: xyz,
                            target,
                            held_input: false,
                            targets: Vec::new(),
                        },
                    )
                    .await?,
                );
            }
        }
    }
    frames.extend(update_stance(&npcs, visit)?);
    Ok(frames)
}

/// User combat status update. In peace, PvE damage dealt or taken within
/// `timeoutOnPve` starts the stance. In combat, once the stance has rested for the grace
/// period, it ends when no living enemy holds aggro on the player, or when one does but no PvE
/// damage was dealt or taken for `timeoutOnPve`; ending forgets the damage times.
pub fn update_stance(npcs: &WorldNpcs, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let now = tokio::time::Instant::now();
    let timeout = combat_timeout_pve();
    visit.share_pve_damage();
    let damaged_at = visit
        .take_pve_damaged_at(false)
        .map(tokio::time::Instant::from_std);
    let recent = visit
        .combat
        .pve_dealt_at
        .max(damaged_at)
        .is_some_and(|at| now < at + timeout);
    if !visit.combat.in_combat {
        if !recent || visit.vitals().hp <= 0 {
            return Ok(Vec::new());
        }
        visit.combat.last_combat_at = Some(now);
        return set_stance(visit, true);
    }
    let rested = visit.combat.active_skill.is_none()
        && visit
            .combat
            .last_combat_at
            .is_some_and(|t| now >= t + COMBAT_PEACE_GRACE);
    if !rested {
        return Ok(Vec::new());
    }
    if recent && npcs.lock().has_aggro_on(visit.character().Id) {
        visit.combat.last_combat_at = Some(now);
        return Ok(Vec::new());
    }
    visit.combat.last_combat_at = None;
    visit.combat.pve_dealt_at = None;
    visit.take_pve_damaged_at(true);
    set_stance(visit, false)
}

/// Sends the stance change (`S_USER_STATUS`) and the run speed when its bonus changes.
fn set_stance(visit: &mut Visit, combat: bool) -> io::Result<Vec<Vec<u8>>> {
    let speed_before = visit.run_speed_bonus();
    visit.combat.in_combat = combat;
    // Edge fades when the fight ends.
    let edge_lost = !combat && std::mem::take(&mut visit.combat.edge) > 0;
    let stance = S_USER_STATUS {
        GameId: visit.game_id(),
        Status: u32::from(combat),
        BySkill: false,
    }
    .encode()?;
    visit.broadcast_space_except(&stance);
    let mut frames = vec![stance];
    if edge_lost || visit.run_speed_bonus() != speed_before {
        frames.push(visit.build_stat_update().encode()?);
    }
    Ok(frames)
}

/// Summons the NPC `skill_id` calls for the caster (`combat/skills/player_summons.tsv`) and
/// starts the caster's summon abnormality.
pub(super) fn summon_for_skill(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    skill_id: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(spec) = tera_assets::player_summon(visit.template_id(), skill_id) else {
        return Ok(Vec::new());
    };
    let vitals = visit.vitals();
    if vitals.hp <= 0 {
        return Ok(Vec::new());
    }
    let (_, anchor) = visit.location();
    let request = crate::npcs::SummonRequest {
        owner: visit.character().Id,
        owner_max_hp: vitals.max_hp,
        anchor,
        heading: visit.heading(),
        spec,
    };
    let space = visit.world_space();
    let spawned = {
        let mut registry = npcs.lock();
        let mut online = visit.online().lock();
        registry.spawn_player_summon(
            &mut online,
            catalog,
            space,
            request,
            std::time::Instant::now(),
        )
    };
    if spawned.is_none() || spec.owner_abnormality_id == 0 {
        return Ok(Vec::new());
    }
    match catalog.abnormality_duration(spec.owner_abnormality_id) {
        Some(_) => visit.apply_abnormality(spec.owner_abnormality_id, u64::from(spec.lifetime_ms)),
        None => Ok(Vec::new()),
    }
}
