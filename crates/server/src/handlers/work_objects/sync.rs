// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::pin::Pin;

type Synced<'a> = Pin<Box<dyn Future<Output = io::Result<Vec<Vec<u8>>>> + Send + 'a>>;

/// Finishes tasks that need no action, and shows the work objects and movies of the others. A
/// finished task leads back here for the next one, hence the box.
pub fn sync(db: Database, catalog: Arc<RuntimeCatalog>, visit: &mut Visit) -> Synced<'_> {
    Box::pin(sync_tasks(db, catalog, visit))
}

async fn sync_tasks(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let mut frames = Vec::new();
    let mut teleported = false;

    let rows = quests::cached_journal(db.clone(), visit).await?;

    // What the character learned before a task asks for it counts at once.
    let active = rows.iter().filter(|row| !row.completed && row.step > 0);
    let tasks = active.filter_map(|row| catalog.quest(row.id)?.task(row.step));
    let lessons: Vec<u32> = tasks.flat_map(|task| task.lessons()).collect();
    if !lessons.is_empty() {
        let known = quests::skills::known_lessons(db.clone(), &catalog, visit, lessons).await?;
        let credits = move |_, task: &tera_datacenter::JournalTask| {
            let credits = known.iter().map(|&id| task.learned_skill_credits(id));
            credits.flatten().collect()
        };
        let credited = quests::credit_objectives(db.clone(), catalog.clone(), visit, credits);
        let credited = credited.await?;
        // The next task of the quest went through all of this already.
        if !credited.is_empty() {
            return Ok(credited);
        }
    }

    // 1. Handle automatic Teleport (kind == 10) tasks first.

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
                    ..Default::default()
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
    // What the quest gave before and its active task takes: lost ones come back, also those a
    // character never got because hunts did not hand them out before.
    let recover_items: Vec<_> = rows
        .iter()
        .filter(|row| !row.completed && row.step > 0)
        .filter_map(|row| {
            let quest = catalog.quest(row.id)?;
            Some((quest, quest.task(row.step)?))
        })
        .flat_map(|(quest, task)| {
            let due = quest.items_due(task.id).into_iter();
            due.map(|item| (item.item_id, item.amount))
                .filter_map(|item| {
                    quests::recovery::lost(&catalog, (quest.quest_id, task.id), item)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let (_, restored) =
        quests::recovery::restore(db.clone(), catalog.clone(), visit, recover_items).await?;
    frames.extend(restored);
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
    // These objects are placed permanently in their territory, so every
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

    for door in catalog.doors(zone) {
        let open = door.quest_id == 0 || rows.iter().any(|row| row.id == door.quest_id);
        let position = door.locations[0];
        desired.push((door, position, open));
    }

    reconcile_visibility(visit, &catalog, desired, &mut frames)?;
    Ok(frames)
}
