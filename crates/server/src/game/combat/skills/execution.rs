// SPDX-License-Identifier: AGPL-3.0-only
//! Player skill execution: resource spending, cooldowns, block stance, root-motion projection,
//! `S_ACTION_STAGE` broadcast, and scheduled impact/projectile launches.

use super::*;
use crate::online::PerfectStance;
use tera_assets::PerfectBlock;
use tera_datacenter::SkillLaunch;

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
        ..Default::default()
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
pub(in crate::game::combat) struct Aim {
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
        vec![
            vec![tera_datacenter::SkillAnimSeq {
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
            }]
            .into(),
        ]
        .into()
    };
    let stages = match skill_info {
        Some(skill) if skill.stage_anim_seqs.is_empty() && skill.root_motion_distance != 0.0 => {
            plain(skill)
        }
        Some(skill) => skill.stage_anim_seqs.clone(),
        None => Default::default(),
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
    if let Some(slowed) = tera_assets::charge_abnormality(cast.template_id, player_skill_id)
        && !catalog.passive_unhindered_charge(&visit.active_passivity_ids(), categories)
        && let Some(duration) = catalog.abnormality_duration(slowed)
    {
        frames.extend(visit.apply_abnormality(slowed, duration)?);
    }
    for buff in skill_info
        .map_or(&[][..], |s| s.self_abnormalities.as_slice())
        .iter()
        .filter(|buff| !buff.on_hit)
    {
        if buff.delay_ms == 0 {
            frames.extend(visit.receive_from_skill(buff.abnormality_id, categories)?);
            if let Some(skill) = skill_info {
                support::glyphs_help_caster(visit, skill, action_id, frames)?;
            }
        } else {
            visit.combat.pending_self_buffs.push((
                action_id,
                buff.abnormality_id,
                now_stage + Duration::from_millis(scale_ms(buff.delay_ms as i32, speed) as u64),
            ));
        }
    }
    let after =
        |ms: u32| now_stage + Duration::from_millis(scale_ms(ms as i32, speed).max(0) as u64);
    if let Some((level, times)) = tera_assets::aggro_reset(cast.template_id, player_skill_id) {
        let resets = times
            .iter()
            .map(|&ms| (action_id, Call::Forget(*level), after(ms)));
        visit.combat.pending_calls.extend(resets);
    }
    if let Some(ms) = tera_assets::party_summon(cast.template_id, player_skill_id) {
        let summon = (action_id, Call::Party, after(ms));
        visit.combat.pending_calls.push(summon);
    }
    if skill_info.is_some_and(|skill| skill.is_held) {
        frames.extend(visit.charging_started(categories)?);
    }
    frames.extend(visit.nothing_to_switch_off(player_skill_id)?);
    // A catalog without start abnormalities still knows those that connections need.
    let start = skill_info.map_or(&[][..], |skill| skill.start_abnormalities.as_slice());
    let connection = skill_info
        .filter(|_| start.is_empty())
        .and_then(|skill| skill.connection_effect);
    for effect in start.iter().copied().chain(connection) {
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
        let mut triggers =
            catalog.passive_skill_abnormality_triggers(&passivities, &skill.categories);
        triggers.retain(|trigger| visit.event_holds(trigger.condition, trigger.condition_value));
        let mut roll = crate::damage::SplitMix(
            (u64::from(action_id) << 32) ^ u64::from(player_skill_id) ^ visit.game_id(),
        );
        frames.extend(visit.fire_triggers(triggers, &skill.categories, &mut roll)?);
        for trigger in catalog.passive_party_abnormalities(&passivities, &skill.categories) {
            if visit.combat.trigger_fires(&trigger, &mut roll) {
                let around = (
                    visit.location().1,
                    tera_assets::constant("party_effect_range") as f32,
                );
                let id = trigger.abnormality;
                frames.extend(support::give_party(visit, id, around, &skill.categories)?);
            }
        }
        frames.extend(visit.restore_by_use(&skill.categories, false, None)?);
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

/// The block that `skill` holds up from its start to its end, if it is one that blocks or an
/// abnormality lets it (effect 283).
fn block_stance(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    skill: &tera_datacenter::PlayerSkill,
    action_id: u32,
) -> Option<crate::online::BlockStance> {
    let lent_by = match skill.defence {
        Some(_) => None,
        None => Some(visit.block_lender(&skill.categories)?),
    };
    let defence = skill.defence.unwrap_or_default();
    let (template_id, skill_id) = (skill.template_id, skill.skill_id);
    let perfect = tera_assets::perfect_block(template_id, skill_id);
    let longer = catalog.passive_perfect_block_ms(&visit.active_passivity_ids(), &skill.categories);
    Some(crate::online::BlockStance {
        action_id,
        all_direction: defence.all_direction,
        succeeded: false,
        zone: defence.ally_zone,
        wall: tera_assets::shield_wall(template_id, skill_id),
        stamina: 0,
        max_stamina: 0,
        perfect: match perfect {
            None => PerfectStance::Never,
            Some(PerfectBlock { window_ms: 0, .. }) => PerfectStance::Always,
            Some(PerfectBlock { window_ms, .. }) => PerfectStance::Until(
                Instant::now() + Duration::from_millis(u64::from(window_ms + longer)),
            ),
        },
        perfect_gift: perfect.map_or(0, |block| block.abnormality),
        lent_by,
        monsters_only: tera_assets::blocks_monsters_only(template_id, skill_id),
    })
}

/// Builds the filtered list of authored impacts (with scaled delays and per-area reach) and
/// returns `(base_mult, impacts)`.
fn build_cast_impacts(
    visit: &Visit,
    template_id: u32,
    player_skill_id: u32,
    skill_info: Option<&tera_datacenter::PlayerSkill>,
    speed: f32,
) -> (f32, Vec<CastImpact>) {
    // Only the outer radius grows; offsets, inner radii and heights stay.
    let reached = skill_info.map_or_else(Default::default, |s| visit.skill_reach(&s.categories));
    let range = reached.of(skill_info.map_or(240.0, |s| {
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
    }));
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
                    Reach::authored(&i.areas, reached)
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
    // Deal no damage from areas without power, such as the t=0 lock-on entries. Keep zero-power
    // targetings only when they push, stagger or throw somebody (Binding Sword).
    let throws = |impact: &CastImpact| {
        use tera_datacenter::NpcSize::{Large, Medium, Small};
        let mut reactions = impact.reach.areas.iter().filter_map(|area| area.reaction);
        reactions.any(|reaction| {
            [Small, Medium, Large]
                .into_iter()
                .any(|it| reaction.works_on(it))
        })
    };
    if impacts.iter().any(|impact| impact.spec.power > 0.0) {
        impacts.retain(|impact| {
            impact.spec.power > 0.0
                || throws(impact)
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

/// One projectile launch of a cast: its action, damage multiplier, aim and start time.
#[derive(Clone, Copy)]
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

/// Whether a held skill strikes while it is held (the guard of Counter); one that charges up
/// strikes when it is let go.
pub(super) fn strikes_while_held(skill: &tera_datacenter::PlayerSkill) -> bool {
    skill.is_held && !skill.hit_on_release && skill.impacts.iter().any(|impact| impact.power > 0.0)
}

/// Whether a projectile has neither power nor strikes of its own, so that nobody may guess its
/// damage. A shot that is a skill itself, like Fireball, has the power of the skill.
fn is_harmless(slug: &tera_datacenter::PlayerSkill) -> bool {
    slug.total_atk <= 0.0 && slug.impacts.is_empty()
}

/// Where a projectile starts, and its way over the ground as a direction of unit length.
fn way_of(launch: &SkillLaunch, aim: Aim) -> ([f32; 3], [f32; 2]) {
    let Aim { xyz, heading, dest } = aim;
    let to_crosshair = |from: [f32; 3]| (dest[1] - from[1]).atan2(dest[0] - from[0]);
    let aimed = (dest[0] - xyz[0]).hypot(dest[1] - xyz[1]) > launch.distance.abs().max(1.0);
    let ahead = !aimed || launch.forward;
    let facing = if ahead {
        crate::game::hit_area::facing(heading)
    } else {
        to_crosshair(xyz)
    };
    let from = facing + launch.angle.to_radians();
    let start = [
        xyz[0] + from.cos() * launch.distance,
        xyz[1] + from.sin() * launch.distance,
        xyz[2] + launch.height,
    ];
    let way = if ahead { facing } else { to_crosshair(start) } + launch.turn.to_radians();
    (start, [way.cos(), way.sin()])
}

/// How far a projectile flies from `start`: to the end of its range or to the first wall.
pub(in crate::game::combat) fn clear_range(
    visit: &Visit,
    launch: &SkillLaunch,
    start: [f32; 3],
    dir: [f32; 2],
) -> f32 {
    let zone = visit.location().0;
    let sees = |distance| crate::game::terrain::sees(zone, start, ahead_of(start, dir, distance));
    if launch.ignores_walls || sees(launch.range) {
        return launch.range;
    }
    let (mut free, mut blocked) = (0.0, launch.range);
    while blocked - free > 5.0 {
        let middle = (free + blocked) * 0.5;
        if sees(middle) {
            free = middle;
        } else {
            blocked = middle;
        }
    }
    free
}

/// What glyphs add to the way of the projectiles of `skill`.
fn added_way(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    skill: Option<&tera_datacenter::PlayerSkill>,
) -> f32 {
    let passivities = visit.active_passivity_ids();
    skill.map_or(0.0, |skill| {
        let reach = catalog.passive_skill_reach(&passivities, &skill.categories);
        reach.added
    })
}

/// The projectile with the way that glyphs add to what the skill `owner` sends out.
fn farther(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    launch: SkillLaunch,
    owner: Option<&tera_datacenter::PlayerSkill>,
) -> SkillLaunch {
    let mut launch = launch;
    // One that stays where it is goes no farther.
    if launch.range > 0.0 && launch.speed > 0.0 {
        launch.range += added_way(catalog, visit, owner);
    }
    launch
}

/// Sends out one projectile of a cast when its time comes. One that strikes at times of its own,
/// whomever it is over then, flies as a [`Placement`]; the others strike whom they meet.
fn launch_projectile(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    launch: SkillLaunch,
    cast: Cast<'_>,
    shot: Shot,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let delay = scale_ms(launch.delay_ms, cast.speed).max(0) as u64;
    if delay > 0 {
        visit.combat.launches.push(LaterLaunch {
            at: shot.now + Duration::from_millis(delay),
            action_id: shot.action_id,
            skill_id: cast.player_skill_id,
            speed: cast.speed,
            base_mult: shot.base_mult,
            aim: shot.aim,
            launch: SkillLaunch {
                delay_ms: 0,
                ..launch
            },
        });
        return Ok(());
    }
    let Some(projectile) = catalog
        .combat
        .player_skill(cast.template_id, launch.skill_id)
        .filter(|skill| skill.life_ms.is_some())
    else {
        return Ok(());
    };
    // It flies no longer than it lives.
    let reach = match projectile.life_ms {
        Some(life) if life > 0 => launch.speed * life as f32 / 1_000.0,
        _ => f32::INFINITY,
    };
    let launch = SkillLaunch {
        range: launch.range.min(reach),
        ..launch
    };
    let meets = projectile.collides
        || !projectile.friendly.is_empty()
        || tera_assets::projectile_flight(cast.template_id, launch.skill_id)
            .is_some_and(|flight| flight.returns);
    if meets {
        return schedule_user_slug(catalog, npcs, visit, launch, cast, shot, frames);
    }
    let launch = farther(catalog, visit, launch, cast.skill_info);
    let (start, dir) = way_of(&launch, shot.aim);
    let range = clear_range(visit, &launch, start, dir);
    let heading = (dir[1].atan2(dir[0]) * (32_768.0 / std::f32::consts::PI)) as i32 as i16;
    visit.combat.placements.push(
        Placement::new(
            launch.skill_id,
            shot.now,
            Place::Fixed(start, heading),
            None,
        )
        .of_cast(shot.action_id)
        .flying(launch.speed, range),
    );
    Ok(())
}

/// Sends out the projectiles whose time has come, from where their caster is now. They leave
/// with the action that prepared them, unless they are on their own.
pub(in crate::game::combat) fn launch_due(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    now: tokio::time::Instant,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    let running = visit.combat.active_skill.as_ref();
    let running = running.map(|active| active.action_id);
    let alive = visit.vitals().hp > 0;
    let mut waiting = std::mem::take(&mut visit.combat.launches);
    waiting.retain(|it| alive && (it.launch.on_its_own || running == Some(it.action_id)));
    waiting.sort_by_key(|it| it.at);
    let later = waiting.split_off(waiting.partition_point(|it| it.at <= now));
    for due in waiting {
        if running == Some(due.action_id) {
            follow(visit, due.at);
        }
        let template_id = visit.template_id();
        let cast = Cast {
            template_id,
            player_skill_id: due.skill_id,
            skill_info: catalog.combat.player_skill(template_id, due.skill_id),
            speed: due.speed,
        };
        let shot = Shot {
            action_id: due.action_id,
            base_mult: due.base_mult,
            aim: Aim {
                xyz: visit.location().1,
                ..due.aim
            },
            now: due.at,
        };
        launch_projectile(catalog, npcs, visit, due.launch, cast, shot, &mut frames)?;
    }
    visit.combat.launches.extend(later);
    Ok(frames)
}

/// Starts the flight of a projectile that strikes whom it meets (`S_START_USER_PROJECTILE` /
/// `S_END_USER_PROJECTILE`, e.g. Sorcerer Arcane Pulse) and schedules its impacts on the way.
fn schedule_user_slug(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    launch: SkillLaunch,
    cast: Cast<'_>,
    shot: Shot,
    frames: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    let Cast {
        template_id,
        skill_info,
        ..
    } = cast;
    let Shot {
        action_id,
        base_mult,
        aim,
        now: launch_at,
    } = shot;
    let flight = tera_assets::projectile_flight(template_id, launch.skill_id);
    let launch =
        flight
            .and_then(|flight| flight.course)
            .map_or(launch, |[speed, range, radius]| SkillLaunch {
                speed,
                range,
                radius,
                angle: 0.0,
                turn: 0.0,
                forward: false,
                ..launch
            });
    let launch = farther(catalog, visit, launch, skill_info);
    let (start, dir) = way_of(&launch, aim);
    let clear = clear_range(visit, &launch, start, dir);
    let end = ahead_of(start, dir, clear);
    let proj_id = next_projectile_id();
    let start_frame = S_START_USER_PROJECTILE {
        GameId: visit.game_id(),
        TemplateId: template_id as i32,
        Unk1: 0,
        Id: proj_id,
        SkillId: u64::from(launch.skill_id),
        X: start[0],
        Y: start[1],
        Z: start[2],
        DestX: end[0],
        DestY: end[1],
        DestZ: end[2],
        Speed: launch.speed,
        Distance: clear,
        Curve: false,
        ProjectileSpeed: 1.0,
    }
    .encode()?;
    visit.broadcast_space_except(&start_frame);
    frames.push(start_frame);
    let slug_info = catalog
        .combat
        .player_skill(template_id, launch.skill_id)
        .cloned();
    let impacts = || {
        let impacts = slug_info.iter().flat_map(|slug| &slug.impacts);
        impacts.enumerate().map(|(place, impact)| {
            let index = impact.targeting_index.map_or(place, |index| index as usize);
            (index, impact)
        })
    };
    let contact = impacts().find(|(_, impact)| !impact.second_hit);
    let slug_power = match (contact, &slug_info) {
        (Some((_, contact)), _) => contact.power,
        (None, Some(slug)) if slug.impacts.is_empty() => slug.total_atk.max(0.0),
        _ => 0.0,
    };
    let mut hit_spec = HitSpec::new(
        slug_info.as_ref().or(skill_info),
        slug_power,
        base_mult,
        // Its abnormalities have the times of the projectile, not of the cast.
        contact.map_or(0, |(_, impact)| impact.delay_ms.max(0) as u32),
    );
    if let Some((index, contact)) = contact {
        hit_spec = hit_spec.with_targeting(index);
        hit_spec.targeting_id = contact.targeting_id;
        hit_spec.reaction = contact.areas.iter().find_map(|area| area.reaction);
    }
    // Every projectile strikes for itself, also when a skill sends out several alike.
    if hit_spec.targeting_id == 0 {
        hit_spec.targeting_id = -1;
    }
    let returns = flight.is_some_and(|flight| flight.returns);
    let goes_off = flight.is_some_and(|flight| flight.bursts);
    let piercing = returns
        || !goes_off
            && contact
                .is_some_and(|(_, contact)| contact.areas.iter().any(|area| area.max_targets > 1));
    let max_targets = if piercing { 20 } else { 1 };
    // Ancient Binding only slows whom it meets.
    hit_spec.harmless = slug_info.as_ref().is_some_and(is_harmless);
    // A boomerang turns when its second targeting begins.
    let turns_ms = impacts()
        .filter(|_| returns)
        .map(|(_, impact)| impact.delay_ms.max(0) as u64)
        .filter(|&delay| delay > 0)
        .min();
    let range = turns_ms.map_or(launch.range, |turn| {
        (launch.speed * turn as f32 / 1000.0).min(launch.range)
    });
    let mut targets = npcs.lock().projectile_targets(
        visit.world_space(),
        &visit.visible_npcs,
        (start, dir),
        (range, launch.radius),
        usize::MAX,
    );
    let path = (range, launch.radius + PROJECTILE_BODY_ALLOWANCE);
    targets.extend(rivals::in_path(visit, (start, dir), path));
    if !launch.ignores_walls {
        let rivals = rivals::bodies(visit);
        let (zone, space, registry) = (visit.location().0, visit.world_space(), npcs.lock());
        targets.retain(|&(target, _)| {
            let body =
                rivals::body_of(&rivals, target).or_else(|| registry.hit_body(space, target));
            body.is_none_or(|body| {
                let [x, y, z] = body.center;
                crate::game::terrain::sees(zone, start, [x, y, z + body.height * 0.5])
            })
        });
    }
    targets.sort_by(|(_, a), (_, b)| a.total_cmp(b));
    targets.truncate(max_targets);
    let helps = slug_info
        .as_ref()
        .is_some_and(|slug| !slug.friendly.is_empty());
    // Holy Burst passes its enemies unharmed; only what bursts at its end hurts them.
    if helps && impacts().all(|(_, impact)| impact.power <= 0.0) {
        targets.clear();
    }
    // One that carries only a burst goes off around whom it meets.
    // Shara's Lash has no power, but puts to sleep.
    let brings = slug_info.as_ref().is_some_and(|slug| {
        let mut effects = slug.target_abnormalities.iter();
        effects.any(|effect| effect.second_hit)
    });
    let bursts: Vec<_> = impacts()
        .filter(|(_, impact)| impact.second_hit && slug_power <= 0.0)
        .filter(|(_, impact)| impact.power > 0.0 || brings)
        .collect();
    let bears = slug_power > 0.0
        || slug_info.as_ref().is_none_or(|slug| {
            slug.impacts.is_empty() && !hit_spec.harmless
                || slug
                    .target_abnormalities
                    .iter()
                    .any(|effect| !effect.second_hit)
        });
    // The way over a hill is not modelled: it goes on at least as far as whom it strikes.
    let furthest = targets.last().map_or(0.0, |&(_, flight)| flight);
    let mut end_delay_ms = (clear.max(furthest) / launch.speed.max(1.0) * 1000.0) as u64;
    let mut end_target = 0;
    let mut met_at = None;
    let mut scheduled = Vec::with_capacity(targets.len());
    let met = targets.len() as u32;
    for (nth, (target, flight)) in (0..).zip(targets) {
        let travel_ms = (flight / launch.speed.max(1.0) * 1000.0) as u64;
        let body = npcs.lock().npc_body(visit.world_space(), target);
        let (at, facing) = body.map_or_else(
            || (ahead_of(start, dir, flight), aim.heading),
            |(at, facing, _)| (at, facing),
        );
        if !piercing {
            end_delay_ms = travel_ms;
            end_target = target;
            met_at = Some(at);
        }
        let hit = PendingHit {
            due_at: launch_at + Duration::from_millis(travel_ms),
            action_id,
            skill_id: encode_action_skill_id(launch.skill_id),
            reach: Reach {
                areas: Arc::default(),
                range: flight + launch.radius + PROJECTILE_BODY_ALLOWANCE,
                angle: 360.0,
                max_targets: 1,
                explicit_only: true,
            },
            spec: HitSpec { nth, ..hit_spec },
            target,
            origin: Some(start),
            heading: None,
            launched_at: Some(launch_at),
            projectile: Some(proj_id),
        };
        for &(index, burst) in &bursts {
            let mut spec = HitSpec {
                power: burst.power,
                targeting_ms: burst.delay_ms.max(0) as u32,
                targeting_id: burst.targeting_id,
                second_hit: true,
                ..hit_spec
            }
            .with_targeting(index);
            spec.reaction = burst.areas.iter().find_map(|area| area.reaction);
            scheduled.push(PendingHit {
                due_at: hit.due_at + Duration::from_millis(burst.delay_ms.max(0) as u64),
                reach: Reach::authored(&burst.areas, Default::default()),
                spec,
                target: 0,
                origin: Some(at),
                heading: Some(facing),
                ..hit.clone()
            });
        }
        if let Some((_, contact)) = contact.filter(|_| goes_off && slug_power > 0.0) {
            scheduled.push(PendingHit {
                reach: Reach::authored(&contact.areas, Default::default()),
                target: 0,
                origin: Some(at),
                heading: Some(facing),
                ..hit
            });
            continue;
        }
        let Some(turn) = turns_ms else {
            if bears {
                scheduled.push(hit);
            }
            continue;
        };
        // Out and back again, each way with the strength of its own targeting.
        let back_ms = turn + turn.saturating_sub(travel_ms);
        for (index, impact) in impacts().filter(|(_, it)| !it.second_hit) {
            let returning = impact.delay_ms > 0;
            let at = if returning { back_ms } else { travel_ms };
            let mut spec = HitSpec {
                power: impact.power,
                targeting_ms: impact.delay_ms.max(0) as u32,
                targeting_id: impact.targeting_id,
                nth: if returning { met - 1 - nth } else { nth },
                ..hit_spec
            }
            .with_targeting(index);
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
    visit.combat.pending_hits.extend(scheduled);
    if helps {
        visit.combat.flying.push(support::Flying {
            skill_id: launch.skill_id,
            launch_at,
            lasts_ms: end_delay_ms,
            turns_ms,
            xyz: start,
            dir,
            speed: launch.speed,
            flown_ms: 0,
            reached: Default::default(),
        });
    }
    // An arrow that turns into a trap where it lands (Snare). What follows a hit starts where
    // the struck one stands, however high the shell flew (Obliteration).
    let end = || ahead_of(start, dir, end_delay_ms as f32 / 1000.0 * launch.speed);
    let landing = met_at.unwrap_or_else(end);
    let end_at = launch_at + Duration::from_millis(end_delay_ms);
    let children = slug_info.iter().flat_map(|skill| &skill.placements);
    // Arc Bomb and Iceberg leave their blast and another one like themselves, which goes on from
    // there. GF does not ship how far that one goes, so the blast comes where the first ends.
    let collides = |id| {
        let child = catalog.combat.player_skill(template_id, id);
        child.is_some_and(|child| child.collides)
    };
    let blasts = children
        .clone()
        .any(|child| child.at_end && !collides(child.skill_id));
    let goes_on = |id| blasts && collides(id);
    let left = children.filter(|child| child.at_end && !goes_on(child.skill_id));
    let left: Vec<_> = left.map(|child| child.skill_id).collect();
    // What a shot has to set off (Arcane Barrage, Snare) does not come by itself.
    let waits = slug_info.as_ref().is_some_and(|slug| slug.waits_for_shot);
    let waiting = waits.then(|| Waiting {
        projectile: proj_id,
        cast: action_id,
        start,
        dir,
        speed: launch.speed,
        heading: aim.heading,
        launch_at,
        leaves: left.clone(),
        ends_in_blast: flight.is_some_and(|flight| flight.ends_in_blast),
    });
    if !waits {
        let place = Place::Fixed(landing, aim.heading);
        visit.combat.placements.extend(
            left.into_iter()
                .map(|id| Placement::new(id, end_at, place, None).of_cast(action_id)),
        );
    }
    visit.combat.flights.push(Flight {
        end_at,
        end_frame,
        waiting,
    });
    Ok(())
}

/// How far above or below its caster a place may lie that a client picks: what a volley of the
/// Gunner looks for targets in.
const PICKED_HEIGHT: f32 = 250.0;

/// The place on the ground that the client has picked for `cast` (Bombardment, Divine Wrath): the
/// one end of its request, while the skill still runs that lets it choose. That skill also says
/// how far away it may be; a place farther off is drawn nearer.
fn picked_place(catalog: &RuntimeCatalog, visit: &Visit, cast: &SkillCast) -> Option<[f32; 3]> {
    let running = visit.combat.active_skill.as_ref()?;
    let choosing = catalog
        .combat
        .player_skill(visit.template_id(), skill_template(running.skill_id))?;
    let &[place] = &cast.shot_at.as_ref()?.ends[..] else {
        return None;
    };
    if choosing.next_skill_id != skill_template(cast.skill_id) {
        return None;
    }
    let (_, from) = visit.location();
    let (dx, dy) = (place[0] - from[0], place[1] - from[1]);
    let share = (choosing.attack_range / dx.hypot(dy).max(0.01)).min(1.0);
    Some([
        from[0] + dx * share,
        from[1] + dy * share,
        place[2].clamp(from[2] - PICKED_HEIGHT, from[2] + PICKED_HEIGHT),
    ])
}

pub(in crate::game::combat) async fn play_skill(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    mut cast: SkillCast,
) -> io::Result<Vec<Vec<u8>>> {
    let requested_skill_id = cast.skill_id;
    let mut frames = visit.settle_fall()?;
    visit.count_rest();
    // Nobody casts in the air, on a mount or fallen off it.
    if visit.airborne() || (!frames.is_empty() && visit.vitals().hp <= 0) {
        let refused = S_CANNOT_START_SKILL {
            SkillId: cast.skill_id,
        };
        frames.push(refused.encode()?);
        return Ok(frames);
    }
    // Asked first: the skill that let the client pick a place ends with this one.
    let picked = picked_place(&catalog, visit, &cast);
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
        debt,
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
    visit.carried_by_skill();
    frames.extend(reactions::replaced_by_skill(
        visit,
        skill_info.as_ref().is_some_and(|skill| skill.gets_up),
    )?);
    let template_id = visit.template_id();
    let (mut xyz, mut heading, mut dest) = resolve_cast_origin(visit, &cast);
    cancel_previous_skill(visit, template_id, &mut frames)?;
    let mut caught = false;
    // Backstab appears behind its target before the action starts (`S_INSTANT_MOVE`).
    if let Some((spot, facing)) = skill_info
        .as_ref()
        .filter(|skill| skill.catch_back)
        .and_then(|skill| {
            // Soul Reversal appears behind whom its cable holds.
            let marked = visit.combat.swap_mark.filter(|_| {
                tera_assets::place_swap(template_id)
                    .is_some_and(|swap| swap.behind.contains(&player_skill_id))
            });
            let target = marked.map_or(cast.target, |mark| mark.target);
            movement::plan_catch_back(&npcs, visit, skill, (xyz, heading), target)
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
        caught = true;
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
    if caught {
        visit.moved_by_server();
    }

    // Skills without attack power that only affect their caster (self buffs) keep the stance.
    let self_buff_only = skill_info.as_ref().is_some_and(|s| {
        s.self_abnormalities.iter().any(|effect| !effect.on_hit)
            && (s.is_non_damaging || s.total_atk <= 0.0)
            && s.launches.is_empty()
    });
    if !self_buff_only && !evasive {
        enter_combat_stance(visit, &mut frames)?;
    }

    let (infused, paid) =
        crate::handlers::noctenium::infuse(db.clone(), visit, player_skill_id).await?;
    frames.extend(paid);
    let starts = visit.combat.next_action_id.wrapping_add(1).max(1);
    visit.infuse_cast(starts, infused);
    let mut speed = visit.cast_speed(
        skill_info
            .as_ref()
            .map_or(&[], |skill| skill.categories.as_slice()),
    );
    if let Some(charge) = skill_info.as_ref().filter(|skill| skill.is_charge()) {
        speed += visit.charge_speed_bonus(&charge.categories);
    }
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
    let leap = picked
        .filter(|_| tera_assets::leaps_to_its_place(template_id, player_skill_id))
        .map(|place| {
            let zone = visit.location().0;
            crate::game::terrain::walk_reachable(zone, xyz, place, false).end
        });
    if let Some(end) = leap {
        let lasts = stage_delay_ms(&stage_durations, 0);
        motion = Motion::dash(xyz, end, lasts);
    }
    if cast.held_input {
        motion.wait_at(stage_durations.first().copied().unwrap_or(0).max(0) as f32);
    }
    // What the skill sends out flies to the crosshair, wherever the skill carries its caster.
    let crosshair = dest;
    let first_move = stage_moves.first().cloned().unwrap_or_default();
    let dest = leap.or(first_move.dest).unwrap_or(dest);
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
    let gain = std::mem::take(&mut visit.combat.next_shot_gain);
    if gain > 0.0 {
        visit.combat.overcharged_shot = (action_id, gain);
    }
    if let Some(mut debt) = debt {
        debt.action_id = action_id;
        visit.combat.debts.push(debt);
    }
    // Locks belong to the cast that fires at them.
    if !cast.targets.is_empty() {
        visit.combat.fired_locks.action_id = action_id;
    }
    visit.combat.locked_targets.clear();
    let block = skill_info
        .as_ref()
        .and_then(|skill| skill.defence)
        .filter(|block| !block.striking);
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
                let now = now_stage;
                crate::online::SkillHitWindow {
                    time: (now
                        + Duration::from_millis(scale_ms(window.start_ms as i32, speed) as u64))
                        ..(now
                            + Duration::from_millis(scale_ms(window.end_ms as i32, speed) as u64)),
                    exception_categories: window.exception_categories.clone(),
                }
            }),
    );
    let stance = skill_info
        .as_ref()
        .and_then(|skill| block_stance(&catalog, visit, skill, action_id));
    visit.set_block_stance(stance);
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
    if let Some(skill) = &skill_info
        && let Some(share) = tera_assets::own_resource(template_id, player_skill_id)
    {
        let (_, most) = visit.stamina();
        let more =
            catalog.passive_stamina_given_scale(&visit.active_passivity_ids(), &skill.categories);
        let given = (f64::from(most) * share * more).round() as i32;
        frames.extend(visit.change_stamina(given)?);
    }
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
    let action = (action_id, cast.skill_id);
    hooks::schedule(visit, action, now_stage, speed, cast.dest);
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

    motes::schedule(visit, player_skill_id, (action_id, speed), now_stage);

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
                    .of_cast(action_id)
                }),
        );
    }
    if let Some((place, skill)) = picked.zip(skill_info.as_ref()) {
        // What such a skill leaves lands at the time of its first strike.
        let strikes = skill.impacts.iter().filter(|impact| !impact.second_hit);
        let delay = strikes.map(|impact| impact.delay_ms).min().unwrap_or(0);
        let at = now_stage + Duration::from_millis(scale_ms(delay, speed).max(0) as u64);
        let left = skill.placements.iter().filter(|left| left.at_end);
        let left = left.map(|left| {
            let place = Place::Fixed(place, cast.heading);
            Placement::new(left.skill_id, at, place, Some((action_id, at))).of_cast(action_id)
        });
        visit.combat.placements.extend(left);
    }
    if skill_info.as_ref().is_some_and(|skill| skill.sets_off) {
        visit.combat.set_off(now_stage);
    }

    if let Some(skill) = skill_info.as_ref() {
        let action = (action_id, cast.skill_id);
        if !cast.held_input {
            support::schedule(visit, skill, action, now_stage, speed);
        } else if !skill.charge_stages.is_empty() {
            let passivities = visit.active_passivity_ids();
            let hp_scale = catalog
                .passive_skill_costs(&passivities, &skill.categories)
                .hp;
            let price = (free_mp, hp_scale);
            costs::schedule_stages(visit, skill, action_id, now_stage, speed, price);
            frames.extend(costs::tick(visit, now_stage)?);
            let helps = |area: &tera_datacenter::FriendlyArea| {
                area.side != tera_datacenter::FriendlySide::Caster
            };
            if skill.friendly.iter().any(helps) {
                support::schedule_stages(visit, skill, action, now_stage, speed);
            }
        }
    }
    let only_holds = cast.held_input && !skill_info.as_ref().is_some_and(strikes_while_held);
    if cast.held_input && !only_holds {
        // Its first strike comes at once and it has no cooldown: letting go and pressing again
        // before another skill could follow does not repeat it.
        visit.combat.guard_rests = Some(cancel_at);
    }
    // A held skill strikes at its own times when it has power (the guard of Counter); one that
    // charges up strikes when it is let go.
    let non_damaging =
        self_buff_only || only_holds || skill_info.as_ref().is_some_and(|s| s.is_non_damaging);
    if !non_damaging {
        let (base_mult, mut impacts) = build_cast_impacts(
            visit,
            template_id,
            player_skill_id,
            skill_info.as_ref(),
            speed,
        );
        let launches = skill_info
            .as_ref()
            .map_or(&[][..], |skill| skill.launches.as_slice());
        if puts_down || cast.held_input || !launches.is_empty() {
            impacts.retain(|impact| impact.spec.power > 0.0);
        }
        // Only locked targets are struck one by one; an area strikes whoever it touches.
        let mut hit_targets = cast.targets.clone();
        hit_targets.retain(|target| visit.combat.fired_locks.holds(Some(action_id), *target));
        if hit_targets.is_empty() {
            hit_targets.push(cast.target);
        }
        let aim = Aim {
            xyz,
            heading,
            dest: crosshair,
        };
        let (mut origin, mut launched_at) = (None, None);
        let now_tokio = tokio::time::Instant::now();
        for &launch in launches {
            let shot = Shot {
                action_id,
                base_mult,
                aim,
                now: now_tokio,
            };
            launch_projectile(
                &catalog,
                &npcs,
                visit,
                launch,
                cast_facts,
                shot,
                &mut frames,
            )?;
        }
        if let Some(mut projectile) = skill_info.as_ref().and_then(|s| s.projectile) {
            projectile.range += added_way(&catalog, visit, skill_info.as_ref());
            // A bullet projectile skill's area is its flight range around the caster, not an
            // explosion there: it hits the first NPC on its path, when it gets there.
            let first_delay = impacts
                .iter()
                .map(|impact| impact.delay_ms)
                .min()
                .unwrap_or(0);
            match aim_projectile(
                &npcs,
                visit,
                projectile,
                xyz,
                heading,
                crosshair,
                cast.target,
            ) {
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
        let shot = skill_info
            .as_ref()
            .and_then(|skill| skill.shot_leaves_ms)
            .filter(|_| launched_at.is_none());
        let mut impact_hits = Vec::new();
        // An arrow has flown as far as its target stands from where it left.
        let shot_from = |leaves: Duration| {
            let active = visit.combat.active_skill.as_ref();
            let place = active.and_then(|active| active.motion.place(leaves));
            place.unwrap_or(xyz)
        };
        for mut impact in impacts {
            let area = impact.reach.areas.iter().find(|area| area.is_aimed());
            // A shot at locked targets strikes those and nobody whom a request names besides.
            let named = area
                .filter(|_| !is_shot && (shot.is_some() || cast.targets.is_empty()))
                .copied();
            let Some(area) = named else {
                // Locks strike as many targets as the area allows.
                let struck = hit_targets.iter().take(impact.reach.max_targets.max(1));
                impact_hits
                    .extend(struck.map(|&target| (impact.clone(), target, origin, launched_at)));
                continue;
            };
            // Once the arrow has left it lands, whatever its archer does next. A grip or a stab
            // from behind reaches its target as directly, but ends with its action.
            let leaves =
                shot.map(|ms| Duration::from_millis(scale_ms(ms as i32, speed).max(0) as u64));
            impact.reach.areas = Arc::default();
            impact.reach.explicit_only = true;
            let from = leaves.map(shot_from);
            let leaves = leaves.map(|leaves| now_tokio + leaves);
            impact_hits.extend(
                (0..)
                    .zip(shot_targets(&npcs, visit, &area, aim, &cast))
                    .map(|(nth, target)| {
                        let mut impact = impact.clone();
                        impact.spec.nth = nth;
                        (impact, target, from, leaves)
                    }),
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
                    projectile: None,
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
                            cast: None,
                            projectile: None,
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
