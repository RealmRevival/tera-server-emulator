// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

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
            let space = visit.world_space();
            let Some(info) = npcs.lock().npc_target_info(space, req.Target) else {
                return Ok(Vec::new());
            };
            let hp_ratio = if info.max_hp > 0 {
                (info.hp as f32 / info.max_hp as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let abnormalities = info
                .abnormalities
                .into_iter()
                .map(|(id, duration)| TargetAbnormalityEntry {
                    Id: id,
                    Duration: duration,
                    Stacks: 1,
                })
                .collect();
            Ok(vec![
                S_TARGET_INFO {
                    Abnormalities: abnormalities,
                    GameId: req.Target,
                    HpRatio: hp_ratio,
                    Level: info.level,
                    ..Default::default()
                }
                .encode()?,
                S_SHOW_HP {
                    GameId: req.Target,
                    CurHp: info.hp,
                    MaxHp: info.max_hp,
                    Enemy: info.enemy,
                    ..Default::default()
                }
                .encode()?,
            ])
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
        opcode::C_CAN_LOCKON_TARGET => handle_lockon(npcs, visit, packet),
        opcode::C_CANCEL_LOCKON_TARGET => {
            let req = C_CANCEL_LOCKON_TARGET::decode(packet)?;
            visit.combat.locked_targets.retain(|&id| id != req.Target);
            Ok(Vec::new())
        }
        opcode::C_TRY_LOOT_DROPITEM => handle_loot(db, catalog, npcs, visit, packet).await,
        opcode::C_REVIVE_NOW => handle_revive(db, catalog, visit, packet).await,
        opcode::C_CANCEL_REVIVE => {
            C_CANCEL_REVIVE::decode(packet)?;
            if visit.vitals().hp > 0 {
                return Ok(Vec::new());
            }
            Ok(vec![S_SHOW_DEAD_UI::default().encode()?])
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
            let raw_skill_id = (req.SkillId & 0x0FFF_FFFF) as u32;
            if let Some(vehicle_id) = catalog.items.vehicle_for_skill(raw_skill_id) {
                if visit.vitals().hp <= 0 || visit.combat.in_combat {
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
                let target_mount = if visit.mount_id == vehicle_id {
                    0
                } else {
                    vehicle_id
                };
                let mut frames = visit.set_mount(target_mount, raw_skill_id)?;
                frames.push(visit.build_stat_update().encode()?);
                return Ok(frames);
            }
            play_skill(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: req.Moving,
                    dest: [req.DestX, req.DestY, req.DestZ],
                    target: req.Target,
                    held_input: false,
                    targets: Vec::new(),
                },
            )
            .await
        }
        opcode::C_START_INSTANCE_SKILL => {
            let req = C_START_INSTANCE_SKILL::decode(packet)?;
            let target = req
                .Targets
                .iter()
                .find(|t| t.GameId != 0 && t.GameId != visit.game_id())
                .map_or(0, |t| t.GameId);
            let dest = req
                .Endpoints
                .iter()
                .find(|p| is_valid_coord([p.X, p.Y, p.Z]))
                .map_or([req.X, req.Y, req.Z], |p| [p.X, p.Y, p.Z]);
            play_skill(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest,
                    target,
                    held_input: false,
                    targets: Vec::new(),
                },
            )
            .await
        }
        opcode::C_START_INSTANCE_SKILL_EX => {
            let req = C_START_INSTANCE_SKILL_EX::decode(packet)?;
            play_skill(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest: [req.DestX, req.DestY, req.DestZ],
                    target: 0,
                    held_input: false,
                    targets: Vec::new(),
                },
            )
            .await
        }
        opcode::C_START_COMBO_INSTANT_SKILL => {
            let req = C_START_COMBO_INSTANT_SKILL::decode(packet)?;
            let target = req
                .Targets
                .iter()
                .find(|t| t.GameId != 0 && t.GameId != visit.game_id())
                .map_or(0, |t| t.GameId);
            let dest = req
                .Endpoints
                .iter()
                .find(|p| is_valid_coord([p.X, p.Y, p.Z]))
                .map_or([req.X, req.Y, req.Z], |p| [p.X, p.Y, p.Z]);
            play_skill(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest,
                    target,
                    held_input: false,
                    targets: Vec::new(),
                },
            )
            .await
        }
        opcode::C_START_TARGETED_SKILL => {
            let req = C_START_TARGETED_SKILL::decode(packet)?;
            // The historical server fires a lock-on skill at the targets it accepted.
            let locked = std::mem::take(&mut visit.combat.locked_targets);
            let mut targets: Vec<u64> = req
                .Targets
                .iter()
                .map(|t| t.GameId)
                .filter(|id| *id != 0 && (locked.is_empty() || locked.contains(id)))
                .collect();
            targets.dedup();
            visit.combat.fired_locks = if locked.is_empty() {
                HashSet::new()
            } else {
                targets.iter().copied().collect()
            };
            let target = targets.first().copied().unwrap_or(0);
            play_skill(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest: [req.DestX, req.DestY, req.DestZ],
                    target,
                    held_input: false,
                    targets,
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
            play_skill(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    skill_id: req.SkillId,
                    xyz: [req.X, req.Y, req.Z],
                    heading: req.Heading,
                    moving: false,
                    dest: [req.X, req.Y, req.Z],
                    target: 0,
                    held_input: true,
                    targets: Vec::new(),
                },
            )
            .await
        }
        opcode::C_NOTIMELINE_SKILL => {
            let skill_id = if packet.len() >= 20 {
                u64::read(packet, &mut 12)?
            } else {
                C_NOTIMELINE_SKILL::decode(packet)?.SkillId
            };
            let (_, xyz) = visit.location();
            let heading = visit.heading();
            play_skill(
                db,
                catalog,
                npcs,
                visit,
                SkillCast {
                    skill_id,
                    xyz,
                    heading,
                    moving: false,
                    dest: xyz,
                    target: 0,
                    held_input: false,
                    targets: Vec::new(),
                },
            )
            .await
        }
        _ => Ok(Vec::new()),
    }
}
