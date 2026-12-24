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

/// The quest, the task and the NPC of every goal in the journal that is not reached yet.
async fn open_goals(
    db: Database,
    catalog: &RuntimeCatalog,
    owner: i32,
    rows: &[SavedQuest],
) -> io::Result<Vec<(i32, i32, QuestNpc)>> {
    let active = rows.iter().filter(|row| !row.completed && row.step > 0);
    let tasks: Vec<(i32, &JournalTask, i32)> = active
        .filter_map(|row| {
            let task = catalog.quest(row.id)?.task(row.step)?;
            Some((row.id, task, row.progress))
        })
        .filter(|(_, task, _)| task.target_npcs().next().is_some())
        .collect();
    let several = tasks.iter().filter(|(_, task, _)| task.objectives() > 1);
    let several: Vec<_> = several
        .map(|(quest, task, _)| (*quest, task.id, task.objectives()))
        .collect();
    let mut counted = std::collections::HashMap::new();
    if !several.is_empty() {
        counted = with_database(db, move |store| {
            let read = several.into_iter().map(|(quest, task, goals)| {
                let mut counts = vec![0; goals];
                store
                    .quest_objectives(owner, quest, task, &mut counts)
                    .map_err(io::Error::other)?;
                Ok((quest, counts))
            });
            read.collect::<io::Result<_>>()
        })
        .await?;
    }
    let goals = tasks.into_iter().flat_map(|(quest, task, progress)| {
        let counts = counted.remove(&quest).unwrap_or_else(|| vec![progress]);
        let open = task.incomplete_target_npcs(&counts);
        open.into_iter().map(move |npc| (quest, task.id, npc))
    });
    Ok(goals.collect())
}

/// Whom the player still needs for its tasks comes back if it is dead for good in this copy of a
/// dungeon.
pub(crate) async fn renew_monsters(
    db: Database,
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &Visit,
    rows: &[SavedQuest],
) -> io::Result<()> {
    let (space, owner) = (visit.world_space(), visit.character().Id);
    if space.copy().is_some() {
        let goals = open_goals(db, catalog, owner, rows).await?;
        npcs.lock().renew_monsters(space, owner, &goals);
    }
    Ok(())
}

/// `killed` has died in a dungeon and counted for the tasks `credited` of the player; `back` if it had
/// come back for a quest. If more of its kind are needed and none is left, they come back.
pub(crate) async fn after_kill(
    db: Database,
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &Visit,
    (killed, back): (QuestNpc, bool),
    credited: &[(i32, i32)],
) -> io::Result<()> {
    let (space, owner) = (visit.world_space(), visit.character().Id);
    if space.copy().is_none() {
        return Ok(());
    }
    let rows = cached_journal(db.clone(), visit).await?;
    let mut active = rows.iter().filter(|row| !row.completed);
    let wanted = active.any(|row| {
        let task = catalog.quest(row.id).and_then(|quest| quest.task(row.step));
        task.is_some_and(|task| task.target_npcs().any(|npc| npc == killed))
    });
    if !wanted && credited.is_empty() {
        return Ok(());
    }
    let goals = open_goals(db, catalog, owner, &rows).await?;
    let mut npcs = npcs.lock();
    if back {
        let open = |&(quest, task): &(i32, i32)| goals.contains(&(quest, task, killed));
        let done: Vec<_> = credited.iter().copied().filter(|it| !open(it)).collect();
        npcs.note_done(space, owner, killed, &done);
    }
    npcs.renew_monsters(space, owner, &goals);
    Ok(())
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
    let rows = cached_journal(db.clone(), visit).await?;
    report_tasks(npcs, visit, &rows);
    renew_monsters(db, catalog, npcs, visit, &rows).await?;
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
