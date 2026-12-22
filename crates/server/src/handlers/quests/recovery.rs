// SPDX-License-Identifier: AGPL-3.0-only
//! Handing out lost quest items again: when the player asks for them in the quest journal
//! (`C_REQUEST_QUEST_BACKUP_ITEM`), and on its own for the items a quest starts with.

use std::{io, sync::Arc};

use tera_database::{QuestRecovery, QuestRestore};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::packets::C_REQUEST_QUEST_BACKUP_ITEM;

use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Answers the request of the quest journal. The task must be the active one of the quest and
/// have items to hand out (`quest/recovery_items.tsv`). Like the historical server it answers a
/// full bag and is silent otherwise; unlike it, it adds only what the player no longer owns.
pub(crate) async fn requested(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    request: C_REQUEST_QUEST_BACKUP_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let items = tera_assets::quest_recovery_items(request.QuestId, request.TaskId)
        .iter()
        .map(|&item| lost(&catalog, (request.QuestId, request.TaskId), item))
        .collect();
    match restore(db, catalog, visit, items).await? {
        (QuestRestore::BagFull, _) => system_message("SMT_INVEN_FULL", &[]),
        (_, frames) => Ok(frames),
    }
}

/// An item (and the amount) that a task of a quest needs. Emulator rule: a new copy that players
/// could pass on is bound, or they could mail it away and ask for the next one.
pub(crate) fn lost(
    catalog: &RuntimeCatalog,
    (quest, step): (i32, i32),
    (item, amount): (u32, i32),
) -> QuestRecovery {
    QuestRecovery {
        quest,
        step,
        item,
        amount,
        bound: catalog.items.is_tradable(item),
    }
}

/// Adds the missing ones of `items` to the bag, all or none, and shows the bag if it changed.
pub(crate) async fn restore(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    items: Vec<QuestRecovery>,
) -> io::Result<(QuestRestore, Vec<Vec<u8>>)> {
    if items.is_empty() {
        return Ok((QuestRestore::NothingMissing, Vec::new()));
    }
    let owner = visit.character().Id;
    let (outcome, slots) = with_database(db.clone(), move |store| {
        let before = inventory::bag_snapshot(store, owner)?;
        let outcome = store
            .restore_quest_items(owner, &items)
            .map_err(io::Error::other)?;
        let after = inventory::bag_snapshot(store, owner)?;
        Ok((outcome, inventory::changed_slots(&before, &after)))
    })
    .await?;
    let mut frames = Vec::new();
    if outcome == QuestRestore::Restored {
        frames.extend(inventory::initial(db, catalog, visit).await?);
        frames.extend(inventory::changed_slot_frame(slots)?);
    }
    Ok((outcome, frames))
}
