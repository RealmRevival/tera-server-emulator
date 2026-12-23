// SPDX-License-Identifier: AGPL-3.0-only
//! Scrolls that raise the dead. The reader casts the item's skill, and at its end a dead player
//! before it is asked whether it wants to get up. The scroll is used up only then: a cast that is
//! broken off, or that finds nobody to ask, costs nothing.

use std::{io, sync::Arc};

use tera_assets::COMMON_TEMPLATE;
use tera_datacenter::RuntimeCatalog;

use super::travel::scrolls::{holds, ready, used};
use crate::{
    combat::{Reading, ScrollEffect, raise_by_scroll, read_scroll, withdraw_resurrection},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Starts reading `item`; `None` when it raises nobody.
pub(crate) async fn read(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    item: u32,
    db_id: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(skill) = catalog
        .items
        .link_skill(item)
        .and_then(|skill| u32::try_from(skill).ok())
        .and_then(|skill| catalog.combat.player_skill(COMMON_TEMPLATE, skill))
    else {
        return Ok(None);
    };
    if !ready(catalog, visit, item) {
        return Ok(Some(Vec::new()));
    }
    if !holds(db, visit, item, db_id).await? {
        return system_message("SMT_NO_ITEM", &[]).map(Some);
    }
    let cast_ms = skill.friendly.first().map_or(0, |area| area.delay_ms);
    let reading = Reading {
        item,
        db_id,
        effect: ScrollEffect::Resurrection(skill.skill_id),
    };
    read_scroll(visit, skill.skill_id, cast_ms.max(0) as u32, reading).map(Some)
}

/// The end of the cast: asks a dead player and takes the scroll.
pub(crate) async fn raise(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (item, db_id): (u32, Option<i64>),
    skill: u32,
) -> io::Result<Vec<Vec<u8>>> {
    if !holds(db.clone(), visit, item, db_id).await? {
        return system_message("SMT_NO_ITEM", &[]);
    }
    let Some(asked) = raise_by_scroll(catalog, visit, skill)? else {
        return Ok(Vec::new());
    };
    let (owner, vitals) = (visit.character().Id, visit.vitals());
    let taken = with_database(db.clone(), move |store| {
        store
            .consume_healing_item(owner, item, db_id, vitals.hp, vitals.mp)
            .map_err(io::Error::other)
    })
    .await?;
    if !taken {
        withdraw_resurrection(visit, asked);
        return system_message("SMT_NO_ITEM", &[]);
    }
    let mut frames = used(catalog, visit, item)?;
    frames.extend(inventory::initial(db, catalog.clone(), visit).await?);
    Ok(frames)
}
