// SPDX-License-Identifier: AGPL-3.0-only
//! Infusions of noctenium: switched on from the bag, and taken from it by the skills.

use std::io;

use tera_assets::InfusionItem;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::S_PLAYER_CHANGE_NOCTAN_COUNT, wire::Packet};

use crate::{
    persistence::{Database, with_database},
    world::{Infused, Source, Visit},
};

async fn left(db: Database, owner: i32, item: u32) -> io::Result<u32> {
    let held = with_database(db, move |store| {
        store.amount_in_bag(owner, item).map_err(io::Error::other)
    });
    Ok(held.await?.try_into().unwrap_or(u32::MAX))
}

fn count(left: u32) -> io::Result<Vec<u8>> {
    let count = S_PLAYER_CHANGE_NOCTAN_COUNT {
        Count: left.try_into().unwrap_or(i32::MAX),
    };
    count.encode()
}

/// Switches the infusion `item` on, or off again; `None` when it is none. It stays in the bag.
pub(crate) async fn use_item(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    item: u32,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(infusion) = tera_assets::infusion_of_item(item) else {
        return Ok(None);
    };
    if visit.vitals().hp <= 0 || left(db, visit.character().Id, item).await? == 0 {
        return Ok(Some(Vec::new()));
    }
    if visit.has_abnormality(infusion.abnormality) {
        let ends = |id| id == infusion.abnormality;
        return visit.end_abnormalities(ends).map(Some);
    }
    let Some(lasts) = catalog.abnormality_duration(infusion.abnormality) else {
        return Ok(Some(Vec::new()));
    };
    visit
        .apply_abnormality(infusion.abnormality, lasts)
        .map(Some)
}

/// Tells the client what has changed about its noctenium since the last time.
pub(crate) async fn settle(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let (mut frames, new) = visit.noctenium_news()?;
    if let Some(infusion) = new {
        let left = left(db, visit.character().Id, infusion.item).await?;
        frames.push(count(left)?);
        if left == 0 {
            frames.extend(visit.end_abnormalities(|id| id == infusion.abnormality)?);
        }
    }
    Ok(frames)
}

/// What noctenium gives a cast of `skill` that starts now. An infusion pays for it; without
/// enough of it the cast has nothing.
pub(crate) async fn infuse(
    db: Database,
    visit: &mut Visit,
    skill: u32,
) -> io::Result<(Infused, Vec<Vec<u8>>)> {
    let nothing = (Infused::default(), Vec::new());
    if tera_assets::noctenium(visit.template_id(), skill).is_empty() {
        return Ok(nothing);
    }
    let Some(source) = visit.noctenium_source() else {
        return Ok(nothing);
    };
    let (infused, cost) = Infused::of(visit.template_id(), skill, visit.noctenium_variation());
    let Source::Infusion(InfusionItem { item, abnormality }) = source else {
        return Ok((infused, Vec::new()));
    };
    let owner = visit.character().Id;
    let (paid, left) = with_database(db, move |store| {
        let held = store.amount_in_bag(owner, item).map_err(io::Error::other)?;
        if held < u64::from(cost).max(1) {
            return Ok((false, held));
        }
        let paid = cost == 0
            || store
                .exchange(owner, &[(item, -(cost as i32))], 0)
                .map_err(io::Error::other)?
                .is_some();
        Ok((paid, held - if paid { u64::from(cost) } else { 0 }))
    })
    .await?;
    let mut frames = Vec::new();
    if cost > 0 && paid {
        frames.push(count(left.try_into().unwrap_or(u32::MAX))?);
    }
    if left == 0 {
        frames.extend(visit.end_abnormalities(|id| id == abnormality)?);
    }
    Ok((if paid { infused } else { nothing.0 }, frames))
}
