// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use tera_datacenter::LAST_STAGE_HOLD_MS;

pub(in crate::game::combat) async fn handle_release_press_skill(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    req: &C_PRESS_SKILL,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(active) = visit.combat.active_skill.as_ref() else {
        return Ok(Vec::new());
    };
    let released = req.SkillId & SKILL_TEMPLATE_MASK;
    if !active.pressed
        || ((active.skill_id & SKILL_TEMPLATE_MASK) != released
            && (active.requested_skill_id & SKILL_TEMPLATE_MASK) != released)
    {
        return Ok(Vec::new());
    }
    follow(visit, tokio::time::Instant::now());
    let finished = visit.take_action().unwrap();
    visit.set_skill_hit_invincibility(None);
    visit.set_block_stance(None);
    let (_, current_xyz) = visit.location();
    let req_xyz = [req.X, req.Y, req.Z];
    if is_valid_coord(req_xyz) && dist_sq(req_xyz, current_xyz) <= 1500.0 * 1500.0 {
        visit.set_action_position(req_xyz, req.Heading);
    }
    visit.combat.last_combat_at = Some(tokio::time::Instant::now());
    let (_, xyz) = visit.location();
    let heading = visit.heading();
    let template_id = visit.template_id();
    let player_skill_id = skill_template(finished.skill_id);
    let skill_info = catalog
        .combat
        .player_skill(template_id, player_skill_id)
        .cloned();
    let mut frames = Vec::new();
    if let Some(info) = skill_info
        .as_ref()
        .filter(|s| s.hit_on_release && !s.is_non_damaging)
    {
        // A charge goes over into the shot of the stage it is in, or else of one before it.
        let held = tokio::time::Instant::now().saturating_duration_since(finished.started_at);
        // A faster charge has come farther in the same time. The client was told its speed.
        let held_ms = (held.as_millis() as f32 * finished.speed.max(0.0)) as u32;
        let max_tier = if info.charge_stages.is_empty() {
            (held_ms / 600).min(3)
        } else {
            visit.combat.paid_stages.saturating_sub(1)
        };
        let shot_of = |tier: u32| match info.charge_stages.get(tier as usize) {
            Some(stage) if stage.shot != 0 => stage.shot,
            _ => player_skill_id + 10 + tier,
        };
        let release_skill_id = (0..=max_tier)
            .rev()
            .map(shot_of)
            .find(|&id| catalog.combat.player_skill(template_id, id).is_some());
        if let Some(release_id) = release_skill_id {
            let full = info.max_charge_ms.saturating_sub(LAST_STAGE_HOLD_MS);
            visit.combat.charged = (held_ms as f32 / full.max(1) as f32).min(1.0);
            let cancel_charge = S_ACTION_END {
                GameId: visit.game_id(),
                X: xyz[0],
                Y: xyz[1],
                Z: xyz[2],
                Heading: heading,
                TemplateId: template_id,
                SkillId: finished.skill_id,
                Type: 4,
                ActionId: finished.action_id,
            }
            .encode()?;
            visit.broadcast_space_except(&cancel_charge);
            frames.push(cancel_charge);
            frames.extend(visit.skill_ended(player_skill_id)?);
            let passivities = visit.active_passivity_ids();
            let scale = catalog.passive_overcharge_scale(&passivities, &info.categories);
            let steps = f64::from(std::mem::take(&mut visit.combat.overcharge_steps));
            visit.combat.next_shot_gain =
                steps * scale * tera_assets::overcharge_gain(template_id, player_skill_id);
            frames.extend(
                play_skill(
                    db,
                    catalog,
                    npcs,
                    visit,
                    SkillCast {
                        button: None,
                        skill_id: encode_action_skill_id(release_id),
                        xyz,
                        heading,
                        moving: false,
                        dest: xyz,
                        target: 0,
                        held_input: false,
                        targets: Vec::new(),
                        shot_at: None,
                    },
                )
                .await?,
            );
            return Ok(frames);
        }
        let reached = visit.skill_reach(&info.categories);
        let range = reached.of(if info.attack_range > 0.0 {
            info.attack_range
        } else {
            240.0
        });
        let skill_factor = info
            .physical_factor
            .max(info.magical_factor)
            .clamp(0.5, 4.0);
        let mult = (if info.damage_multiplier > 0.0 {
            info.damage_multiplier
        } else {
            1.0
        }) * skill_factor;
        frames.extend(
            resolve_skill_hits(
                db.clone(),
                catalog.clone(),
                npcs.clone(),
                visit,
                Strike {
                    action_id: None,
                    cast: None,
                    projectile: None,
                    skill_id: finished.skill_id,
                    xyz,
                    heading,
                    reach: info
                        .impacts
                        .iter()
                        .filter(|impact| !impact.second_hit && !impact.areas.is_empty())
                        .max_by(|a, b| a.power.total_cmp(&b.power))
                        .map_or_else(
                            || Reach::area(range, info.attack_angle, 0),
                            |impact| Reach::authored(&impact.areas, reached),
                        ),
                    spec: HitSpec::new(
                        Some(info),
                        info.impacts
                            .iter()
                            .map(|impact| impact.power)
                            .fold(0.0, f64::max),
                        mult,
                        info.hit_delay_ms.max(0) as u32,
                    ),
                    target: 0,
                    at: tokio::time::Instant::now(),
                },
                None,
            )
            .await?,
        );
    }
    let end = S_ACTION_END {
        GameId: visit.game_id(),
        X: xyz[0],
        Y: xyz[1],
        Z: xyz[2],
        Heading: heading,
        TemplateId: template_id,
        SkillId: finished.skill_id,
        Type: 0,
        ActionId: finished.action_id,
    }
    .encode()?;
    visit.broadcast_space_except(&end);
    frames.push(end);
    frames.extend(visit.skill_ended(player_skill_id)?);
    Ok(frames)
}

impl Visit {
    /// Whether the character picks targets with a lock-on skill now, and for `shot` if one is
    /// named.
    pub(in crate::game::combat) fn locks_on_for(
        &self,
        catalog: &RuntimeCatalog,
        shot: Option<u32>,
    ) -> bool {
        let running = self.combat.active_skill.as_ref().and_then(|active| {
            catalog
                .combat
                .player_skill(self.template_id(), skill_template(active.skill_id))
        });
        running.is_some_and(|skill| {
            skill.locks_on && shot.is_none_or(|shot| skill.next_skill_id == shot)
        })
    }
}

/// Accepts a lock-on target the caster can see while its lock-on skill runs: a living enemy NPC,
/// or a player in the same space for supportive lock-ons. A target is locked once.
pub(in crate::game::combat) fn handle_lockon(
    catalog: &RuntimeCatalog,
    npcs: WorldNpcs,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let req = C_CAN_LOCKON_TARGET::decode(packet)?;
    let space = visit.world_space();
    let target = req.Target;
    let valid_npc = visit.visible_npcs.contains(&target)
        && npcs
            .lock()
            .npc_hp(space, target)
            .is_some_and(|(hp, _, enemy)| hp > 0 && enemy);
    let valid_player = target == visit.game_id() || visit.sees_player(target);
    let success = visit.locks_on_for(catalog, None)
        && visit.vitals().hp > 0
        && (valid_npc || valid_player)
        && !visit.combat.locked_targets.contains(&target)
        && visit.combat.locked_targets.len() < MAX_LOCKED_TARGETS;
    if success {
        visit.combat.locked_targets.push(target);
        // Notify a locked player who targets them.
        if valid_player && target != visit.game_id() {
            let frame = S_LOCKON_YOU {
                Source: visit.game_id(),
                SkillId: req.SkillId,
            }
            .encode()?;
            visit.send_to_player(target, frame);
        }
    }
    Ok(vec![
        S_CAN_LOCKON_TARGET {
            Target: target,
            Unk: req.Unk,
            SkillId: req.SkillId,
            Success: success,
        }
        .encode()?,
    ])
}

/// `C_CANCEL_SKILL` reason sent when the player moves during a skill.
const CANCEL_BY_MOVEMENT: u32 = 2;

pub(in crate::game::combat) fn handle_cancel_skill(
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    if packet.len() != 24 {
        return Ok(Vec::new());
    }
    let req = C_CANCEL_SKILL::decode(packet)?;
    if let Some(frames) = reactions::get_up(visit)? {
        return Ok(frames);
    }
    let Some(active) = visit.combat.active_skill.as_ref() else {
        return Ok(Vec::new());
    };
    if active.skill_id != req.SkillId && active.requested_skill_id != req.SkillId {
        return Ok(Vec::new());
    }
    // Movement (`Type` 2) cancels a skill only from its authored
    // `moveCancelStartTime`; skills without one keep playing.
    if req.Type == CANCEL_BY_MOVEMENT
        && active
            .move_cancel_at
            .is_none_or(|at| tokio::time::Instant::now() < at)
    {
        return Ok(Vec::new());
    }
    stop_action(visit, req.Type)
}

/// What glyphs give for an attack that the skill `blocking` has stopped. It may be over by now.
fn reward_block(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    blocking: u64,
) -> io::Result<Vec<Vec<u8>>> {
    let skill = skill_template(blocking);
    let skill = catalog.combat.player_skill(visit.template_id(), skill);
    let Some(skill) = skill.filter(|_| visit.vitals().hp > 0) else {
        return Ok(Vec::new());
    };
    let passivities = visit.active_passivity_ids();
    let mut frames = Vec::new();
    let share = catalog.passive_block_mp(&passivities, &skill.categories);
    if share > 0.0 {
        let restored = visit.change_vitals(|vitals| {
            let mp = (f64::from(vitals.max_mp) * share).round() as i32;
            vitals.mp = vitals
                .mp
                .saturating_add(mp)
                .min(vitals.max_mp.max(vitals.mp));
        })?;
        frames.extend(restored.unwrap_or_default());
    }
    let triggers = catalog.passive_block_abnormalities(&passivities, &skill.categories);
    if !triggers.is_empty() {
        visit.combat.next_hit_id = visit.combat.next_hit_id.wrapping_add(1);
        let mut roll =
            crate::damage::SplitMix((u64::from(visit.combat.next_hit_id) << 32) ^ visit.game_id());
        frames.extend(visit.fire_triggers(triggers, &skill.categories, &mut roll)?);
    }
    Ok(frames)
}

/// Books the stamina that blocked hits cost, and ends the block when one of them broke it.
pub fn settle_block(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let toll = visit.take_block_toll();
    let mut frames = Vec::new();
    if toll.stamina > 0 {
        frames.extend(visit.change_stamina(-toll.stamina)?);
    }
    for blocking in toll.blocked_by {
        frames.extend(reward_block(catalog, visit, blocking)?);
    }
    visit.publish_block_stamina();
    let Some(ended) = toll.ended else {
        return Ok(frames);
    };
    if visit
        .combat
        .active_skill
        .as_ref()
        .is_some_and(|active| active.action_id == ended.action_id)
    {
        frames.extend(stop_action(visit, ended.end_type)?);
    }
    if let Some(id) = ended.abnormality
        && visit.vitals().hp > 0
        && let Some(duration) = catalog.abnormality_duration(id)
    {
        frames.extend(visit.apply_abnormality(id, duration)?);
    }
    Ok(frames)
}

/// Ends the running action where the caster stands, with `S_ACTION_END` of `end_type`.
pub(in crate::game::combat) fn stop_action(
    visit: &mut Visit,
    end_type: u32,
) -> io::Result<Vec<Vec<u8>>> {
    follow(visit, tokio::time::Instant::now());
    let Some(active) = visit.take_action() else {
        return Ok(Vec::new());
    };
    visit.set_skill_hit_invincibility(None);
    visit.set_block_stance(None);
    visit
        .combat
        .cut_hits(active.action_id, tokio::time::Instant::now());
    let (_, [x, y, z]) = visit.location();
    let end = S_ACTION_END {
        GameId: visit.game_id(),
        X: x,
        Y: y,
        Z: z,
        Heading: visit.heading(),
        TemplateId: visit.template_id(),
        SkillId: active.skill_id,
        Type: end_type,
        ActionId: active.action_id,
    }
    .encode()?;
    visit.broadcast_space_except(&end);
    let mut frames = vec![end];
    frames.extend(visit.skill_ended(skill_template(active.skill_id))?);
    Ok(frames)
}

pub(in crate::game::combat) fn handle_action_location(
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 || packet.len() < 30 {
        return Ok(Vec::new());
    }
    let Some(active) = visit.combat.active_skill.as_ref() else {
        return Ok(Vec::new());
    };
    let expected = active.skill_id & SKILL_TEMPLATE_MASK;
    let active_stage = active.stage;
    let active_origin = active.origin;
    let offset =
        if (u64::read(packet, &mut Cursor::at(packet, 4))? & SKILL_TEMPLATE_MASK) == expected {
            4
        } else if packet.len() >= 38
            && (u64::read(packet, &mut Cursor::at(packet, 12))? & SKILL_TEMPLATE_MASK) == expected
        {
            12
        } else {
            return Ok(Vec::new());
        };
    let mut cursor = Cursor::at(packet, offset + 8);
    let stage = u32::read(packet, &mut cursor)?;
    if stage != active_stage {
        return Ok(Vec::new());
    }
    let x = f32::read(packet, &mut cursor)?;
    let y = f32::read(packet, &mut cursor)?;
    let z = f32::read(packet, &mut cursor)?;
    let heading = i16::read(packet, &mut cursor)?;
    let dx = x - active_origin[0];
    let dy = y - active_origin[1];
    let dz = z - active_origin[2];
    if !is_valid_coord([x, y, z]) || dx * dx + dy * dy + dz * dz > 800.0 * 800.0 {
        return Ok(Vec::new());
    }
    // A position with no floor in reach is not
    // taken; the reported height itself is kept.
    if !crate::game::terrain::floor_in_reach(visit.location().0, [x, y, z]) {
        return Ok(Vec::new());
    }
    visit.set_action_position([x, y, z], heading);
    if let Some(active) = visit.combat.active_skill.as_mut() {
        let stage_end_ms: i32 = active
            .stage_durations_ms
            .iter()
            .take(active_stage as usize + 1)
            .map(|&ms| ms.max(0))
            .sum();
        Arc::make_mut(&mut active.motion).report(stage_end_ms as f32, [x, y, z]);
        visit.publish_motion();
    }
    let update = S_USER_LOCATION_IN_ACTION {
        GameId: visit.game_id(),
        X: x,
        Y: y,
        Z: z,
        Heading: heading,
    }
    .encode()?;
    visit.broadcast_space_except(&update);
    Ok(Vec::new())
}
