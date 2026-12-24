// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

/// Recovers or decays the class resource, and holds the abnormality of a full pool.
fn tick_stamina(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    now: tokio::time::Instant,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    let Some(pool) = visit.class_resource() else {
        visit.combat.stamina_due = None;
        visit.combat.stamina_changed = false;
        return Ok(frames);
    };
    if visit.combat.stamina_due.is_some_and(|due| due <= now) {
        let (previous, max) = visit.stamina();
        // A recent spend holds recovery back; the pool ticks again once the delay ends.
        let held_until = visit
            .combat
            .stamina_recovers_at
            .filter(|&until| until > now);
        let change =
            f64::from(pool.change_per_tick(held_until.is_some())) * visit.stamina_recovery_scale();
        let current = if visit.vitals().hp <= 0 {
            if pool.lost_on_death { 0 } else { previous }
        } else if visit.combat.no_stamina_recovery || (visit.combat.stamina_full && change < 0.0) {
            previous
        } else {
            previous
                .saturating_add(change.round_ties_even() as i32)
                .clamp(0, max)
        };
        visit.combat.stamina = Some(current);
        visit.combat.stamina_due = pool.ticks_at(current).then(|| {
            let next = now + Duration::from_millis(pool.interval_ms());
            held_until
                .filter(|_| pool.recovery_low == 0.0)
                .map_or(next, |until| until.max(next))
        });
        if current != previous {
            visit.combat.stamina_changed = true;
            frames.push(stamina_frame(current, max)?);
        }
    }
    if std::mem::take(&mut visit.combat.stamina_changed) {
        visit.publish_block_stamina();
        let (current, max) = visit.stamina();
        frames.extend(visit.resource_changed(f64::from(current) / f64::from(max.max(1)))?);
        if current == 0 {
            frames.extend(visit.cancel_abnormalities(tera_assets::CancelCondition::ResourceEmpty)?);
        }
        if pool.full_abnormality == 0 {
            return Ok(frames);
        }
        let full = current == max;
        let was_full = std::mem::replace(&mut visit.combat.stamina_was_full, full);
        if was_full && !full {
            frames.extend(visit.end_abnormalities(|id| id == pool.full_abnormality)?);
        } else if full
            && !was_full
            && visit.vitals().hp > 0
            && let Some(duration) = catalog.abnormality_duration(pool.full_abnormality)
        {
            frames.extend(visit.apply_abnormality(pool.full_abnormality, duration)?);
        }
    }
    Ok(frames)
}

pub async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    timing: Option<&crate::timing::Trace>,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.reaction_waits() {
        return Ok(Vec::new());
    }
    let now = tokio::time::Instant::now();
    let mut frames = Vec::new();

    if visit.combat.debts_changed {
        frames.extend(settle_debts(&catalog, visit)?);
    }
    frames.extend(reactions::tick(visit)?);
    // A targeting is paid before anything it does.
    frames.extend(costs::tick(visit, now)?);
    frames.extend(tick_stamina(&catalog, visit, now)?);
    frames.extend(visit.tick_runemarks(&npcs)?);
    frames.extend(target_bars::tick(&npcs, visit, now)?);
    // The old stance goes before the new one comes.
    frames.extend(support::tick(&catalog, &npcs, visit, now, true)?);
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
                && let Some(action) = visit
                    .combat
                    .active_skill
                    .as_ref()
                    .filter(|action| action.action_id == action_id)
            {
                let action_skill = skill_template(action.skill_id);
                let skill = catalog
                    .combat
                    .player_skill(visit.template_id(), action_skill);
                let categories = skill.map_or(&[][..], |skill| &skill.categories);
                let returns = skill.and_then(|skill| {
                    tera_assets::runemark_return(skill.template_id, skill.skill_id)
                });
                if returns.is_some_and(|it| it.full_only == abnormality) && !visit.holds_all_marks()
                {
                    continue;
                }
                frames.extend(visit.receive_from_skill(abnormality, categories)?);
                if returns.is_some_and(|it| it.comes_with == abnormality) {
                    frames.extend(visit.take_marks_back(categories, action_skill)?);
                }
                if let Some(skill) = skill {
                    support::glyphs_help_caster(visit, skill, action_id, &mut frames)?;
                }
            }
        }
    }

    let calls = visit.combat.pending_calls.iter();
    if calls.into_iter().any(|&(_, _, due)| due <= now) {
        let calls = std::mem::take(&mut visit.combat.pending_calls);
        let (due, pending): (Vec<_>, _) = calls.into_iter().partition(|&(_, _, due)| due <= now);
        visit.combat.pending_calls = pending;
        for (action_id, call, _) in due {
            let running = visit.combat.active_skill.as_ref();
            if visit.vitals().hp <= 0 || running.map(|it| it.action_id) != Some(action_id) {
                continue;
            }
            match call {
                Call::Forget(level) => {
                    let (id, space) = (visit.character().Id, visit.world_space());
                    // The order of locks everywhere: NPCs first, then players.
                    let mut registry = npcs.lock();
                    registry.end_hatred_of(&visit.online().lock(), space, id, level);
                }
                Call::Party => {
                    crate::teleports::call_party(visit);
                }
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

    frames.extend(motes::tick(&npcs, visit, now)?);

    if let Some((action_id, _, reading)) = visit.combat.reading.take_if(|(_, due, _)| *due <= now)
        && visit.vitals().hp > 0
        && visit
            .combat
            .active_skill
            .as_ref()
            .is_some_and(|action| action.action_id == action_id)
    {
        frames.extend(end_cast(visit)?);
        frames.extend(match reading.effect {
            ScrollEffect::Teleport(target) => {
                let scroll = (reading.item, reading.db_id);
                crate::handlers::travel::scrolls::arrive(
                    db.clone(),
                    &catalog,
                    visit,
                    scroll,
                    target,
                )
                .await?
            }
            ScrollEffect::Resurrection(skill) => {
                let scroll = (reading.item, reading.db_id);
                crate::handlers::resurrection::raise(db.clone(), &catalog, visit, scroll, skill)
                    .await?
            }
        });
        if !visit.entered() {
            return Ok(frames);
        }
    }

    if !visit.combat.launches.is_empty() {
        frames.extend(launch_due(&catalog, &npcs, visit, now)?);
    }
    for frame in visit.combat.advance_flights(now) {
        visit.broadcast_space_except(&frame);
        frames.push(frame);
    }

    frames.extend(visit.watch_weak_side(&npcs, now)?);
    if visit.combat.edge.run_out(now) {
        frames.push(visit.build_stat_update().encode()?);
    }

    // 1. Resolve any delayed skill impacts whose windup time has elapsed. Those they cause may be
    // due as well, and must strike before a late session ends the action.
    while visit.combat.pending_hits.iter().any(|h| h.due_at <= now) {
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
                || (hit.launched_at.is_none() && active_id != Some(hit.action_id))
            {
                continue;
            }
            if active_id == Some(hit.action_id) {
                follow(visit, hit.due_at);
            }
            let (_, location) = visit.location();
            let xyz = hit.origin.unwrap_or(location);
            let heading = hit.heading.unwrap_or(visit.heading());
            frames.extend(
                resolve_skill_hits(
                    db.clone(),
                    catalog.clone(),
                    npcs.clone(),
                    visit,
                    Strike {
                        action_id: Some(hit.action_id),
                        cast: None,
                        projectile: hit.projectile,
                        skill_id: hit.skill_id,
                        xyz,
                        heading,
                        reach: hit.reach,
                        spec: hit.spec,
                        target: hit.target,
                        at: hit.due_at,
                    },
                    timing.map(|trace| (trace, hit.due_at, tokio::time::Instant::now())),
                )
                .await?,
            );
        }
    }

    // A hook pulls after the strike that has caught its target.
    frames.extend(hooks::tick(&catalog, &npcs, visit, now)?);
    frames.extend(support::tick(&catalog, &npcs, visit, now, false)?);
    frames.extend(support::tick_flying(&catalog, &npcs, visit, now)?);
    frames.extend(placed::tick(&db, &catalog, &npcs, visit, now).await?);
    visit.combat.forget_spent_projectiles();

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
            let stage_move = active
                .stage_moves
                .get(next_index)
                .cloned()
                .unwrap_or_default();
            let skill_id = active.skill_id;
            let stage = active.stage;
            let action_id = active.action_id;
            let moving = active.moving;
            let dest = stage_move
                .dest
                .map_or(active.dest, |dest| active.motion.shifted(dest));
            let target = active.target;
            let speed = active.speed;
            follow(visit, now);
            let (_, [x, y, z]) = visit.location();
            let stage_pkt = S_ACTION_STAGE {
                AnimSeq: stage_move.sequences,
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
        } else if let Some(held) = overcharged(&catalog, visit) {
            frames.extend(
                handle_release_press_skill(db.clone(), catalog.clone(), npcs.clone(), visit, &held)
                    .await?,
            );
        } else {
            let end_at = visit.combat.active_skill.as_ref().unwrap().next_stage_at;
            follow(visit, end_at.min(now));
            let finished = visit.take_action().unwrap();
            visit.set_block_stance(None);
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
            frames.extend(visit.skill_ended(skill_template(finished.skill_id))?);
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
                            button: None,
                            skill_id: encode_action_skill_id(follow_up),
                            xyz,
                            heading,
                            moving: false,
                            dest: xyz,
                            target,
                            held_input: false,
                            targets: Vec::new(),
                            shot_at: None,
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
/// damage was dealt or taken for `timeoutOnPve`; ending forgets the damage times. Blows between
/// players start it too and keep it for a time of their own.
pub fn update_stance(npcs: &WorldNpcs, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    if visit.flying() {
        return Ok(Vec::new());
    }
    let now = tokio::time::Instant::now();
    let timeout = combat_timeout_pve();
    visit.share_pve_damage();
    let damaged_at = visit.take_pve_damaged_at(false);
    let recent = visit
        .combat
        .pve_dealt_at
        .max(damaged_at)
        .is_some_and(|at| now < at + timeout);
    let rivals = visit.fights_rivals(false);
    if !visit.combat.in_combat {
        if !(recent || rivals) || visit.vitals().hp <= 0 {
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
    if rivals || recent && npcs.lock().has_aggro_on(visit.character().Id) {
        visit.combat.last_combat_at = Some(now);
        return Ok(Vec::new());
    }
    visit.combat.last_combat_at = None;
    visit.combat.pve_dealt_at = None;
    visit.take_pve_damaged_at(true);
    set_stance(visit, false)
}

/// Ends the fight of a player who gets on a Pegasus, with the abnormalities that last as long as
/// it. The flight has a status of its own, so no stance is sent, only the run speed when it
/// changes.
pub(crate) fn leave_fight(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let speed_before = visit.run_speed_bonus();
    let edge_lost = visit.combat.edge.count(tokio::time::Instant::now()) > 0;
    visit.combat.edge.spend();
    let fought = std::mem::take(&mut visit.combat.in_combat);
    visit.combat.last_combat_at = None;
    visit.combat.pve_dealt_at = None;
    visit.take_pve_damaged_at(true);
    visit.fights_rivals(true);
    let mut frames = Vec::new();
    if edge_lost || visit.run_speed_bonus() != speed_before {
        frames.push(visit.build_stat_update().encode()?);
    }
    if fought {
        visit.publish_combat(false);
        frames.extend(visit.stance_changed(false)?);
    }
    Ok(frames)
}

/// Sends the stance change (`S_USER_STATUS`) and the run speed when its bonus changes.
fn set_stance(visit: &mut Visit, combat: bool) -> io::Result<Vec<Vec<u8>>> {
    let speed_before = visit.run_speed_bonus();
    visit.combat.in_combat = combat;
    visit.publish_combat(combat);
    let stance = S_USER_STATUS {
        GameId: visit.game_id(),
        Status: u32::from(combat),
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&stance);
    let mut frames = vec![stance];
    if combat {
        frames.extend(crate::handlers::travel::close(visit)?);
    }
    if visit.run_speed_bonus() != speed_before {
        frames.push(visit.build_stat_update().encode()?);
    }
    frames.extend(visit.stance_changed(combat)?);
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
    let gear = visit.combat_stats().gear;
    let categories = catalog
        .combat
        .player_skill(visit.template_id(), skill_id)
        .map_or(&[][..], |skill| &skill.categories);
    let bonus = catalog.passive_summon_bonus(&visit.active_passivity_ids(), categories);
    let request = crate::npcs::SummonRequest {
        owner: visit.character().Id,
        owner_max_hp: vitals.max_hp,
        sacrificed_hp: std::mem::take(&mut visit.combat.sacrificed_hp),
        owner_attack: gear.max_atk,
        owner_defence: gear.defense,
        anchor,
        heading: visit.heading(),
        spec,
        bonus,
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
            tokio::time::Instant::now(),
        )
    };
    if spawned.is_none() {
        return Ok(Vec::new());
    }
    // A beat of what it carries, if that ends at once. The server's summons carry nothing.
    let mut frames = Vec::new();
    let carried = bonus.abnormalities.into_iter().filter(|&id| id != 0);
    for pulse in carried.flat_map(|id| catalog.abnormality_pulses(id)) {
        let around = (anchor, pulse.radius);
        frames.extend(support::give_party(
            visit,
            pulse.abnormality_id,
            around,
            &[],
        )?);
    }
    if spec.owner_abnormality_id == 0 {
        return Ok(frames);
    }
    frames.extend(
        match catalog.abnormality_duration(spec.owner_abnormality_id) {
            Some(_) => visit.apply_abnormality(
                spec.owner_abnormality_id,
                crate::abnormality_rules::stretched(u64::from(spec.lifetime_ms), bonus.duration),
            )?,
            None => Vec::new(),
        },
    );
    Ok(frames)
}

/// The release of a charge that has lasted as long as it can: its shot goes off by itself.
fn overcharged(catalog: &RuntimeCatalog, visit: &Visit) -> Option<C_PRESS_SKILL> {
    let active = visit.combat.active_skill.as_ref()?;
    let skill = catalog
        .combat
        .player_skill(visit.template_id(), skill_template(active.skill_id))?;
    let (_, [x, y, z]) = visit.location();
    (active.pressed && skill.hit_on_release && visit.vitals().hp > 0).then(|| C_PRESS_SKILL {
        SkillId: active.skill_id,
        Press: false,
        X: x,
        Y: y,
        Z: z,
        Heading: visit.heading(),
    })
}
