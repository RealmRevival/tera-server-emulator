// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let now = Instant::now();
    if visit
        .work_objects
        .pending_teleport
        .as_ref()
        .is_some_and(|pending| pending.deadline <= now)
    {
        let pending = visit.work_objects.pending_teleport.take().unwrap();
        return visit.teleport_to(pending.zone_id, pending.xyz, pending.heading);
    }
    if visit
        .work_objects
        .active
        .as_ref()
        .is_none_or(|active| active.deadline > now)
    {
        return Ok(Vec::new());
    }
    let Some(active) = visit.work_objects.active.take() else {
        return Ok(Vec::new());
    };
    let (zone, _) = visit.location();
    let user = visit.game_id();
    let Some(index) = visit
        .work_objects
        .visible
        .iter()
        .position(|w| w.game_id == active.game_id)
    else {
        return Ok(Vec::new());
    };
    let (template, position) = {
        let work = &mut visit.work_objects.visible[index];
        work.in_use = false;
        (work.template.clone(), work.position)
    };
    let can_finish = visit.vitals().hp > 0 && zone == position.zone_id;
    let mut frames = vec![
        S_PREPARE_DONE_WORKOBJECT {
            User: user,
            WorkObject: active.game_id,
            Success: can_finish,
        }
        .encode()?,
    ];
    if template.social_motion_id > 0 {
        frames.push(S_SOCIAL_CANCEL { Target: user }.encode()?);
    }
    if can_finish {
        npcs.lock()
            .work_object_used(visit.world_space(), template.template_id as u32);
        if template.end_script_id > 0 {
            frames.push(
                S_START_ACTION_SCRIPT {
                    GameId: active.game_id,
                    ScriptId: template.end_script_id,
                    ..Default::default()
                }
                .encode()?,
            );
        }
        // A door serves no task: it only takes the player through.
        if tera_assets::doors()
            .iter()
            .any(|door| door.template_id == template.template_id)
            && let Some(dest) = template.destination
        {
            // Whoever is not let in need not go through.
            let refusal =
                crate::dungeons::refusal(db.clone(), &catalog, npcs, visit, dest.zone_id).await?;
            if let Some(refusal) = refusal {
                frames.extend(refusal);
                return Ok(frames);
            }
            frames.push(
                S_START_ACTION_SCRIPT {
                    GameId: visit.game_id(),
                    ScriptId: template.departure_script_id,
                    ..Default::default()
                }
                .encode()?,
            );
            let heading = visit.heading();
            visit.work_objects.schedule_departure(
                template.departure_script_ms,
                dest.zone_id,
                [dest.x, dest.y, dest.z],
                heading,
            );
            return Ok(frames);
        }
        let owner = visit.character().Id;
        let rules = catalog.clone();
        let work_id = template.template_id;
        let quest_id = template.quest_id;
        let grant_items = template.grant_items.clone();
        let dest = template.destination;
        let heading = template.teleport_heading.unwrap_or(visit.heading());
        let class = visit.character().Class;
        let progress = with_database(db.clone(), move |store| {
            quests::engine::run(
                store,
                &rules,
                owner,
                class,
                quests::engine::Scope::default(),
                |row, task| {
                    let credits = task.work_object_credits(work_id);
                    if row.id != quest_id || credits.is_empty() {
                        return Ok(None);
                    }
                    let items = grant_items
                        .iter()
                        .filter(|i| i.item_id != 0 && i.amount > 0)
                        .map(|i| QuestItemChange {
                            item: i.item_id,
                            amount: i.amount,
                            mode: tera_database::QuestItemMode::Exact,
                        })
                        .collect();
                    let travel = dest.map(|d| QuestTravel {
                        zone: d.zone_id,
                        xyz: [d.x, d.y, d.z],
                        heading,
                    });
                    Ok(Some(quests::engine::Finish {
                        credits,
                        effects: QuestEffects {
                            items,
                            travel,
                            ..Default::default()
                        },
                        // A teleporting object ends the quest's tasks here.
                        complete_last: dest.is_some(),
                        ..Default::default()
                    }))
                },
            )
        })
        .await?;
        let changed = !progress.is_empty();
        let travelled = progress.travelled;
        let (advanced, counted) = progress.journal_changes();
        frames.extend(
            progress
                .publish_awards(db.clone(), catalog.clone(), visit)
                .await?,
        );
        if changed {
            frames.extend(apply_outcome(&catalog, npcs, visit, &template, position)?);
            let reason = match (dest, template.teleport_heading, travelled) {
                (Some(_), None, true) => Some(TravelReason::RetainedHeading),
                (None, _, _) if template.teleport_id > 0 => Some(TravelReason::MissingDestination),
                _ => None,
            };
            if let Some(reason) = reason {
                visit.fallback_usage.record(Fallback::WorkObjectTeleport {
                    quest_id: template.quest_id,
                    work_object_id: work_id,
                    teleport_id: template.teleport_id,
                    reason,
                });
            }
            frames.extend(
                journal::changed(db.clone(), catalog.clone(), visit, advanced, counted).await?,
            );
            frames.extend(dialog::refresh_markers(db.clone(), catalog.clone(), visit).await?);
            if travelled && let Some(dest) = dest {
                if template.departure_script_id > 0 {
                    // Clear the interaction marker and phased arrow NPC before the departure
                    // script starts so the player sees them vanish before loading (#42), while
                    // keeping story scene actors visible (#21).
                    frames.extend(sync(db.clone(), catalog, visit).await?);
                    frames.extend(dialog::despawn_hidden_markers(db, npcs, visit).await?);
                    frames.push(
                        S_START_ACTION_SCRIPT {
                            GameId: visit.game_id(),
                            ScriptId: template.departure_script_id,
                            ..Default::default()
                        }
                        .encode()?,
                    );
                    if template.departure_script_ms == 0 {
                        visit.fallback_usage.record(Fallback::WorkObjectTeleport {
                            quest_id: template.quest_id,
                            work_object_id: work_id,
                            teleport_id: template.teleport_id,
                            reason: TravelReason::MissingScriptLength,
                        });
                    }
                    visit.work_objects.schedule_departure(
                        template.departure_script_ms,
                        dest.zone_id,
                        [dest.x, dest.y, dest.z],
                        heading,
                    );
                    return Ok(frames);
                }
                frames.extend(visit.teleport_to(
                    dest.zone_id,
                    [dest.x, dest.y, dest.z],
                    heading,
                )?);
                return Ok(frames);
            }
            frames.extend(sync(db, catalog, visit).await?);
        }
    }
    if visit
        .work_objects
        .visible
        .iter()
        .any(|w| w.game_id == active.game_id && w.available)
    {
        frames.push(
            S_SET_WORKOBJECT {
                GameId: active.game_id,
                State: WORK_READY,
            }
            .encode()?,
        );
    }
    Ok(frames)
}
