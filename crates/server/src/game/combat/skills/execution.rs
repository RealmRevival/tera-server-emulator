// SPDX-License-Identifier: AGPL-3.0-only
//! Player skill execution: resource spending, cooldowns, block stance, root-motion projection,
//! `S_ACTION_STAGE` broadcast, and scheduled impact/projectile launches.

use super::*;

#[derive(Clone)]
struct CastImpact {
    delay_ms: i32,
    reach: Reach,
    spec: HitSpec,
}

struct StagePlan {
    stage_durations: Vec<i32>,
    motion: Motion,
    stage_moves: Vec<StageMove>,
}

pub(in crate::game::combat) fn scale_ms(ms: i32, speed: f32) -> i32 {
    (ms as f32 / speed).round() as i32
}

/// Resolves the starting position, facing, and destination for `cast` within the 1,500-unit
/// anti-desync bound around the server's last known position.
fn resolve_cast_origin(visit: &Visit, cast: &SkillCast) -> ([f32; 3], i16, [f32; 3]) {
    let (_, current_xyz) = visit.location();
    // Skills without a destination (a Sorcerer Backstep sends zeros) still carry the client's
    // position and facing; replaying them from the server's last known location moved the
    // caster back to it.
    if is_valid_coord(cast.xyz) && dist_sq(cast.xyz, current_xyz) <= 1500.0 * 1500.0 {
        let dest = if is_valid_coord(cast.dest) {
            cast.dest
        } else {
            cast.xyz
        };
        (cast.xyz, cast.heading, dest)
    } else {
        (current_xyz, visit.heading(), current_xyz)
    }
}

/// Cancels any currently playing player skill with `S_ACTION_END` (`Type = 4`).
fn cancel_previous_skill(
    visit: &mut Visit,
    template_id: u32,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    follow(visit, tokio::time::Instant::now());
    let Some(previous) = visit.take_action() else {
        return Ok(());
    };
    let (_, [px, py, pz]) = visit.location();
    let cancel_prev = S_ACTION_END {
        GameId: visit.game_id(),
        X: px,
        Y: py,
        Z: pz,
        Heading: visit.heading(),
        TemplateId: template_id,
        SkillId: previous.skill_id,
        Type: 4,
        ActionId: previous.action_id,
    }
    .encode()?;
    visit.broadcast_space_except(&cancel_prev);
    frames.push(cancel_prev);
    frames.extend(visit.skill_ended(skill_template(previous.skill_id))?);
    Ok(())
}

/// Switches the player into combat stance (`S_USER_STATUS = 1`) and refreshes run speed when
/// the combat speed bonus differs from the peace speed bonus.
fn enter_combat_stance(visit: &mut Visit, frames: &mut Vec<Vec<u8>>) -> io::Result<()> {
    let now = tokio::time::Instant::now();
    (visit.combat.last_combat_at, visit.combat.attacked_at) = (Some(now), Some(now));
    if visit.combat.in_combat {
        return Ok(());
    }
    let speed_before = visit.run_speed_bonus();
    visit.combat.in_combat = true;
    visit.publish_combat(true);
    let stance = S_USER_STATUS {
        GameId: visit.game_id(),
        Status: 1,
        BySkill: true,
    }
    .encode()?;
    visit.broadcast_space_except(&stance);
    frames.push(stance);
    frames.extend(crate::handlers::travel::close(visit)?);
    if visit.run_speed_bonus() != speed_before {
        frames.push(visit.build_stat_update().encode()?);
    }
    frames.extend(visit.stance_changed(true)?);
    Ok(())
}

/// Computes speed-scaled stage durations, root-motion distance, and destination for a skill cast.
/// The facts of one cast that its planning and effect steps share.
#[derive(Clone, Copy)]
struct Cast<'a> {
    template_id: u32,
    player_skill_id: u32,
    skill_info: Option<&'a tera_datacenter::PlayerSkill>,
    /// The attack speed multiplier of the skill's categories.
    speed: f32,
}

/// Where a cast starts and where it aims.
#[derive(Clone, Copy)]
pub(super) struct Aim {
    pub(super) xyz: [f32; 3],
    pub(super) heading: i16,
    pub(super) dest: [f32; 3],
}

fn build_stage_plan(
    npcs: &WorldNpcs,
    visit: &Visit,
    cast: Cast<'_>,
    aim: Aim,
    target: u64,
) -> StagePlan {
    let Cast {
        template_id,
        player_skill_id,
        skill_info,
        speed,
    } = cast;
    let Aim { xyz, heading, .. } = aim;
    let record_fallback = |reason| {
        visit.fallback_usage.record(Fallback::PlayerSkill {
            template_id,
            skill_id: player_skill_id,
            reason,
        });
    };
    match skill_info {
        None => record_fallback(PlayerReason::MissingDefinition),
        Some(info) if info.stage_durations_ms.is_empty() => {
            record_fallback(PlayerReason::MissingStageDurations)
        }
        _ => {}
    }
    let stage_durations = skill_info
        .filter(|s| !s.stage_durations_ms.is_empty())
        .map_or_else(
            || vec![700],
            |s| {
                s.stage_durations_ms
                    .iter()
                    .map(|&ms| scale_ms(ms, speed))
                    .collect()
            },
        );
    // A skill without clip data covers its distance evenly over its first stage.
    let plain = |skill: &tera_datacenter::PlayerSkill| {
        vec![vec![tera_datacenter::SkillAnimSeq {
            duration_ms: 1_000,
            xy_rate: 1.0,
            z_rate: 1.0,
            distance: skill.root_motion_distance.abs(),
            move_dir: if skill.root_motion_distance < 0.0 {
                i16::MIN
            } else {
                0
            },
            pace: None,
        }]]
    };
    let stages = match skill_info {
        Some(skill) if skill.stage_anim_seqs.is_empty() && skill.root_motion_distance != 0.0 => {
            plain(skill)
        }
        Some(skill) => skill.stage_anim_seqs.clone(),
        None => Vec::new(),
    };
    let space = visit.world_space();
    let stop_at = skill_info
        .filter(|skill| skill.stops_at_target && target != 0)
        .and_then(|_| npcs.lock().npc_body(space, target))
        .map(|(center, _, radius)| crate::game::hit_area::Body {
            center,
            radius,
            height: 0.0,
        });
    let start = motion::Start {
        xyz,
        heading,
        // Slows and rush buffs scale how far a moving stage carries the caster (type 28).
        rate: visit.stat_sheet().skill_move_rate() as f32,
        stop_at,
    };
    let zone = visit.location().0;
    let (motion, stage_moves) = Motion::plan(&stages, &stage_durations, &start, |from, to| {
        let clear =
            npcs.lock()
                .stop_at_obstacles(space, None, crate::game::npcs::PLAYER_BODY, from, to);
        crate::game::terrain::walk_reachable(zone, from, clear, false).end
    });
    StagePlan {
        stage_durations,
        motion,
        stage_moves,
    }
}

/// Ends the abnormalities that the start of a cast uses up or cancels.
fn end_abnormalities_by_cast(
    visit: &mut Visit,
    skill_info: Option<&tera_datacenter::PlayerSkill>,
    consumed: Option<u32>,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    if let Some(consumed) = consumed {
        frames.extend(visit.end_abnormalities(|active| active == consumed)?);
    }
    if let Some(skill) = skill_info {
        frames.extend(visit.cancel_abnormalities_by_skill(
            tera_assets::CancelCondition::SkillStarted,
            &skill.categories,
        )?);
        frames.extend(visit.spend_elements(skill.skill_id)?);
    }
    Ok(())
}

/// Applies immediate abnormalities and schedules delayed self buffs, connection effects, and
/// passivity triggers for a newly started skill cast.
fn apply_cast_abnormalities(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    cast: Cast<'_>,
    action_id: u32,
    now_stage: tokio::time::Instant,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let Cast {
        player_skill_id,
        skill_info,
        speed,
        ..
    } = cast;
    let categories = skill_info.map_or(&[][..], |skill| skill.categories.as_slice());
    for buff in skill_info
        .map_or(&[][..], |s| s.self_abnormalities.as_slice())
        .iter()
        .filter(|buff| !buff.on_hit)
    {
        if buff.delay_ms == 0 {
            frames.extend(visit.receive_from_skill(buff.abnormality_id, categories)?);
        } else {
            visit.combat.pending_self_buffs.push((
                action_id,
                buff.abnormality_id,
                now_stage + Duration::from_millis(scale_ms(buff.delay_ms as i32, speed) as u64),
            ));
        }
    }
    let connection_effect = skill_info
        .and_then(|skill| skill.connection_effect)
        .filter(|effect| {
            catalog
                .abnormality_duration(effect.abnormality_id)
                .is_some()
        });
    if let Some(effect) = connection_effect {
        if effect.delay_ms == 0 {
            frames.extend(visit.receive_from_skill(effect.abnormality_id, categories)?);
        } else {
            visit.combat.pending_self_buffs.push((
                action_id,
                effect.abnormality_id,
                now_stage + Duration::from_millis(scale_ms(effect.delay_ms as i32, speed) as u64),
            ));
        }
    }
    if let Some(skill) = skill_info
        && !skill.categories.is_empty()
    {
        let passivities = visit.active_passivity_ids();
        let triggers = catalog.passive_skill_abnormality_triggers(&passivities, &skill.categories);
        let mut roll = crate::damage::SplitMix(
            (u64::from(action_id) << 32) ^ u64::from(player_skill_id) ^ visit.game_id(),
        );
        frames.extend(visit.fire_triggers(triggers, &mut roll)?);
        let combo_prompts = catalog.passive_combo_hotkey_triggers(&passivities, &skill.categories);
        for (combo_skill_id, prob) in combo_prompts {
            if prob >= 1.0 || crate::damage::Roll::unit(&mut roll) < f64::from(prob) {
                frames.push(
                    S_CONNECT_SKILL_ARROW {
                        TemplateId: u64::from(visit.template_id()),
                        SkillId: encode_action_skill_id(combo_skill_id),
                        Unk: false,
                    }
                    .encode()?,
                );
            }
        }
    }
    Ok(())
}

/// Builds the filtered list of authored impacts (with scaled delays and per-area reach) and
/// returns `(base_mult, impacts)`.
fn build_cast_impacts(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    template_id: u32,
    player_skill_id: u32,
    skill_info: Option<&tera_datacenter::PlayerSkill>,
    speed: f32,
) -> (f32, Vec<CastImpact>) {
    // Only the outer radius grows; offsets, inner radii and heights stay.
    let range_scale = skill_info
        .filter(|s| !s.categories.is_empty())
        .map_or(1.0, |s| {
            let passivities = visit.active_passivity_ids();
            catalog.passive_skill_range_scale(&passivities, &s.categories)
        });
    let range = skill_info.map_or(240.0, |s| {
        if s.attack_range > 0.0 {
            s.attack_range
        } else {
            visit.fallback_usage.record(Fallback::PlayerSkill {
                template_id,
                skill_id: player_skill_id,
                reason: PlayerReason::MissingAttackRange,
            });
            240.0
        }
    }) * range_scale;
    let angle = skill_info.map_or(180.0, |s| s.attack_angle);
    let skill_factor = skill_info.map_or(1.0, |s| {
        s.physical_factor.max(s.magical_factor).clamp(0.5, 4.0)
    });
    let base_mult = skill_info.map_or(1.0, |s| {
        if s.damage_multiplier > 0.0 {
            s.damage_multiplier
        } else {
            1.0
        }
    }) * skill_factor;
    let impact = |delay_ms: i32, multiplier, power, reach, targeting: (usize, i32)| {
        let mut spec = HitSpec::new(
            skill_info,
            power,
            base_mult * multiplier,
            delay_ms.max(0) as u32,
        )
        .with_targeting(targeting.0);
        spec.targeting_id = targeting.1;
        CastImpact {
            delay_ms: scale_ms(delay_ms.max(0), speed),
            reach,
            spec,
        }
    };
    let mut impacts: Vec<_> = match skill_info {
        Some(s) if !s.impacts.is_empty() => s
            .impacts
            .iter()
            .enumerate()
            // A super-armor reflection reacts to a blocked strike, and a second hit to the
            // landed one; they are no hits of their own.
            .filter(|(_, i)| !i.super_armor_reflect && !i.second_hit)
            .flat_map(|(place, i)| i.strike_times().map(move |delay_ms| (place, i, delay_ms)))
            .map(|(place, i, delay_ms)| {
                let targeting_index = i.targeting_index.map_or(place, |index| index as usize);
                let m = if i.damage_multiplier > 0.0 {
                    i.damage_multiplier
                } else {
                    1.0
                };
                let reach = if i.areas.is_empty() {
                    Reach::area(range, angle, 0)
                } else {
                    Reach::authored(&i.areas, range_scale)
                };
                let mut impact = impact(
                    delay_ms,
                    m,
                    i.power,
                    reach,
                    (targeting_index, i.targeting_id),
                );
                // Repeats carry the abnormalities of their targeting.
                impact.spec.targeting_ms = i.delay_ms.max(0) as u32;
                impact.spec.reaction = i.areas.iter().find_map(|area| area.reaction);
                impact
            })
            .collect(),
        Some(s) if s.spares_enemies => Vec::new(),
        Some(s) => vec![impact(
            s.hit_delay_ms,
            1.0,
            0.0,
            Reach::area(range, angle, 0),
            (0, 0),
        )],
        None => vec![impact(0, 1.0, 0.0, Reach::area(range, angle, 0), (0, 0))],
    };
    // Deal no damage from areas without power, such as the t=0 lock-on
    // entries. Keep zero-power targetings only when they author an air reaction.
    if impacts.iter().any(|impact| impact.spec.power > 0.0) {
        impacts.retain(|impact| {
            impact.spec.power > 0.0
                || tera_assets::skill_air_reaction(
                    template_id,
                    player_skill_id,
                    impact.spec.targeting_index as usize,
                )
                .is_some()
        });
    } else if impacts.iter().any(|impact| impact.delay_ms > 0) {
        impacts.retain(|impact| impact.delay_ms > 0);
    }
    (base_mult, impacts)
}

/// Schedules a server-spawned flying `userslug` projectile (`S_START_USER_PROJECTILE` /
/// `S_END_USER_PROJECTILE`, e.g. Sorcerer Arcane Pulse) and its impacts along the flight path.
/// One projectile launch of a cast: its action, damage multiplier, aim and start time.
struct Shot {
    action_id: u32,
    base_mult: f32,
    aim: Aim,
    now: tokio::time::Instant,
}

fn ahead_of(start: [f32; 3], dir: [f32; 2], distance: f32) -> [f32; 3] {
    [
        start[0] + dir[0] * distance,
        start[1] + dir[1] * distance,
        start[2],
    ]
}

/// Whether a projectile has neither power nor strikes of its own, so that nobody may guess its
/// damage. A shot that is a skill itself, like Fireball, has the power of the skill.
fn is_harmless(slug: &tera_datacenter::PlayerSkill) -> bool {
    slug.total_atk <= 0.0 && slug.impacts.is_empty()
}

fn schedule_user_slug(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    slug: tera_assets::UserProjectile,
    cast: Cast<'_>,
    shot: Shot,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let Cast {
        template_id,
        skill_info,
        speed,
        ..
    } = cast;
    let Shot {
        action_id,
        base_mult,
        aim: Aim { xyz, heading, dest },
        now: now_tokio,
    } = shot;
    let (dx, dy) = (dest[0] - xyz[0], dest[1] - xyz[1]);
    let aimed = (dx * dx + dy * dy).sqrt();
    let dir = if aimed > 1.0 {
        [dx / aimed, dy / aimed]
    } else {
        let rad = f32::from(heading) * (std::f32::consts::PI / 32_768.0);
        [rad.cos(), rad.sin()]
    };
    let start = [
        xyz[0] + dir[0] * slug.detach_distance,
        xyz[1] + dir[1] * slug.detach_distance,
        xyz[2] + slug.detach_height,
    ];
    let end = [
        start[0] + dir[0] * slug.range,
        start[1] + dir[1] * slug.range,
        start[2],
    ];
    let launch_delay_ms = scale_ms(slug.launch_delay_ms.max(0), speed).max(0);
    let launch_at = now_tokio + Duration::from_millis(launch_delay_ms as u64);
    let proj_id = next_projectile_id();
    let start_frame = S_START_USER_PROJECTILE {
        GameId: visit.game_id(),
        TemplateId: template_id as i32,
        Unk1: 0,
        Id: proj_id,
        SkillId: u64::from(slug.slug_skill_id),
        X: start[0],
        Y: start[1],
        Z: start[2],
        DestX: end[0],
        DestY: end[1],
        DestZ: end[2],
        Speed: slug.speed,
        Distance: slug.range,
        Curve: false,
        ProjectileSpeed: 1.0,
    }
    .encode()?;
    let slug_info = catalog
        .combat
        .player_skill(template_id, slug.slug_skill_id)
        .cloned();
    let slug_power = slug_info.as_ref().map_or(0.0, |s| s.total_atk.max(0.0));
    let mut hit_spec = HitSpec::new(
        slug_info.as_ref().or(skill_info),
        slug_power,
        base_mult,
        // Its abnormalities have the times of the projectile, not of the cast.
        slug_info
            .as_ref()
            .and_then(|slug| slug.impacts.first())
            .map_or(0, |impact| impact.delay_ms.max(0) as u32),
    );
    // Ancient Binding only slows whom it meets.
    hit_spec.harmless = slug_info.as_ref().is_some_and(is_harmless);
    hit_spec.reaction = slug_info
        .iter()
        .flat_map(|slug| &slug.impacts)
        .flat_map(|impact| &impact.areas)
        .find_map(|area| area.reaction);
    let max_targets = if slug.piercing { 20 } else { 1 };
    // A boomerang turns when its second targeting begins.
    let turns_ms = slug_info
        .iter()
        .filter(|_| slug.returns)
        .flat_map(|slug| &slug.impacts)
        .map(|impact| impact.delay_ms.max(0) as u64)
        .filter(|&delay| delay > 0)
        .min();
    let range = turns_ms.map_or(slug.range, |turn| {
        (slug.speed * turn as f32 / 1000.0).min(slug.range)
    });
    let path = (range, slug.radius + PROJECTILE_BODY_ALLOWANCE);
    let mut targets = npcs.lock().projectile_targets(
        visit.world_space(),
        &visit.visible_npcs,
        (start, dir),
        path,
        max_targets,
    );
    targets.extend(duels::opponent_in_path(visit, (start, dir), path));
    targets.sort_by(|(_, a), (_, b)| a.total_cmp(b));
    targets.truncate(max_targets);
    let helps = slug_info
        .as_ref()
        .is_some_and(|slug| !slug.friendly.is_empty());
    // Holy Burst passes its enemies unharmed; only what bursts at its end hurts them.
    if helps
        && slug_info
            .iter()
            .flat_map(|slug| &slug.impacts)
            .all(|impact| impact.power <= 0.0)
    {
        targets.clear();
    }
    // Iceberg only carries what bursts where it meets someone.
    let bears_nothing = hit_spec.harmless
        && slug_info
            .as_ref()
            .is_some_and(|slug| slug.target_abnormalities.is_empty());
    let mut end_delay_ms = (slug.range / slug.speed.max(1.0) * 1000.0) as u64;
    let mut end_target = 0;
    let mut scheduled = Vec::with_capacity(targets.len());
    // Where the projectile leaves another one: at each target it passes through and at its end.
    let mut landings = Vec::new();
    for (target, flight) in targets {
        let travel_ms = (flight / slug.speed.max(1.0) * 1000.0) as u64;
        if !slug.piercing {
            end_delay_ms = travel_ms;
            end_target = target;
        } else {
            let body = npcs.lock().npc_body(visit.world_space(), target);
            landings.push((
                body.map_or_else(|| ahead_of(start, dir, flight), |(at, ..)| at),
                travel_ms,
            ));
        }
        if bears_nothing {
            continue;
        }
        let hit = PendingHit {
            due_at: launch_at + Duration::from_millis(travel_ms),
            action_id,
            skill_id: encode_action_skill_id(slug.slug_skill_id),
            reach: Reach {
                areas: Arc::default(),
                range: flight + slug.radius + PROJECTILE_BODY_ALLOWANCE,
                angle: 360.0,
                max_targets: 1,
                explicit_only: true,
            },
            spec: hit_spec,
            target,
            origin: Some(start),
            heading: None,
            launched_at: Some(launch_at),
        };
        let Some(turn) = turns_ms else {
            scheduled.push(hit);
            continue;
        };
        // Out and back again, each way with the strength of its own targeting.
        let back_ms = turn + turn.saturating_sub(travel_ms);
        let impacts = slug_info.iter().flat_map(|slug| &slug.impacts);
        for (place, impact) in impacts.enumerate().filter(|(_, it)| !it.second_hit) {
            let returning = impact.delay_ms > 0;
            let at = if returning { back_ms } else { travel_ms };
            let mut spec = HitSpec {
                power: impact.power,
                targeting_ms: impact.delay_ms.max(0) as u32,
                targeting_id: impact.targeting_id,
                ..hit_spec
            }
            .with_targeting(impact.targeting_index.map_or(place, |index| index as usize));
            spec.reaction = impact.areas.iter().find_map(|area| area.reaction);
            scheduled.push(PendingHit {
                due_at: launch_at + Duration::from_millis(at),
                spec,
                ..hit.clone()
            });
        }
    }
    let end_frame = S_END_USER_PROJECTILE {
        Id: proj_id,
        Unk1: false,
        Unk2: true,
        Target: end_target,
        ..Default::default()
    }
    .encode()?;
    let launch = if launch_delay_ms == 0 {
        visit.broadcast_space_except(&start_frame);
        frames.push(start_frame);
        visit.combat.pending_hits.extend(scheduled);
        None
    } else {
        Some(Launch {
            action_id,
            at: launch_at,
            frame: start_frame,
            impacts: scheduled,
        })
    };
    if helps {
        visit.combat.flying.push(support::Flying {
            skill_id: slug.slug_skill_id,
            action: Some(action_id),
            launch_at,
            lasts_ms: end_delay_ms,
            turns_ms,
            xyz: start,
            dir,
            speed: slug.speed,
            flown_ms: 0,
            reached: Default::default(),
        });
    }
    // An arrow that turns into a trap where it lands (Snare).
    landings.push((
        ahead_of(start, dir, end_delay_ms as f32 / 1000.0 * slug.speed),
        end_delay_ms,
    ));
    let children = slug_info.iter().flat_map(|skill| &skill.placements);
    // What a projectile without strikes of its own carries bursts at its end.
    let bursts = |skill_id| {
        let child = catalog.combat.player_skill(template_id, skill_id);
        hit_spec.harmless
            && child.is_some_and(|child| child.impacts.iter().any(|it| it.power > 0.0))
    };
    visit.combat.placements.extend(
        children
            .filter(|child| {
                child.at_end
                    && (helps
                        || bursts(child.skill_id)
                        || tera_assets::projectile_vanishes(template_id, child.skill_id))
            })
            .flat_map(|child| landings.iter().map(move |landing| (child, landing)))
            .map(|(child, &(at, travel_ms))| {
                Placement::new(
                    child.skill_id,
                    launch_at + Duration::from_millis(travel_ms),
                    Place::Fixed(at, heading),
                    (launch_delay_ms > 0).then_some((action_id, launch_at)),
                )
            }),
    );
    visit.combat.flights.push(Flight {
        launch,
        end_at: launch_at + Duration::from_millis(end_delay_ms),
        end_frame,
    });
    Ok(())
}

pub(in crate::game::combat) async fn play_skill(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    mut cast: SkillCast,
) -> io::Result<Vec<Vec<u8>>> {
    let requested_skill_id = cast.skill_id;
    let mut frames = Vec::new();
    let is_shot = catalog
        .combat
        .is_lock_on_shot(visit.template_id(), skill_template(cast.skill_id));
    if is_shot && costs::cannot_pay_locks(visit) {
        frames.extend(costs::stop_unpaid(visit)?);
        let refused = S_CANNOT_START_SKILL {
            SkillId: cast.skill_id,
        };
        frames.push(refused.encode()?);
        return Ok(frames);
    }
    let Some(PreparedCast {
        player_skill_id,
        button_id,
        consumed_abnormality,
        skill_info,
        evasive,
        stamina_recovery_delay_ms,
        free_mp,
    }) = prepare_cast(&catalog, visit, &mut cast, &mut frames)?
    else {
        return Ok(frames);
    };
    if is_shot {
        frames.extend(costs::pay_locks(visit)?);
    }
    visit.combat.lock_mp = skill_info
        .as_ref()
        .filter(|_| !free_mp)
        .map_or(0, |skill| skill.lock_mp);
    // Measure the speed check window first, so the
    // skill's own movement never counts.
    visit.flush_speed_check()?;
    frames.extend(reactions::replaced_by_skill(
        visit,
        skill_info.as_ref().is_some_and(|skill| skill.gets_up),
    )?);
    let template_id = visit.template_id();
    let (mut xyz, mut heading, mut dest) = resolve_cast_origin(visit, &cast);
    cancel_previous_skill(visit, template_id, &mut frames)?;
    // Backstab appears behind its target before the action starts (`S_INSTANT_MOVE`).
    if let Some((spot, facing)) = skill_info
        .as_ref()
        .filter(|skill| skill.catch_back)
        .and_then(|skill| {
            movement::plan_catch_back(&npcs, visit, skill, (xyz, heading), cast.target)
        })
    {
        (xyz, heading, dest) = (spot, facing, spot);
        let moved = S_INSTANT_MOVE {
            GameId: visit.game_id(),
            X: spot[0],
            Y: spot[1],
            Z: spot[2],
            Heading: facing,
        }
        .encode()?;
        visit.broadcast_space_except(&moved);
        frames.push(moved);
    }
    // A dash rushes toward its target for its distance over `Dash@speed`.
    let rush = skill_info.as_ref().and_then(|skill| {
        skill.dash.map(|dash| {
            (
                movement::plan_dash(&npcs, visit, skill, dash, (xyz, heading, dest), cast.target),
                dash.redirect_skill_id,
            )
        })
    });
    if let Some((rush, _)) = rush.as_ref() {
        heading = rush.heading;
    }
    visit.set_action_position(xyz, heading);

    // Skills without attack power that only affect their caster (self buffs) keep the stance.
    let self_buff_only = skill_info.as_ref().is_some_and(|s| {
        s.self_abnormalities.iter().any(|effect| !effect.on_hit)
            && (s.is_non_damaging || s.total_atk <= 0.0)
    });
    if !self_buff_only && !evasive {
        enter_combat_stance(visit, &mut frames)?;
    }

    let speed = visit.attack_speed_multiplier(
        skill_info
            .as_ref()
            .map_or(&[], |skill| skill.categories.as_slice()),
    );
    let StagePlan {
        stage_durations,
        mut motion,
        stage_moves,
    } = build_stage_plan(
        &npcs,
        visit,
        Cast {
            template_id,
            player_skill_id,
            skill_info: skill_info.as_ref(),
            speed,
        },
        Aim { xyz, heading, dest },
        cast.target,
    );
    if let Some((rush, _)) = rush.as_ref() {
        // A dash already names its end; the clip adds nothing to it.
        motion = Motion::dash(xyz, rush.end, rush.duration_ms);
    }
    if cast.held_input {
        motion.wait_at(stage_durations.first().copied().unwrap_or(0).max(0) as f32);
    }
    let first_move = stage_moves.first().cloned().unwrap_or_default();
    let dest = first_move.dest.unwrap_or(dest);
    let cast_facts = Cast {
        template_id,
        player_skill_id,
        skill_info: skill_info.as_ref(),
        speed,
    };

    visit.record_skill(
        skill_info
            .as_ref()
            .map_or(&[], |skill| skill.categories.as_slice()),
        std::time::Duration::from_millis(stage_durations.iter().map(|&ms| ms.max(0) as u64).sum()),
    );
    visit.combat.next_action_id = visit.combat.next_action_id.wrapping_add(1).max(1);
    let action_id = visit.combat.next_action_id;
    // Locks belong to the cast that fires at them.
    if !cast.targets.is_empty() {
        visit.combat.fired_locks.action_id = action_id;
    }
    visit.combat.locked_targets.clear();
    let block = skill_info.as_ref().and_then(|skill| skill.defence);
    let first_delay = if cast.held_input && block.is_some() {
        // A block lasts until it is released or its stamina runs out; the hour is only a cap.
        HELD_BLOCK_LIMIT_MS
    } else if cast.held_input {
        skill_info
            .as_ref()
            .map(|s| s.max_charge_ms)
            .filter(|&ms| ms > 0)
            .map_or(HELD_SKILL_LIMIT_MS, |ms| {
                scale_ms(ms as i32, speed).clamp(500, 30_000) as u64
            })
    } else if let Some((rush, _)) = rush.as_ref() {
        rush.duration_ms.clamp(150, 10_000)
    } else {
        stage_delay_ms(&stage_durations, 0)
    };
    let stage = S_ACTION_STAGE {
        AnimSeq: first_move.sequences,
        GameId: visit.game_id(),
        X: xyz[0],
        Y: xyz[1],
        Z: xyz[2],
        Heading: heading,
        TemplateId: template_id,
        SkillId: cast.skill_id,
        Stage: 0,
        Speed: speed,
        ProjectileSpeed: 1.0,
        ActionId: action_id,
        EffectScale: 1.0,
        Moving: cast.moving,
        DestX: dest[0],
        DestY: dest[1],
        DestZ: dest[2],
        Target: cast.target,
    }
    .encode()?;
    let now_stage = tokio::time::Instant::now();
    visit.set_skill_hit_invincibility(
        skill_info
            .as_ref()
            .and_then(|skill| skill.hit_invincibility.as_ref())
            .map(|window| {
                let now = now_stage.into_std();
                crate::online::SkillHitWindow {
                    time: (now
                        + Duration::from_millis(scale_ms(window.start_ms as i32, speed) as u64))
                        ..(now
                            + Duration::from_millis(scale_ms(window.end_ms as i32, speed) as u64)),
                    exception_categories: window.exception_categories.clone(),
                }
            }),
    );
    visit.set_block_stance(
        skill_info
            .as_ref()
            .and_then(|skill| skill.defence)
            .map(|defence| crate::online::BlockStance {
                action_id,
                all_direction: defence.all_direction,
                succeeded: false,
                zone: defence.ally_zone,
                wall: tera_assets::shield_wall(template_id, player_skill_id),
                stamina: 0,
                max_stamina: 0,
            }),
    );
    let action_length: u64 = stage_durations
        .iter()
        .map(|&duration| duration.max(0) as u64)
        .sum();
    let cancel_point = |ms: u32| {
        now_stage + Duration::from_millis(scale_ms(ms.saturating_sub(30) as i32, speed) as u64)
    };
    let cancel_at = cancel_point(skill_info.as_ref().map_or(0, |skill| skill.rear_cancel_ms));
    let move_cancel_at = skill_info
        .as_ref()
        .map_or(Some(0), |skill| skill.move_cancel_ms)
        .map(cancel_point);
    visit.combat.last_cast = skill_info.as_ref().map(|_| LastCast {
        button_id,
        skill_id: player_skill_id,
        // The next skill of a chain may start from `Pending@startTime`, which can come well
        // before other skills may interrupt this one.
        ready_at: skill_info
            .as_ref()
            .and_then(|skill| skill.chain_from_ms)
            .map_or(cancel_at, cancel_point),
        // Category connections need the previous skill to still be playing: once its action
        // ends, the button starts the chain from its first hit again.
        expires_at: now_stage + Duration::from_millis(action_length) + CHAIN_LATENCY,
    });
    let active = ActiveSkill {
        action_id,
        skill_id: cast.skill_id,
        requested_skill_id,
        origin: xyz,
        stage: 0,
        started_at: now_stage,
        next_stage_at: now_stage + Duration::from_millis(first_delay),
        stage_durations_ms: stage_durations,
        cancel_at,
        move_cancel_at,
        speed,
        moving: cast.moving,
        motion: Arc::new(motion),
        stage_moves,
        dest,
        target: cast.target,
        pressed: cast.held_input,
        hit_targets: HashSet::new(),
        stamina_drain: block
            .and_then(|block| block.stamina_drain)
            .filter(|_| cast.held_input && visit.stamina().1 > 0)
            .map(|drain| {
                (
                    drain,
                    now_stage + Duration::from_millis(u64::from(drain.first_ms)),
                )
            }),
        stamina_recovery_delay_ms,
        follow_up: rush
            .as_ref()
            .filter(|(rush, redirect)| rush.target != 0 && *redirect != 0)
            .map(|(rush, redirect)| (*redirect, rush.target)),
    };
    let gets_up = skill_info.as_ref().is_some_and(|skill| skill.gets_up);
    visit.begin_action(active, gets_up);
    visit.broadcast_space_except(&stage);
    frames.push(stage);
    if let Some((rush, _)) = rush.as_ref() {
        let dash = S_INSTANT_DASH {
            GameId: visit.game_id(),
            Target: rush.target,
            Unk: 0,
            X: rush.end[0],
            Y: rush.end[1],
            Z: rush.end[2],
            Heading: rush.heading,
        }
        .encode()?;
        visit.broadcast_space_except(&dash);
        frames.push(dash);
        visit.set_action_position(rush.end, rush.heading);
    }
    end_abnormalities_by_cast(
        visit,
        skill_info.as_ref(),
        consumed_abnormality,
        &mut frames,
    )?;
    // What the skill does at once has to be paid first. The stages of a charge have costs of
    // their own; most charges do not pay them yet.
    if !free_mp
        && let Some(skill) = skill_info
            .as_ref()
            .filter(|skill| !(cast.held_input && skill.hit_on_release))
    {
        costs::schedule(visit, skill, action_id, now_stage, speed);
        frames.extend(costs::tick(visit, now_stage)?);
        if visit
            .combat
            .active_skill
            .as_ref()
            .is_none_or(|active| active.action_id != action_id)
        {
            return Ok(frames);
        }
    }
    apply_cast_abnormalities(
        &catalog,
        visit,
        cast_facts,
        action_id,
        now_stage,
        &mut frames,
    )?;
    // Command skills (`spiritAttack`, `spiritFollow`, ...) order the caster's summons.
    if let Some((command, radius)) = skill_info.as_ref().and_then(|skill| {
        skill
            .summon_command
            .map(|command| (command, skill.attack_range))
    }) {
        npcs.lock().command_player_summons(
            visit.character().Id,
            command,
            (cast.target, xyz, radius),
        );
    }
    // `SummonNpc` targetings call their NPC at the targeting time (speed-scaled).
    if let Some(summon) = tera_assets::player_summon(template_id, player_skill_id) {
        if summon.delay_ms == 0 {
            frames.extend(summon_for_skill(&catalog, &npcs, visit, player_skill_id)?);
        } else {
            let delay = scale_ms(summon.delay_ms as i32, speed).max(0) as u64;
            visit.combat.pending_summons.push((
                action_id,
                player_skill_id,
                now_stage + Duration::from_millis(delay),
            ));
        }
    }

    // Traps, rains and other projectiles the skill puts down strike on their own.
    let puts_down = skill_info.as_ref().is_some_and(|skill| {
        !cast.held_input && skill.placements.iter().any(|placement| !placement.at_end)
    });
    if puts_down && let Some(skill) = skill_info.as_ref() {
        visit.combat.placements.extend(
            skill
                .placements
                .iter()
                .filter(|placement| !placement.at_end)
                .map(|placement| {
                    let at = now_stage
                        + Duration::from_millis(scale_ms(placement.delay_ms, speed).max(0) as u64);
                    Placement::new(
                        placement.skill_id,
                        at,
                        Place::Ahead(placement.distance),
                        Some((action_id, at)),
                    )
                }),
        );
    }

    if let Some(skill) = skill_info.as_ref() {
        let action = (action_id, cast.skill_id);
        if !cast.held_input {
            support::schedule(visit, skill, action, now_stage, speed);
        } else if !skill.charge_stages.is_empty() {
            costs::schedule_stages(visit, skill, action_id, now_stage, speed, free_mp);
            frames.extend(costs::tick(visit, now_stage)?);
            support::schedule_stages(visit, skill, action, now_stage, speed);
        }
    }
    // Held press inputs (block stances and charge-ups) never deal damage on press.
    let non_damaging =
        self_buff_only || cast.held_input || skill_info.as_ref().is_some_and(|s| s.is_non_damaging);
    if !non_damaging {
        let (base_mult, mut impacts) = build_cast_impacts(
            &catalog,
            visit,
            template_id,
            player_skill_id,
            skill_info.as_ref(),
            speed,
        );
        if puts_down {
            impacts.retain(|impact| impact.spec.power > 0.0);
        }
        // Only locked targets are struck one by one; an area strikes whoever it touches.
        let mut hit_targets = cast.targets.clone();
        hit_targets.retain(|target| visit.combat.fired_locks.holds(Some(action_id), *target));
        if hit_targets.is_empty() {
            hit_targets.push(cast.target);
        }
        let (mut origin, mut launched_at) = (None, None);
        let now_tokio = tokio::time::Instant::now();
        if let Some(slug) = tera_assets::user_projectile(visit.character().Class, player_skill_id) {
            schedule_user_slug(
                &catalog,
                &npcs,
                visit,
                slug,
                cast_facts,
                Shot {
                    action_id,
                    base_mult,
                    aim: Aim { xyz, heading, dest },
                    now: now_tokio,
                },
                &mut frames,
            )?;
            impacts.clear();
        } else if let Some(projectile) = skill_info.as_ref().and_then(|s| s.projectile) {
            // A bullet projectile skill's area is its flight range around the caster, not an
            // explosion there: it hits the first NPC on its path, when it gets there.
            let first_delay = impacts
                .iter()
                .map(|impact| impact.delay_ms)
                .min()
                .unwrap_or(0);
            match aim_projectile(&npcs, visit, projectile, xyz, heading, dest, cast.target) {
                Some((target, flight)) => {
                    let arrival = projectile.launch_delay_ms.max(0)
                        + (flight / projectile.speed.max(1.0) * 1000.0) as i32;
                    for impact in &mut impacts {
                        impact.delay_ms = arrival + (impact.delay_ms - first_delay);
                        impact.reach = Reach {
                            areas: Arc::default(),
                            range: flight + projectile.radius + PROJECTILE_BODY_ALLOWANCE,
                            angle: 360.0,
                            max_targets: 1,
                            explicit_only: true,
                        };
                    }
                    hit_targets = vec![target];
                    origin = Some(xyz);
                    let launch_delay = projectile.launch_delay_ms.max(0) as u64;
                    launched_at = Some(now_tokio + Duration::from_millis(launch_delay));
                }
                None => impacts.clear(),
            }
        }
        let aim = Aim { xyz, heading, dest };
        let shot = skill_info
            .as_ref()
            .and_then(|skill| skill.shot_leaves_ms)
            .filter(|_| launched_at.is_none());
        let mut impact_hits = Vec::new();
        // An arrow has flown as far as its target stands from where it left.
        let shot_from = |leaves: Duration| {
            let active = visit.combat.active_skill.as_ref();
            active.and_then(|active| active.motion.place(leaves))
        };
        for mut impact in impacts {
            let area = impact.reach.areas.iter().find(|area| area.is_aimed());
            let Some((leaves_ms, area)) = shot.zip(area.copied()) else {
                // Locks strike as many targets as the area allows.
                let struck = hit_targets.iter().take(impact.reach.max_targets.max(1));
                impact_hits
                    .extend(struck.map(|&target| (impact.clone(), target, origin, launched_at)));
                continue;
            };
            // Once the arrow has left it lands, whatever its archer does next.
            let leaves = Duration::from_millis(scale_ms(leaves_ms as i32, speed).max(0) as u64);
            impact.reach.areas = Arc::default();
            impact.reach.explicit_only = true;
            let from = shot_from(leaves).unwrap_or(xyz);
            impact_hits.extend(
                shot_targets(&npcs, visit, &area, aim, &cast)
                    .into_iter()
                    .map(|target| (impact.clone(), target, Some(from), Some(now_tokio + leaves))),
            );
        }
        for (
            CastImpact {
                delay_ms,
                reach,
                spec,
            },
            target,
            origin,
            launched_at,
        ) in impact_hits
        {
            if delay_ms > 0 {
                visit.combat.pending_hits.push(PendingHit {
                    due_at: now_tokio + Duration::from_millis(delay_ms as u64),
                    action_id,
                    skill_id: cast.skill_id,
                    reach,
                    spec,
                    target,
                    origin,
                    heading: None,
                    launched_at,
                });
            } else {
                frames.extend(
                    resolve_skill_hits(
                        db.clone(),
                        catalog.clone(),
                        npcs.clone(),
                        visit,
                        Strike {
                            action_id: Some(action_id),
                            skill_id: cast.skill_id,
                            xyz,
                            heading,
                            reach,
                            spec,
                            target,
                            at: tokio::time::Instant::now(),
                        },
                        None,
                    )
                    .await?,
                );
            }
        }
    }

    Ok(frames)
}

/// Broadcasts `S_ACTION_STAGE` for an item's linked common skill (`ItemData@linkSkillId`, e.g.
/// Flare `81258` -> `60401100`) and schedules `S_ACTION_END` via `combat::tick`.
pub fn play_item_skill(visit: &mut Visit, raw_skill_id: u32) -> io::Result<Vec<Vec<u8>>> {
    cast_item_skill(visit, raw_skill_id, 1_000)
}

/// A scroll being read.
#[derive(Clone, Copy)]
pub struct Reading {
    pub item: u32,
    pub db_id: Option<i64>,
    pub effect: ScrollEffect,
}

#[derive(Clone, Copy)]
pub enum ScrollEffect {
    Teleport(tera_datacenter::RecallTarget),
    /// Raises a dead player with this common skill.
    Resurrection(u32),
}

/// Casts a scroll's skill. `reading` takes effect after `cast_ms`, unless another action, a
/// movement or a stagger ends the cast before.
pub fn read_scroll(
    visit: &mut Visit,
    raw_skill_id: u32,
    cast_ms: u32,
    reading: Reading,
) -> io::Result<Vec<Vec<u8>>> {
    let frames = cast_item_skill(visit, raw_skill_id, cast_ms)?;
    let due = tokio::time::Instant::now() + Duration::from_millis(u64::from(cast_ms));
    visit.combat.reading = Some((visit.combat.next_action_id, due, reading));
    Ok(frames)
}

/// Ends the running cast at once: its reader has reached the end of the scroll.
pub(in crate::game::combat) fn end_cast(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(finished) = visit.take_action() else {
        return Ok(Vec::new());
    };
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
    let mut frames = vec![end];
    frames.extend(visit.skill_ended(skill_template(finished.skill_id))?);
    Ok(frames)
}

fn cast_item_skill(visit: &mut Visit, raw_skill_id: u32, cast_ms: u32) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    follow(visit, tokio::time::Instant::now());
    let (_, xyz) = visit.location();
    let heading = visit.heading();
    let template_id = visit.template_id();
    if let Some(prev) = visit.take_action() {
        visit.set_skill_hit_invincibility(None);
        visit.set_block_stance(None);
        let end = S_ACTION_END {
            GameId: visit.game_id(),
            X: xyz[0],
            Y: xyz[1],
            Z: xyz[2],
            Heading: heading,
            TemplateId: template_id,
            SkillId: prev.skill_id,
            Type: 10,
            ActionId: prev.action_id,
        }
        .encode()?;
        visit.broadcast_space_except(&end);
        frames.push(end);
        frames.extend(visit.skill_ended(skill_template(prev.skill_id))?);
    }
    visit.combat.next_action_id = visit.combat.next_action_id.wrapping_add(1).max(1);
    let action_id = visit.combat.next_action_id;
    let skill_id = encode_action_skill_id(raw_skill_id);
    let stage = S_ACTION_STAGE {
        AnimSeq: Vec::new(),
        GameId: visit.game_id(),
        X: xyz[0],
        Y: xyz[1],
        Z: xyz[2],
        Heading: heading,
        TemplateId: template_id,
        SkillId: skill_id,
        Stage: 0,
        Speed: 1.0,
        ProjectileSpeed: 1.0,
        ActionId: action_id,
        EffectScale: 1.0,
        Moving: false,
        DestX: 0.0,
        DestY: 0.0,
        DestZ: 0.0,
        Target: 0,
    }
    .encode()?;
    let now = tokio::time::Instant::now();
    let active = ActiveSkill {
        action_id,
        skill_id,
        requested_skill_id: skill_id,
        origin: xyz,
        stage: 0,
        started_at: now,
        next_stage_at: now + Duration::from_millis(u64::from(cast_ms)),
        stage_durations_ms: vec![cast_ms as i32],
        cancel_at: now,
        move_cancel_at: Some(now),
        speed: 1.0,
        moving: false,
        motion: Arc::default(),
        stage_moves: Vec::new(),
        dest: [0.0; 3],
        target: 0,
        pressed: false,
        hit_targets: HashSet::new(),
        stamina_drain: None,
        stamina_recovery_delay_ms: 0,
        follow_up: None,
    };
    visit.begin_action(active, false);
    visit.broadcast_space_except(&stage);
    frames.push(stage);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shot_with_the_power_of_its_skill_is_not_harmless() {
        let harmless = |more: &str| {
            let row = format!(r#"{{"TemplateId":10105,"SkillId":11500{more}}}"#);
            is_harmless(&serde_json::from_str(&row).unwrap())
        };
        // Fireball: its flight has no power, the skill has.
        let flight = r#","Projectile":{"Speed":1250.0,"Range":550.0,"Radius":10.0}"#;
        assert!(!harmless(&format!(r#"{flight},"TotalAtk":573.0"#)));
        let strike = r#","Impacts":[{"DelayMs":0,"Power":573.0,"Areas":[]}]"#;
        assert!(!harmless(&format!("{flight}{strike}")));
        assert!(harmless(flight) && harmless(""));
    }
}
