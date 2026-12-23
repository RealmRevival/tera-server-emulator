// SPDX-License-Identifier: AGPL-3.0-only
//! Quests that begin by themselves (`즉시수주`, and follow-ups nobody hands out): on entering the
//! world, with the turn-in that opens them, and once the player's level or gear meets their
//! conditions.

use std::{
    collections::{HashMap, HashSet},
    io,
    sync::Arc,
};

use tera_database::{QuestItemChange, QuestItemMode, QuestStart, SavedQuest, Store};
use tera_datacenter::{Applicant, JournalQuest, RuntimeCatalog};

use crate::{
    dialog, inventory,
    persistence::{Database, with_database},
    quests::journal,
    social::system_message,
    world::Visit,
};

/// The journal row a quest begins with.
pub(crate) fn first_step(quest: &JournalQuest) -> Option<QuestStart> {
    let task = quest.first_task()?;
    Some(QuestStart {
        id: quest.quest_id,
        step: task.id,
        target_count: task.target_count()?,
    })
}

/// What a quest hands out when it begins. Of what its tasks need, the character gets back what it
/// lacks, bound if players could pass it on. Other tradable items are a present: they come once.
pub(crate) fn starting_items(
    catalog: &RuntimeCatalog,
    quest: &JournalQuest,
) -> Vec<QuestItemChange> {
    quest
        .starting_items
        .iter()
        .map(|item| {
            let tradable = catalog.items.is_tradable(item.item_id);
            QuestItemChange {
                item: item.item_id,
                amount: item.amount,
                mode: if tradable && !quest.needs_item(item.item_id) {
                    QuestItemMode::Gift {
                        quest: quest.quest_id,
                    }
                } else {
                    QuestItemMode::RestoreMissing { bound: tradable }
                },
            }
        })
        .collect()
}

/// The client's quest tracker shows this many quests. No quest begins by itself beyond them, but
/// missions do: the main story must go on (an emulator choice; the client has a message for a full
/// journal, but not the number).
const TRACKED: usize = 20;

/// Whom quests that begin by themselves come to.
pub(crate) struct Seeker {
    pub who: Applicant,
    pub zone: i32,
    /// Quests abandoned since the login, which must not force themselves back.
    abandoned: HashSet<i32>,
}

impl Seeker {
    pub(crate) fn of(visit: &Visit) -> Self {
        Self {
            who: visit.applicant(),
            zone: visit.location().0,
            abandoned: visit.quest.abandoned.clone(),
        }
    }
}

/// The quests that begin by themselves for `seeker` with these journal rows, and whether others
/// have to wait because the journal is full. `completing` counts as completed.
pub(crate) fn due<'a>(
    catalog: &'a RuntimeCatalog,
    seeker: &Seeker,
    rows: &[SavedQuest],
    completing: Option<i32>,
) -> (Vec<&'a JournalQuest>, bool) {
    let known: HashMap<_, _> = rows.iter().map(|row| (row.id, row.completed)).collect();
    let active = rows
        .iter()
        .filter(|row| !row.completed && completing != Some(row.id))
        .count();
    let mut quests = catalog.beginning_quests(seeker.who, seeker.zone, |id| {
        if completing == Some(id) {
            Some(true)
        } else {
            known.get(&id).copied()
        }
    });
    quests.retain(|quest| !seeker.abandoned.contains(&quest.quest_id));
    let mut room = TRACKED.saturating_sub(active);
    let wanted = quests.len();
    quests.retain(|quest| {
        let begins = quest.is_mission || room > 0;
        room = room.saturating_sub(1);
        begins
    });
    let full = quests.len() < wanted;
    (quests, full)
}

/// What to tell a player for whom quests wait because its journal is full.
pub(crate) fn journal_full(full: bool) -> io::Result<Vec<Vec<u8>>> {
    if full {
        system_message("SMT_QUEST_COUNT_MAX", &[])
    } else {
        Ok(Vec::new())
    }
}

/// Begins what is due. Returns the quests that began, and whether others wait for room in the
/// journal.
pub(crate) fn begin(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    seeker: &Seeker,
) -> io::Result<(Vec<i32>, bool)> {
    let rows = store.quest_journal(owner).map_err(io::Error::other)?;
    let mut begun = Vec::new();
    let (quests, full) = due(catalog, seeker, &rows, None);
    for quest in quests {
        if let Some(start) = first_step(quest)
            && store
                .accept_quest_with_items(owner, start, &starting_items(catalog, quest))
                .map_err(io::Error::other)?
        {
            begun.push(quest.quest_id);
        }
    }
    Ok((begun, full))
}

/// After a change of level or gear: begins what is due and shows what NPCs offer now. The caller
/// refreshes the world.
pub(crate) async fn settle(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if !visit.entered() || !std::mem::take(&mut visit.quest.conditions_changed) {
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let seeker = Seeker::of(visit);
    let rules = catalog.clone();
    let (begun, full) = with_database(db.clone(), move |store| {
        begin(store, &rules, owner, &seeker)
    })
    .await?;
    let items = begun.iter().any(|&id| {
        catalog
            .quest(id)
            .is_some_and(|quest| !quest.starting_items.is_empty())
    });
    let mut frames = journal_full(full)?;
    frames.extend(journal::changed(db.clone(), catalog.clone(), visit, begun, Vec::new()).await?);
    if items {
        frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
    }
    frames.extend(dialog::refresh_markers(db, catalog, visit).await?);
    Ok(frames)
}
