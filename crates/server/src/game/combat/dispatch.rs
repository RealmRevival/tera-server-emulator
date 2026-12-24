// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

/// Starts a skill the client asked for, if the character has it. A skill that fires at locked
/// targets starts from its lock-on skill, which picked and pays for them. Without any it strikes
/// nobody (`useCollected` in the client data), so it only starts for what it gives its caster.
async fn start_requested(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    mut cast: SkillCast,
) -> io::Result<Vec<Vec<u8>>> {
    let skill = skill_template(cast.skill_id);
    let is_shot = catalog.combat.is_lock_on_shot(visit.template_id(), skill);
    let fires = || {
        let shot = catalog.combat.player_skill(visit.template_id(), skill);
        visit.locks_on_for(&catalog, Some(skill))
            && (cast
                .targets
                .iter()
                .any(|&id| visit.combat.has_fired_lock(id))
                || shot.is_some_and(gives_its_caster))
    };
    let mut allowed = !(is_shot && !fires())
        && crate::quests::skills::may_start(db.clone(), &catalog, visit, skill).await?;
    if allowed && !is_shot && !visit.is_button(&catalog, skill) {
        match opened_by(&catalog, visit, skill) {
            Some(button) => cast.button = Some(button),
            None => allowed = false,
        }
    }
    if !allowed {
        let refused = S_CANNOT_START_SKILL {
            SkillId: cast.skill_id,
        };
        return Ok(vec![refused.encode()?]);
    }
    play_skill(db, catalog, npcs, visit, cast).await
}

/// Whether a skill gives something to its caster, whomever else it reaches.
fn gives_its_caster(skill: &tera_datacenter::PlayerSkill) -> bool {
    let mut areas = skill.friendly.iter();
    skill.self_abnormalities.iter().any(|effect| !effect.on_hit)
        || areas.any(|area| area.side == tera_datacenter::FriendlySide::Caster)
}

/// What the crosshair of a request to shoot found.
fn crosshair(
    visit: &Visit,
    named: impl Iterator<Item = u64>,
    endpoints: &[SkillEndpoint],
) -> Crosshair {
    Crosshair {
        targets: others(visit, named),
        ends: endpoints
            .iter()
            .map(|end| [end.X, end.Y, end.Z])
            .filter(|&end| is_valid_coord(end))
            .collect(),
    }
}

/// The targets a request names, without the caster and without repeats.
fn others(visit: &Visit, named: impl Iterator<Item = u64>) -> Vec<u64> {
    let mut seen = HashSet::new();
    named
        .filter(|&id| id != 0 && id != visit.game_id() && seen.insert(id))
        .collect()
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: WorldNpcs,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    match code {
        opcode::C_SET_TARGET_INFO => {
            let req = C_SET_TARGET_INFO::decode(packet)?;
            target_bars::select(&npcs, visit, req.Target)
        }
        opcode::C_REQUEST_BOSS_GAGE_INFO => {
            let req = C_REQUEST_BOSS_GAGE_INFO::decode(packet)?;
            if !visit.visible_npcs.contains(&req.GameId) {
                return Ok(Vec::new());
            }
            let space = visit.world_space();
            let npcs = npcs.lock();
            let (Some((hp, max_hp, _)), Some(key)) = (
                npcs.npc_hp(space, req.GameId),
                npcs.npc_key(space, req.GameId),
            ) else {
                return Ok(Vec::new());
            };
            visit.combat.boss_gauges.insert(req.GameId);
            let mut frames = vec![
                S_BOSS_GAGE_INFO {
                    GameId: req.GameId,
                    HuntingZoneId: u32::from(key.hunting_zone_id),
                    TemplateId: key.template_id,
                    Target: npcs.npc_target_game_id(space, req.GameId),
                    CurHp: hp,
                    MaxHp: max_hp,
                    Unk3: 1,
                    ..Default::default()
                }
                .encode()?,
            ];
            if let Some(frame) = boss_gauge_stack(req.GameId, key, hp, max_hp)? {
                frames.push(frame);
            }
            Ok(frames)
        }
        opcode::C_CAN_LOCKON_TARGET => handle_lockon(&catalog, npcs, visit, packet),
        opcode::C_CANCEL_LOCKON_TARGET => {
            let req = C_CANCEL_LOCKON_TARGET::decode(packet)?;
            visit.combat.locked_targets.retain(|&id| id != req.Target);
            Ok(Vec::new())
        }
        opcode::C_TRY_LOOT_DROPITEM => handle_loot(db, catalog, npcs, visit, packet).await,
        opcode::C_REVIVE_NOW => handle_revive(db, catalog, &npcs, visit, packet).await,
        opcode::C_CANCEL_DUNGEON_RETRY => crate::retry::decline(visit),
        opcode::C_CANCEL_REVIVE => {
            C_CANCEL_REVIVE::decode(packet)?;
            if visit.vitals().hp > 0 {
                return Ok(Vec::new());
            }
            // The offer is gone; the time until the character revives on its own goes on.
            visit.take_resurrection();
            if visit.in_battleground() {
                return Ok(Vec::new());
            }
            Ok(vec![visit.death_window().encode()?])
        }
        opcode::C_REQUEST_ABNORMALITY_TOOLTIP_VALUE => {
            let request = C_REQUEST_ABNORMALITY_TOOLTIP_VALUE::decode(packet)?;
            if !visit.can_inspect_abnormality(request.Target, request.Id) {
                return Ok(Vec::new());
            }
            let values = catalog
                .abnormality_tooltip_values(request.Id)
                .iter()
                .map(|entry| AbnormalityValue {
                    Type: entry.effect_type,
                    Value: entry.value,
                })
                .collect();
            Ok(vec![
                S_ABNORMALITY_TOOLTIP_VALUE {
                    Target: request.Target,
                    Id: request.Id,
                    Values: values,
                }
                .encode()?,
            ])
        }
        opcode::C_CANCEL_SKILL => handle_cancel_skill(visit, packet),
        opcode::C_NOTIFY_LOCATION_IN_ACTION | opcode::C_NOTIFY_LOCATION_IN_DASH => {
            handle_action_location(visit, packet)
        }
        opcode::C_START_SKILL => {
            let req = C_START_SKILL::decode(packet)?;
            let raw_skill_id = skill_template(req.SkillId);
            if let Some(vehicle_id) = catalog.items.vehicle_for_skill(raw_skill_id) {
                if visit.vitals().hp <= 0 || visit.combat.in_combat || visit.reacting().is_some() {
                    return Ok(Vec::new());
                }
                let owner = visit.character().Id;
                let known = with_database(db.clone(), move |store| {
                    Ok(store
                        .learned_skills(owner)
                        .map_err(io::Error::other)?
                        .contains(&u64::from(raw_skill_id)))
                })
                .await?;
                if !known {
                    return Ok(Vec::new());
                }
                if !visit.rides(raw_skill_id) && !visit.may_ride() {
                    return crate::world::wings::riding_forbidden();
                }
                let target_mount = if visit.rides(raw_skill_id) {
                    0
                } else {
                    vehicle_id
                };
                return visit.set_mount(target_mount, raw_skill_id);
            }
            start_requested(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    button: None,
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: req.Moving,
                    dest: [req.DestX, req.DestY, req.DestZ],
                    target: req.Target,
                    held_input: false,
                    targets: Vec::new(),
                    shot_at: None,
                },
            )
            .await
        }
        opcode::C_START_INSTANCE_SKILL => {
            let req = C_START_INSTANCE_SKILL::decode(packet)?;
            let named = req.Targets.iter().map(|target| target.GameId);
            let shot_at = crosshair(visit, named, &req.Endpoints);
            let target = shot_at.targets.first().copied().unwrap_or(0);
            let dest = shot_at.ends.first().copied();
            let dest = dest.unwrap_or([req.X, req.Y, req.Z]);
            start_requested(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    button: None,
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest,
                    target,
                    held_input: false,
                    targets: Vec::new(),
                    shot_at: Some(shot_at),
                },
            )
            .await
        }
        opcode::C_START_INSTANCE_SKILL_EX => {
            let req = C_START_INSTANCE_SKILL_EX::decode(packet)?;
            start_requested(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    button: None,
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest: [req.DestX, req.DestY, req.DestZ],
                    target: 0,
                    held_input: false,
                    targets: Vec::new(),
                    shot_at: None,
                },
            )
            .await
        }
        opcode::C_START_COMBO_INSTANT_SKILL => {
            let req = C_START_COMBO_INSTANT_SKILL::decode(packet)?;
            let named = req.Targets.iter().map(|target| target.GameId);
            let shot_at = crosshair(visit, named, &req.Endpoints);
            let target = shot_at.targets.first().copied().unwrap_or(0);
            let dest = shot_at.ends.first().copied();
            let dest = dest.unwrap_or([req.X, req.Y, req.Z]);
            start_requested(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    button: None,
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest,
                    target,
                    held_input: false,
                    targets: Vec::new(),
                    shot_at: Some(shot_at),
                },
            )
            .await
        }
        opcode::C_START_TARGETED_SKILL => {
            let req = C_START_TARGETED_SKILL::decode(packet)?;
            // Fire a lock-on skill at the targets accepted during lock-on. The locks belong to
            // the skill that collects targets for this one, and only while it runs.
            let mut locked = std::mem::take(&mut visit.combat.locked_targets);
            if !visit.locks_on_for(&catalog, Some(skill_template(req.SkillId))) {
                locked.clear();
            }
            let named = req.Targets.iter().map(|target| target.GameId);
            let mut targets = others(visit, named);
            targets.retain(|id| locked.is_empty() || locked.contains(id));
            let fired = targets.iter().filter(|target| locked.contains(target));
            visit.combat.fired_locks = FiredLocks {
                action_id: 0,
                targets: fired.copied().collect(),
            };
            let target = targets.first().copied().unwrap_or(0);
            start_requested(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    button: None,
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest: [req.DestX, req.DestY, req.DestZ],
                    target,
                    held_input: false,
                    targets,
                    shot_at: None,
                },
            )
            .await
        }
        opcode::C_PRESS_SKILL => {
            if packet.len() < 35 {
                return Ok(Vec::new());
            }
            let req = C_PRESS_SKILL::decode(packet)?;
            if !req.Press {
                return handle_release_press_skill(db, catalog, npcs, visit, &req).await;
            }
            start_requested(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    button: None,
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest: [req.X, req.Y, req.Z],
                    target: 0,
                    held_input: true,
                    targets: Vec::new(),
                    shot_at: None,
                },
            )
            .await
        }
        opcode::C_NOTIMELINE_SKILL => {
            let skill_id = if packet.len() >= 20 {
                u64::read(packet, &mut Cursor::at(packet, 12))?
            } else {
                C_NOTIMELINE_SKILL::decode(packet)?.SkillId
            };
            let (_, xyz) = visit.location();
            let heading = visit.heading();
            start_requested(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    button: None,
                    skill_id,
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
            .await
        }
        _ => Ok(Vec::new()),
    }
}
