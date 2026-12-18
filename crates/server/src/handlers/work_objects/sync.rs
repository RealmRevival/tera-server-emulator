// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub async fn sync(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let mut frames = Vec::new();
    let mut teleported = false;

    // 1. Handle automatic Teleport (kind == 10) tasks first.
    let rows = quests::cached_journal(db.clone(), visit).await?;

    for row in rows.iter().filter(|r| !r.completed && r.step > 0) {
        let Some(quest) = catalog.quest(row.id) else {
            continue;
        };
        let Some(task) = quest.task(row.step) else {
            continue;
        };
        if task.kind() != tera_datacenter::TaskKind::Teleport {
            continue;
        }
        let Some(dest) = task.destination else {
            if visit
                .work_objects
                .blocked_teleports
                .insert((row.id, task.id))
            {
                visit.fallback_usage.record(Fallback::QuestTeleport {
                    quest_id: row.id,
                    task_id: task.id,
                    reason: TravelReason::MissingDestination,
                });
            }
            continue;
        };
        let heading = task.arrival_heading.unwrap_or(visit.heading());
        let quest_id = row.id;
        let expected_step = task.id;
        let class = visit.character().Class;
        let rules = catalog.clone();
        let progress = with_database(db.clone(), move |store| {
            quests::engine::run(
                store,
                &rules,
                owner,
                class,
                quests::engine::Scope {
                    only: Some((quest_id, expected_step)),
                    item: None,
                },
                |_, _| {
                    Ok(Some(quests::engine::Finish {
                        effects: QuestEffects {
                            travel: Some(QuestTravel {
                                zone: dest.zone_id,
                                xyz: [dest.x, dest.y, dest.z],
                                heading,
                            }),
                            ..Default::default()
                        },
                        ..Default::default()
                    }))
                },
            )
        })
        .await?;
        if !progress.is_empty() {
            if task.arrival_heading.is_none() {
                visit.fallback_usage.record(Fallback::QuestTeleport {
                    quest_id,
                    task_id: expected_step,
                    reason: TravelReason::RetainedHeading,
                });
            }
            let (advanced, counted) = progress.journal_changes();
            frames.extend(
                progress
                    .publish_awards(db.clone(), catalog.clone(), visit)
                    .await?,
            );
            frames.extend(
                journal::changed(db.clone(), catalog.clone(), visit, advanced, counted).await?,
            );
            frames.extend(visit.teleport_to(dest.zone_id, [dest.x, dest.y, dest.z], heading)?);
            teleported = true;
            break;
        }
    }
    if teleported {
        return Ok(frames);
    }

    // No teleport advanced the journal, so `rows` is still current for visible WorkObjects
    // (kind == 3) and Movie triggers (kind == 9).

    let (zone, _) = visit.location();
    let recover_items: Vec<_> = rows
        .iter()
        .filter(|row| !row.completed && row.step > 0)
        .filter_map(|row| {
            let quest = catalog.quest(row.id)?;
            Some((quest, quest.task(row.step)?))
        })
        .flat_map(|(quest, task)| {
            quest
                .starting_items
                .iter()
                .filter(move |item| !task.use_item_credits(item.item_id).is_empty())
                .map(move |item| tera_database::QuestRecovery {
                    quest: quest.quest_id,
                    step: task.id,
                    item: item.item_id,
                    amount: item.amount,
                })
        })
        .collect();
    if !recover_items.is_empty() {
        let slots = with_database(db.clone(), move |store| {
            let before = inventory::bag_snapshot(store, owner)?;
            if !store
                .restore_quest_items(owner, &recover_items)
                .map_err(io::Error::other)?
            {
                return Ok(Vec::new());
            }
            Ok(inventory::changed_slots(
                &before,
                &inventory::bag_snapshot(store, owner)?,
            ))
        })
        .await?;
        if let Some(update) = inventory::changed_slot_frame(slots)? {
            frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
            frames.push(update);
        }
    }
    // (template, position, interactive). Objects of an active work task are interactive.
    let mut desired: Vec<(QuestWorkObject, QuestPosition, bool)> = Vec::new();
    for row in rows.iter().filter(|r| !r.completed && r.step > 0) {
        let Some(quest) = catalog.quest(row.id) else {
            continue;
        };
        let Some(task) = quest.task(row.step) else {
            continue;
        };
        if task.kind() == tera_datacenter::TaskKind::WorkObject {
            for work_id in task.work_object_ids() {
                if let Some(work) = catalog.work_object(work_id)
                    && work.quest_id == row.id
                    && task.id >= work.first_task
                    && task.id <= work.last_task
                {
                    for &pos in work.locations.iter().filter(|p| p.zone_id == zone) {
                        desired.push((work.clone(), pos, true));
                    }
                }
            }
        } else if task.kind() == tera_datacenter::TaskKind::Movie
            && task.movie_id > 0
            && visit.work_objects.playing_movies.insert((row.id, task.id))
        {
            frames.push(
                S_PLAY_MOVIE {
                    Movie: task.movie_id,
                }
                .encode()?,
            );
        }
    }
    // The historical server places these objects permanently in their territory, so every
    // player sees them; only the quest decides whether they can be used. Objects that despawn
    // after their work keep following the task window.
    for work in catalog
        .work_objects()
        .filter(|work| work.stays_after_work())
    {
        for &pos in work.locations.iter().filter(|p| p.zone_id == zone) {
            if !desired
                .iter()
                .any(|(t, p, _)| t.template_id == work.template_id && *p == pos)
            {
                desired.push((work.clone(), pos, false));
            }
        }
    }

    reconcile_visibility(visit, &catalog, desired, &mut frames)?;
    Ok(frames)
}
