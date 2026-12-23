// SPDX-License-Identifier: AGPL-3.0-only
//! Quests that go back when their player has lost the copy of the dungeon they were in. The
//! scripts of a dungeon follow the tasks of its quest and run once per copy, so a player who comes
//! into a new copy in the middle of the quest would find nobody. The other way round, a quest that
//! went back while its copy goes on would wait for a scene that has been played.
//!
//! A copy of the player's own ends when it leaves. The one everybody shares starts over a while
//! after the last player has left it, and until then the quest stays where it is. GF names the
//! quests each dungeon restores (`RestoreTargetQuest`) but not the task they go back to.

use std::io;

use tera_database::{QuestItemChange, QuestItemMode, QuestStart};
use tera_datacenter::{JournalTask, RuntimeCatalog};

use crate::{
    npcs::{WorldNpcs, WorldSpace},
    persistence::{Database, with_database},
    world::Visit,
};

/// Before the player enters the map it loads, by travel or by logging in: sends the quests back
/// whose dungeon has started over since the player was in it. What the tasks in between took comes
/// back, and what they gave is taken, since they give it again.
pub async fn on_load(
    db: Database,
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &Visit,
) -> io::Result<()> {
    let (zone, owner) = (visit.location().0, visit.character().Id);
    npcs.lock().enter_copy(visit.world_space(), owner);
    let read = db.clone();
    let rows = with_database(read, move |store| {
        store.quest_journal(owner).map_err(io::Error::other)
    })
    .await?;
    let mut back = Vec::new();
    for row in rows.iter().filter(|row| !row.completed && row.step > 0) {
        let dungeons = tera_assets::quest_dungeons(row.id);
        let keeps = |dungeon: i32| {
            let space = WorldSpace::for_player(&visit.online().lock(), dungeon, owner);
            npcs.lock().keeps(space, owner)
        };
        let goes_on = if dungeons.contains(&zone) {
            keeps(zone)
        } else {
            dungeons.iter().any(|&dungeon| keeps(dungeon))
        };
        if dungeons.is_empty() || goes_on {
            continue;
        }
        let Some(quest) = catalog.quest(row.id) else {
            continue;
        };
        // The way out of the dungeon and what follows outside need no scene.
        if quest
            .task(row.step)
            .is_some_and(|task| catalog.leads_out(task, dungeons))
        {
            continue;
        }
        let begins = |id: i32| {
            let task = quest.task(id)?;
            Some((task, task.target_count()?))
        };
        let Some(first) = tera_assets::return_task(row.id, row.step).and_then(begins) else {
            continue;
        };
        // Who comes in through the door has the way to it behind it.
        let entering = dungeons.contains(&zone);
        let on_the_way = |task: &JournalTask| {
            entering && task.id != row.step && catalog.leads_out(task, dungeons)
        };
        let mut way = std::iter::successors(Some(first), |(task, _)| begins(task.next_id?));
        let arrived = way
            .by_ref()
            .take(quest.tasks().len())
            .find(|(task, _)| !on_the_way(task));
        let (task, target_count) = arrived.unwrap_or(first);
        let repeated = || {
            let tasks = quest.tasks().iter();
            tasks.filter(|between| (task.id..row.step).contains(&between.id))
        };
        let given = repeated().flat_map(|between| &between.granted_items);
        let discarded: Vec<_> = given
            .clone()
            .map(|item| QuestItemChange {
                item: item.item_id,
                amount: -item.amount,
                mode: QuestItemMode::DiscardOwned,
            })
            .collect();
        let taken = repeated().flat_map(|between| &between.consumed_items);
        let taken = taken.filter(|item| !given.clone().any(|given| given.item_id == item.item_id));
        let restored = taken.map(|item| QuestItemChange {
            item: item.item_id,
            amount: item.amount,
            mode: QuestItemMode::RestoreMissing {
                bound: catalog.items.is_tradable(item.item_id),
            },
        });
        // Apart from each other: with a full bag nothing comes back, and the quest hands out
        // later what its tasks need.
        let items = [discarded, restored.collect()];
        let start = QuestStart {
            id: row.id,
            step: task.id,
            target_count,
        };
        back.push((row.step, start, items));
    }
    if back.is_empty() {
        return Ok(());
    }
    with_database(db, move |store| {
        for (from, start, items) in &back {
            let sent = store.send_quest_back(owner, *from, *start);
            if !sent.map_err(io::Error::other)? {
                continue;
            }
            for changes in items.iter().filter(|changes| !changes.is_empty()) {
                store
                    .change_items(owner, changes)
                    .map_err(io::Error::other)?;
            }
        }
        Ok(())
    })
    .await
}
