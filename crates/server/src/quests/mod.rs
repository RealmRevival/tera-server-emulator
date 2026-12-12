// SPDX-License-Identifier: AGPL-3.0-only
pub mod effects;
pub mod journal;

use std::{io, sync::Arc};

use tera_database::{CharacterProgression, QuestEffects, QuestItemChange, SavedQuest};
use tera_datacenter::{JournalTask, RuntimeCatalog};

use crate::{
    dialog, gathering, inventory,
    npcs::WorldNpcs,
    persistence::{Database, with_database},
    quests::effects::task_item_changes,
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
    let (changed, inventory_changed, gained_exp, progression) =
        with_database(db.clone(), move |store| {
            let rows = store.quest_journal(owner).map_err(io::Error::other)?;
            let mut changed = Vec::new();
            let mut inventory_changed = false;
            let mut gained_exp = 0i64;
            let mut progression: Option<CharacterProgression> = None;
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
                let mut items = task_item_changes(task);
                if let Some(reward) = step_reward {
                    items.extend(
                        reward
                            .items
                            .iter()
                            .filter(|item| {
                                item.character_class
                                    .is_none_or(|required| required == class)
                            })
                            .filter_map(|item| {
                                Some(QuestItemChange {
                                    item: item.item_id,
                                    amount: i32::try_from(item.amount).ok()?,
                                    restore_missing: false,
                                })
                            }),
                    );
                }
                let (next_step, next_count) = next_task
                    .map(|next| (next.id, next.target_count().unwrap_or(0)))
                    .unwrap_or((0, 0));
                let progression_effect = if let Some(reward) = step_reward
                    && (reward.exp > 0 || reward.money > 0)
                {
                    let current = store
                        .progression(owner)
                        .map_err(io::Error::other)?
                        .ok_or_else(|| {
                            io::Error::new(io::ErrorKind::NotFound, "character progression missing")
                        })?;
                    Some(crate::progression::calculate_progression(
                        current,
                        reward.exp,
                        reward.money,
                        class,
                    ))
                } else {
                    None
                };
                let transition = tera_database::QuestTransition {
                    next_step,
                    next_target_count: next_count,
                    complete: false,
                    effects: QuestEffects {
                        items,
                        progression: progression_effect,
                        ..Default::default()
                    },
                };
                if let Some(saved) = store
                    .record_objectives(owner, row.id, task.id, &credits, &transition)
                    .map_err(io::Error::other)?
                {
                    changed.push(row.id);
                    let advanced = saved.step != task.id;
                    inventory_changed |= advanced && !transition.effects.items.is_empty();
                    if advanced && let Some(reward) = step_reward {
                        gained_exp = gained_exp.saturating_add(reward.exp.max(0));
                        if reward.exp > 0 || reward.money > 0 {
                            progression = store.progression(owner).map_err(io::Error::other)?;
                            if let Some(state) = progression {
                                crate::progression::record(
                                    owner,
                                    "step",
                                    0,
                                    row.id.into(),
                                    reward.exp,
                                    state,
                                );
                            }
                        }
                    }
                }
            }
            Ok((changed, inventory_changed, gained_exp, progression))
        })
        .await?;

    let mut frames = Vec::new();
    if let Some(progression) = progression {
        let previous_level = visit.character().Level;
        frames.extend(visit.apply_progression(progression, gained_exp)?);
        if visit.character().Level > previous_level {
            frames.extend(journal::skills(db.clone(), catalog.clone(), visit).await?);
        }
    }
    if inventory_changed {
        frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    }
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
