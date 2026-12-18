// SPDX-License-Identifier: AGPL-3.0-only
//! Quest orchestration: journal sync, skill learning, quest effects, and the task engine.

pub mod effects;
pub(crate) mod engine;
pub mod escort;
pub mod journal;
pub(crate) mod skills;

use std::{io, sync::Arc};

use tera_database::SavedQuest;
use tera_datacenter::{JournalTask, RuntimeCatalog};

use crate::{
    dialog, gathering,
    npcs::WorldNpcs,
    persistence::{Database, with_database},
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
    let steps: Vec<(i32, i32)> = rows
        .iter()
        .filter(|row| !row.completed)
        .map(|row| (row.id, row.step))
        .collect();
    npcs.lock()
        .quest_progress(visit.world_space(), visit.character().Id, &steps);
    let mut frames = Vec::new();
    if markers {
        frames.extend(visit.dialogs.reconcile_markers(catalog, &rows)?);
    }
    frames.extend(gathering::sync_quest_collections(catalog, visit, &rows)?);
    frames.extend(dialog::sync_world_npcs_with(catalog, npcs, visit, &rows)?);
    frames.extend(escort::sync(catalog, visit, &rows)?);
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
    engine::credit_and_publish(db, catalog, visit, engine::Scope::default(), credits_for).await
}
