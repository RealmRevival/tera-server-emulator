// SPDX-License-Identifier: AGPL-3.0-only
//! Quest orchestration: journal sync, skill learning, quest effects, and the task engine.

pub mod effects;
pub(crate) mod engine;
pub mod escort;
pub mod journal;
pub(crate) mod recovery;
pub(crate) mod returns;
pub(crate) mod skills;
pub(crate) mod skip;
pub(crate) mod starts;
#[cfg(test)]
mod story_walk;
pub mod timed;

use std::{io, sync::Arc};

use tera_database::SavedQuest;
use tera_datacenter::{JournalTask, QuestNpc, RuntimeCatalog};

use crate::{
    dialog, gathering,
    npcs::WorldNpcs,
    persistence::{Database, with_database},
    world::Visit,
};

/// Reads the player's quest journal through the blocking database pool.
/// A copy of one character's quest journal. Movement and world refreshes read it often;
/// the copy stays valid until a journal row changes (the store's version counter).
pub struct JournalCache {
    version: Arc<std::sync::atomic::AtomicU64>,
    rows: parking_lot::Mutex<Option<(u64, Arc<Vec<SavedQuest>>)>>,
}

impl JournalCache {
    pub fn new(version: Arc<std::sync::atomic::AtomicU64>) -> Self {
        Self {
            version,
            rows: parking_lot::Mutex::new(None),
        }
    }

    fn current(&self) -> u64 {
        self.version.load(std::sync::atomic::Ordering::Acquire)
    }

    fn get(&self, version: u64) -> Option<Arc<Vec<SavedQuest>>> {
        self.rows
            .lock()
            .as_ref()
            .filter(|(cached, _)| *cached == version)
            .map(|(_, rows)| rows.clone())
    }

    fn put(&self, version: u64, rows: Arc<Vec<SavedQuest>>) {
        *self.rows.lock() = Some((version, rows));
    }
}

/// The character's quest journal, from the visit's copy when no journal row changed since it
/// was read, otherwise from the store.
pub async fn cached_journal(db: Database, visit: &Visit) -> io::Result<Arc<Vec<SavedQuest>>> {
    let cache = &visit.quest.journal;
    // The version is taken before reading, so a write during the read only costs a re-read.
    let version = cache.current();
    if let Some(rows) = cache.get(version) {
        return Ok(rows);
    }
    let rows = Arc::new(load_journal(db, visit.character().Id).await?);
    cache.put(version, rows.clone());
    Ok(rows)
}

pub async fn load_journal(db: Database, owner: i32) -> io::Result<Vec<SavedQuest>> {
    with_database(db, move |store| {
        store.quest_journal(owner).map_err(io::Error::other)
    })
    .await
}

/// Tells the scripts of the map which tasks the player is at: some of them start events.
pub(crate) fn report_tasks(npcs: &WorldNpcs, visit: &Visit, rows: &[SavedQuest]) {
    let active = rows.iter().filter(|row| !row.completed);
    let steps: Vec<(i32, i32)> = active.map(|row| (row.id, row.step)).collect();
    let (space, owner) = (visit.world_space(), visit.character().Id);
    let mut npcs = npcs.lock();
    if npcs.begins_again(space, owner, &steps) {
        npcs.gm_despawn_all(&visit.online().lock(), space);
    }
    npcs.quest_progress(space, owner, &steps);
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
    let rows = cached_journal(db, visit).await?;
    report_tasks(npcs, visit, &rows);
    let mut frames = Vec::new();
    if markers {
        let who = visit.applicant();
        frames.extend(visit.dialogs.reconcile_markers(catalog, &rows, who)?);
    }
    frames.extend(gathering::sync_quest_collections(catalog, visit, &rows)?);
    frames.extend(dialog::sync_world_npcs_with(catalog, npcs, visit, &rows)?);
    frames.extend(escort::sync(catalog, visit, &rows)?);
    frames.extend(timed::sync(catalog, visit, &rows)?);
    Ok(frames)
}

/// The skill of a monster (`from`) gave the player an abnormality: some tasks wait for that.
pub async fn abnormality_from(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    from: Option<QuestNpc>,
    abnormality: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(npc) = from else {
        return Ok(Vec::new());
    };
    let rows = cached_journal(db.clone(), visit).await?;
    let waits = rows.iter().any(|row| {
        !row.completed
            && row.step > 0
            && catalog
                .quest(row.id)
                .and_then(|quest| quest.task(row.step))
                .is_some_and(|task| !task.abnormality_credits(npc, abnormality).is_empty())
    });
    if !waits {
        return Ok(Vec::new());
    }
    credit_objectives(db, catalog, visit, move |_, task| {
        task.abnormality_credits(npc, abnormality)
    })
    .await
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
