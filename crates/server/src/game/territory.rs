// SPDX-License-Identifier: AGPL-3.0-only
use std::{collections::HashMap, io, sync::Arc};

use tera_database::{QuestEffects, QuestStart};
use tera_datacenter::RuntimeCatalog;

use crate::{
    persistence::{Database, with_database},
    quests::engine,
    world::Visit,
};

#[derive(Default)]
pub struct Changes {
    pub journal: bool,
    pub inventory: bool,
    /// Quests accepted or moved to another task.
    pub advanced: Vec<i32>,
    /// Quests whose counters changed.
    pub counted: Vec<i32>,
}

pub async fn apply(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
    before: Option<(i32, [f32; 3])>,
) -> io::Result<Changes> {
    let location = visit.location();
    if visit.vitals().hp <= 0 {
        return Ok(Changes::default());
    }
    let candidates: Vec<_> = catalog
        .territory_quests(location.0)
        .filter(|quest| quest.contains_area(location))
        .map(|quest| quest.quest_id)
        .collect();
    if candidates.is_empty() {
        return Ok(Changes::default());
    }
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let escorted = crate::quests::escort::escorted_nearby(visit);
    with_database(db, move |db| {
        let rows: HashMap<_, _> = db
            .quest_journal(owner)
            .map_err(io::Error::other)?
            .into_iter()
            .map(|row| (row.id, row))
            .collect();
        let mut changes = Changes::default();
        for id in candidates {
            let quest = catalog.quest(id).unwrap();
            let (step, require_crossing) = if let Some(row) = rows.get(&id) {
                if row.completed || row.step <= 0 {
                    continue;
                }
                (row.step, row.progress > 0 || row.target_count > 1)
            } else {
                if quest.requires_explicit_start
                    || !quest.has_supported_task()
                    || !quest
                        .prerequisites()
                        .all(|id| rows.get(&id).is_some_and(|row| row.completed))
                    || !quest
                        .start_area
                        .as_ref()
                        .is_some_and(|area| area.entered(before, location))
                {
                    continue;
                }
                let Some((step, target_count)) = quest
                    .first_task()
                    .and_then(|task| Some((task.id, task.target_count()?)))
                else {
                    continue;
                };
                if !db
                    .accept_quest(
                        owner,
                        QuestStart {
                            id,
                            step,
                            target_count,
                        },
                    )
                    .map_err(io::Error::other)?
                {
                    continue;
                }
                changes.journal = true;
                changes.advanced.push(id);
                (step, target_count > 1)
            };
            let Some(task) = quest.task(step) else {
                continue;
            };
            // An escort ends only with its NPC close by.
            if let Some(target) = task.escort_target()
                && escorted != Some(target)
            {
                continue;
            }
            let Some(area) = task.reach_area().filter(|area| {
                if require_crossing {
                    area.entered(before, location)
                } else {
                    area.contains(location)
                }
            }) else {
                continue;
            };
            let credits = task.territory_credits(area.territory_id);
            // Arrival is checked from movement, where no reward popups can follow; a step
            // reward waits for a credit through the quest engine.
            if credits.is_empty() || task.reward_group != 0 {
                continue;
            }
            let next = engine::following(quest, task, task.next_id);
            let transition =
                engine::step(db, owner, class, quest, task, next, QuestEffects::default())?
                    .transition;
            if let Some(updated) = db
                .record_objectives(owner, id, task.id, &credits, &transition)
                .map_err(io::Error::other)?
            {
                changes.journal = true;
                if updated.step != step {
                    changes.advanced.push(id);
                } else {
                    changes.counted.push(id);
                }
                changes.inventory |= updated.step != step && !transition.effects.items.is_empty();
            }
        }
        Ok(changes)
    })
    .await
}
