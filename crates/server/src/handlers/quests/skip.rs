// SPDX-License-Identifier: AGPL-3.0-only
//! "Skip this for now" on the opening quests (`C_JUMP_QUEST`): finishes the rest of the quest's
//! jump group and pays each quest's reward.

use std::{io, sync::Arc};

use tera_database::QuestStart;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::S_DELETE_QUEST, wire::Packet};

use crate::{
    dialog,
    persistence::{Database, with_database},
    quests::journal,
    social::system_chat,
    world::Visit,
};

/// The client offers the button only to accounts that already have a character of this level.
const VETERAN_LEVEL: i32 = 70;

pub(crate) async fn skip_group(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    account: &str,
    visit: &mut Visit,
    requested: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let Some(group) = tera_assets::quest_jump_group(requested) else {
        return Ok(Vec::new());
    };
    let account = account.to_owned();
    let (rows, veteran) = with_database(db.clone(), move |db| {
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        let characters = db.list(&account).map_err(io::Error::other)?;
        Ok((rows, characters.iter().any(|c| c.Level >= VETERAN_LEVEL)))
    })
    .await?;
    if !veteran || !rows.iter().any(|row| row.id == requested && !row.completed) {
        return Ok(Vec::new());
    }

    let mut frames = Vec::new();
    let mut full = false;
    for &quest_id in group {
        let row = rows.iter().find(|row| row.id == quest_id);
        if row.is_some_and(|row| row.completed) || catalog.quest(quest_id).is_none() {
            continue;
        }
        let Some((paid, _, _)) =
            dialog::force_complete_quest(db.clone(), catalog.clone(), visit, quest_id).await?
        else {
            full = true;
            break;
        };
        if row.is_some() {
            frames.push(
                S_DELETE_QUEST {
                    Id: quest_id as u32,
                    DbId: quest_id as u32,
                    ..Default::default()
                }
                .encode()?,
            );
        }
        frames.extend(paid);
    }
    if full {
        frames.extend(system_chat(
            "Leave room in your inventory for the quest rewards.",
        )?);
    } else {
        start_follow_ups(db.clone(), &catalog, owner, group).await?;
    }
    frames.extend(journal::initial(db.clone(), catalog.clone(), visit).await?);
    frames.extend(dialog::refresh_markers(db, catalog, visit).await?);
    Ok(frames)
}

/// Starts the quests that follow the group on their own, as a normal turn-in does.
async fn start_follow_ups(
    db: Database,
    catalog: &RuntimeCatalog,
    owner: i32,
    group: &[i32],
) -> io::Result<()> {
    let candidates: Vec<(Vec<i32>, QuestStart)> = group
        .iter()
        .flat_map(|&id| catalog.chained_quests(id))
        .filter_map(|quest| {
            let task = quest.first_task()?;
            Some((
                quest.prerequisites().collect(),
                QuestStart {
                    id: quest.quest_id,
                    step: task.id,
                    target_count: task.target_count()?,
                },
            ))
        })
        .collect();
    with_database(db, move |db| {
        let rows = db.quest_journal(owner).map_err(io::Error::other)?;
        for (prerequisites, start) in candidates {
            let ready = prerequisites
                .iter()
                .all(|id| rows.iter().any(|row| row.id == *id && row.completed));
            if ready && !rows.iter().any(|row| row.id == start.id) {
                db.accept_quest(owner, start).map_err(io::Error::other)?;
            }
        }
        Ok(())
    })
    .await
}
