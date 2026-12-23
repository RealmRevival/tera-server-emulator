// SPDX-License-Identifier: AGPL-3.0-only
//! Quests that go back when their player leaves a dungeon. The scripts of a dungeon follow the
//! tasks of its quest and run once per copy, so a player who comes back into a new copy in the
//! middle of the quest would find nobody. GF names the quests each dungeon restores
//! (`RestoreTargetQuest`) but not the task they go back to.

use std::io;

use tera_database::{QuestItemChange, QuestItemMode, QuestStart};
use tera_datacenter::RuntimeCatalog;

use crate::{
    npcs::WorldNpcs,
    persistence::{Database, with_database},
    world::Visit,
};

/// Before the player enters the map it loads, by travel or by logging in: sends the quests back
/// whose dungeon it is not in, or of which it finds a new copy. What the tasks in between took
/// comes back.
pub async fn on_load(
    db: Database,
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &Visit,
) -> io::Result<()> {
    let (zone, owner) = (visit.location().0, visit.character().Id);
    let new_copy = npcs.lock().enter_copy(visit.world_space(), owner);
    let read = db.clone();
    let rows = with_database(read, move |store| {
        store.quest_journal(owner).map_err(io::Error::other)
    })
    .await?;
    let mut back = Vec::new();
    for row in rows.iter().filter(|row| !row.completed && row.step > 0) {
        let dungeons = tera_assets::quest_dungeons(row.id);
        if dungeons.is_empty() || (dungeons.contains(&zone) && !new_copy) {
            continue;
        }
        let Some(quest) = catalog.quest(row.id) else {
            continue;
        };
        // The way out of the dungeon is a task of its own.
        let goal = quest.task(row.step).and_then(|task| task.reach_area());
        if goal.is_some_and(|area| !dungeons.contains(&area.zone_id)) {
            continue;
        }
        let task = tera_assets::return_task(row.id, row.step).and_then(|id| quest.task(id));
        let Some((task, target_count)) = task.and_then(|task| Some((task, task.target_count()?)))
        else {
            continue;
        };
        let between = quest
            .tasks()
            .iter()
            .filter(|between| (task.id..row.step).contains(&between.id));
        let taken: Vec<_> = between
            .flat_map(|between| &between.consumed_items)
            .map(|item| QuestItemChange {
                item: item.item_id,
                amount: item.amount,
                mode: QuestItemMode::RestoreMissing {
                    bound: catalog.items.is_tradable(item.item_id),
                },
            })
            .collect();
        let start = QuestStart {
            id: row.id,
            step: task.id,
            target_count,
        };
        back.push((row.step, start, taken));
    }
    if back.is_empty() {
        return Ok(());
    }
    with_database(db, move |store| {
        for (from, start, taken) in &back {
            let sent = store.send_quest_back(owner, *from, *start);
            if sent.map_err(io::Error::other)? && !taken.is_empty() {
                // With a full bag the quest journal still hands them out.
                store.change_items(owner, taken).map_err(io::Error::other)?;
            }
        }
        Ok(())
    })
    .await
}
