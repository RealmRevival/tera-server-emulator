// SPDX-License-Identifier: AGPL-3.0-only
pub mod effects;
pub mod journal;

use std::{io, sync::Arc};

use tera_database::SavedQuest;
use tera_datacenter::{JournalTask, RuntimeCatalog};

use crate::{
    dialog, gathering, inventory,
    npcs::WorldNpcs,
    persistence::{Database, with_database},
    quests::effects::{StepAwards, step_transition},
    world::Visit,
};

/// Reads the player's quest journal through the blocking database pool.
pub async fn load_journal(db: Database, owner: i32) -> io::Result<Vec<SavedQuest>> {
    with_database(db, move |store| {
        store.quest_journal(owner).map_err(io::Error::other)
    })
    .await
}

/// Resends the quest-dependent world a player sees, from a single journal read: NPC quest
/// markers (when `markers` is set), quest collection nodes, then nearby world NPCs.
pub async fn sync_world(
    db: Database,
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    markers: bool,
) -> io::Result<Vec<Vec<u8>>> {
    let rows = load_journal(db, visit.character().Id).await?;
    let mut frames = Vec::new();
    if markers {
        frames.extend(visit.dialogs.reconcile_markers(catalog, &rows)?);
    }
    frames.extend(gathering::sync_quest_collections(catalog, visit, &rows)?);
    frames.extend(dialog::sync_world_npcs_with(catalog, npcs, visit, &rows)?);
    Ok(frames)
}

/// Credits every active quest task with the objectives `credits_for` returns for it. A task
/// whose objectives fill advances to its next task and pays that step's reward.
pub async fn credit_objectives(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    credits_for: impl Fn(i32, &JournalTask) -> Vec<(i32, i32)> + Send + 'static,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let rules = catalog.clone();
    let (changed, mut frames, awards) = with_database(db.clone(), move |store| {
        let rows = store.quest_journal(owner).map_err(io::Error::other)?;
        let mut changed = Vec::new();
        let mut finished = Vec::new();
        let mut awards = StepAwards::default();
        for row in rows
            .into_iter()
            .filter(|row| !row.completed && row.step > 0)
        {
            let Some(quest) = rules.quest(row.id) else {
                continue;
            };
            let Some(task) = quest.task(row.step) else {
                continue;
            };
            let credits = credits_for(row.id, task);
            if credits.is_empty() {
                continue;
            }
            let next_task = task
                .next_id
                .and_then(|id| (id > task.id).then(|| quest.task(id)).flatten());
            let step_reward = next_task.and_then(|_| quest.reward(task.reward_group));
            let transition = step_transition(store, owner, class, task, next_task, step_reward)?;
            if let Some(saved) = store
                .record_objectives(owner, row.id, task.id, &credits, &transition)
                .map_err(io::Error::other)?
            {
                changed.push(row.id);
                if saved.step != task.id {
                    // The next task replaces the hunt's counters in the snapshot. Close
                    // the old hunt first, while the client still associates it with the mobs.
                    // Terminal hunts retain their counters in the regular turn-in update.
                    if saved.step > 0 && matches!(task.kind(), 2 | tera_datacenter::REPEAT_HUNT) {
                        let mut counts = vec![0; task.tracked_objectives()];
                        store
                            .quest_objectives(owner, row.id, task.id, &mut counts)
                            .map_err(io::Error::other)?;
                        finished.push(journal::finished_step(row.id, counts, 0)?);
                    }
                    awards.committed(owner, row.id, &transition.effects, step_reward);
                }
            }
        }
        Ok((changed, finished, awards))
    })
    .await?;
    frames.extend(awards.frames(db.clone(), catalog.clone(), visit).await?);
    if !changed.is_empty() {
        let territory_changes =
            crate::territory::apply(db.clone(), catalog.clone(), visit, None).await?;
        if territory_changes.journal {
            frames.extend(journal::refresh(db.clone(), catalog.clone(), visit).await?);
        } else {
            frames.extend(
                journal::refresh_with_updates(db.clone(), catalog.clone(), visit, changed).await?,
            );
        }
        if territory_changes.inventory {
            frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
        }
        frames.extend(dialog::refresh_markers(db.clone(), catalog.clone(), visit).await?);
        frames.extend(crate::work_objects::sync(db, catalog, visit).await?);
    }
    Ok(frames)
}
