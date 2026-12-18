// SPDX-License-Identifier: AGPL-3.0-only
//! Dungeon entry rules (`services/dungeons.tsv`): a character below the dungeon's level or item
//! level, or out of its daily entries, is sent back to the safe village; otherwise the entry counts and
//! the client hears `S_ENTER_DUNGEON`. The dungeon window lists the entries left
//! (`S_DUNGEON_COOL_TIME_LIST`). Entries start over each UTC day.

use std::io;

use tera_protocol::{packets::*, wire::Packet};

use crate::{
    persistence::{Database, with_database},
    services::safe_village,
    social::system_chat,
    world::Visit,
};

fn today() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| (elapsed.as_secs() / 86_400) as i64)
}

/// Checks and counts an arrival in a dungeon continent; travel only, so a reconnect inside
/// the dungeon is not a new entry.
pub async fn on_arrival(
    db: Database,
    catalog: std::sync::Arc<tera_datacenter::RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let zone = visit.location().0;
    let Some(rule) = tera_assets::dungeon_rule(zone) else {
        return Ok(Vec::new());
    };
    let level = visit.character().Level;
    if level < rule.min_level {
        return refuse(
            db,
            visit,
            &format!("This dungeon needs level {}.", rule.min_level),
        )
        .await;
    }
    let owner = visit.character().Id;
    if rule.min_item_level > 0 {
        let equipped = with_database(db.clone(), move |store| {
            store
                .items(owner, tera_database::Container::Equipment)
                .map_err(io::Error::other)
        })
        .await?;
        let item_level = crate::stats::item_level(&catalog, &equipped);
        if item_level < rule.min_item_level as f32 {
            return refuse(
                db,
                visit,
                &format!("This dungeon needs item level {}.", rule.min_item_level),
            )
            .await;
        }
    }
    let day = today();
    let entered = with_database(db.clone(), move |store| {
        store
            .record_dungeon_entry(owner, zone, day, rule.daily_limit)
            .map_err(io::Error::other)
    })
    .await?;
    if entered.is_none() {
        return refuse(db, visit, "No entries left for this dungeon today.").await;
    }
    Ok(vec![
        S_ENTER_DUNGEON {
            Id: zone as u32,
            ..Default::default()
        }
        .encode()?,
    ])
}

async fn refuse(db: Database, visit: &mut Visit, reason: &str) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = system_chat(reason)?;
    let (zone, xyz) = safe_village();
    frames.extend(crate::teleports::travel(db, visit, zone, xyz, 0).await?);
    Ok(frames)
}

/// The dungeon window: daily entries left for every dungeon with a limit.
pub async fn cooldowns(db: Database, visit: &Visit) -> io::Result<Vec<u8>> {
    let owner = visit.character().Id;
    let day = today();
    let used = with_database(db, move |store| {
        store.dungeon_entries(owner, day).map_err(io::Error::other)
    })
    .await?;
    S_DUNGEON_COOL_TIME_LIST {
        Dungeons: tera_assets::dungeon_rules()
            .iter()
            .map(|rule| {
                let spent = used
                    .iter()
                    .find(|(continent, _)| *continent == rule.continent_id)
                    .map_or(0, |(_, entries)| *entries);
                DungeonCooldown {
                    Id: rule.continent_id as u32,
                    EntriesDay: if rule.daily_limit == 0 {
                        -1
                    } else {
                        rule.daily_limit.saturating_sub(spent).min(i16::MAX as u32) as i16
                    },
                    ..Default::default()
                }
            })
            .collect(),
        Battlegrounds: Vec::new(),
    }
    .encode()
}
