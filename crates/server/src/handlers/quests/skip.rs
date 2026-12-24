// SPDX-License-Identifier: AGPL-3.0-only
//! "Skip this for now" on the opening quests (`C_JUMP_QUEST`): finishes the rest of the quest's
//! jump group and pays each quest's reward.

use std::{io, sync::Arc};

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
        // What follows the group begins as after a normal turn-in.
        let seeker = super::starts::Seeker::of(visit);
        let rules = catalog.clone();
        let (_, full) = with_database(db.clone(), move |db| {
            super::starts::begin(db, &rules, owner, &seeker)
        })
        .await?;
        frames.extend(super::starts::others_wait(visit, full)?);
    }
    frames.extend(journal::initial(db.clone(), catalog.clone(), visit).await?);
    frames.extend(dialog::refresh_markers(db, catalog, visit).await?);
    Ok(frames)
}
