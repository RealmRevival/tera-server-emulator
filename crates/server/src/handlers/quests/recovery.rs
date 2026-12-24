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
/// have items to hand out (`quest/recovery_items.tsv`). Only what the
/// player no longer owns is added. A full bag is answered; every other refusal is silent.
pub(crate) async fn requested(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    request: C_REQUEST_QUEST_BACKUP_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let items = tera_assets::quest_recovery_items(request.QuestId, request.TaskId)
        .iter()
        .filter_map(|&item| lost(&catalog, (request.QuestId, request.TaskId), item))
        .collect();
    match restore(db, catalog, visit, items).await? {
        (QuestRestore::BagFull, _) => system_message("SMT_INVEN_FULL", &[]),
        (_, frames) => Ok(frames),
    }
}

/// An item (and the amount) that a task of a quest needs. Emulator rules: a new copy that players
/// could pass on is bound, or they could mail it away and ask for the next one. Gear that draws
/// options does not come back, or destroying it would be a free way to draw again.
pub(crate) fn lost(
    catalog: &RuntimeCatalog,
    (quest, step): (i32, i32),
    (item, amount): (u32, i32),
) -> Option<QuestRecovery> {
    (!catalog.draws_options(item)).then(|| QuestRecovery {
        quest,
        step,
        item,
        amount,
        bound: catalog.items.is_tradable(item),
    })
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
        frames.extend(inventory::changed_slot_frames(slots)?);
    }
    Ok((outcome, frames))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quest 50547 lists weapon 88338, which draws options.
    #[test]
    fn gear_with_drawn_options_does_not_come_back() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("item_metadata.json"),
            r#"{"equipment":{},"categories":{},"cooldowns":{},"option_pools":{"88338":[1]}}"#,
        )
        .unwrap();
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        assert_eq!(tera_assets::quest_recovery_items(50547, 2), [(88338, 1)]);
        assert!(lost(&catalog, (50547, 2), (88338, 1)).is_none());
        assert!(lost(&catalog, (605, 4), (5062, 1)).is_some());
    }
}
