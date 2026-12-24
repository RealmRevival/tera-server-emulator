// SPDX-License-Identifier: AGPL-3.0-only
//! Teleport scrolls. The client asks where a scroll leads (`C_REQUEST_RET_VILLAGE_INFO`), shows
//! the region's name and uses the item after a yes. The reader casts the item's skill; the
//! scroll is used up together with the teleport at its end, so a cast that is broken off costs
//! nothing. The destination always comes from the item, never from the request.

use std::{io, sync::Arc, time::Duration};

use tera_database::{Container, Fare};
use tera_datacenter::{RecallTarget, RuntimeCatalog};
use tera_protocol::{packets::*, wire::Packet};

use crate::{
    achievements,
    combat::{Reading, ScrollEffect},
    persistence::{Database, with_database},
    social::system_message,
    world::{ItemCooldown, Visit},
};

/// A Safe Haven scroll read this close to where it leads is refused.
const ALREADY_THERE: f32 = 100.0;

/// A place and the name of its region (`StrSheet_Region`).
#[derive(Clone, Copy)]
struct Destination {
    zone: i32,
    xyz: [f32; 3],
    region: i32,
}

fn destination(visit: &Visit, target: RecallTarget) -> Option<Destination> {
    match target {
        RecallTarget::Haven => {
            let (zone, xyz) = visit.location();
            let point = tera_assets::scroll_point(zone, xyz)?;
            let away = point.continent != zone
                || tera_datacenter::distance_squared(point.xyz, xyz)
                    >= ALREADY_THERE * ALREADY_THERE;
            away.then_some(Destination {
                zone: point.continent,
                xyz: point.xyz,
                region: point.region,
            })
        }
        RecallTarget::Place {
            continent,
            xyz,
            region,
        } => Some(Destination {
            zone: continent,
            xyz,
            region,
        }),
        RecallTarget::Chosen => None,
    }
}

/// Where `target` leads this player. Nowhere while the story still keeps the class on its first
/// map and the place is on another one: nothing leads back there.
async fn reachable(
    db: Database,
    visit: &Visit,
    target: RecallTarget,
) -> io::Result<Option<Destination>> {
    let Some(place) = destination(visit, target) else {
        return Ok(None);
    };
    let away = place.zone != visit.location().0;
    let stays = away && super::confined(db, visit).await?;
    Ok((!stays).then_some(place))
}

pub(crate) async fn holds(
    db: Database,
    visit: &Visit,
    item: u32,
    db_id: Option<i64>,
) -> io::Result<bool> {
    let owner = visit.character().Id;
    with_database(db, move |store| {
        Ok(store
            .items(owner, Container::Inventory)
            .map_err(io::Error::other)?
            .iter()
            .any(|held| held.template == item && db_id.is_none_or(|id| id == held.db_id)))
    })
    .await
}

/// `C_REQUEST_RET_VILLAGE_INFO`: names the region a scroll in the player's bag leads to.
pub(super) async fn describe(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let request = C_REQUEST_RET_VILLAGE_INFO::decode(packet)?;
    if !holds(db.clone(), visit, request.ItemId, None).await? {
        return system_message("SMT_NO_ITEM", &[]);
    }
    let recall = catalog.items.recall(request.ItemId);
    let found = match recall {
        Some(recall) => reachable(db, visit, recall.target).await?,
        None => None,
    };
    Ok(vec![
        S_REPLY_RET_VILLAGE_INFO {
            ItemId: request.ItemId,
            DbId: request.DbId,
            Kind: request.Kind,
            Allowed: found.is_some(),
            Region: found.map_or(0, |found| found.region),
            // Teleport wards are not modelled; this reason says they cannot be used now.
            Reason: i32::from(recall.is_none()),
        }
        .encode()?,
    ])
}

/// Whether the living player may use `item` again.
pub(crate) fn ready(catalog: &RuntimeCatalog, visit: &Visit, item: u32) -> bool {
    visit.vitals().hp > 0 && !visit.airborne() && visit.item_ready(cooldown_key(catalog, item))
}

/// Starts reading `item`; `None` when it is no scroll.
pub(super) async fn read(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    item: u32,
    db_id: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(recall) = catalog
        .items
        .recall(item)
        .filter(|recall| recall.target != RecallTarget::Chosen)
    else {
        return Ok(None);
    };
    if !ready(catalog, visit, item) {
        return Ok(Some(Vec::new()));
    }
    if !holds(db.clone(), visit, item, db_id).await? {
        return system_message("SMT_NO_ITEM", &[]).map(Some);
    }
    if recall.peace_only && visit.combat.in_combat() {
        return system_message("SMT_BATTLE_CANT_USE_ITEM_THIS_STATUS", &[]).map(Some);
    }
    if reachable(db, visit, recall.target).await?.is_none() {
        return system_message("SMT_TOWN_TELEPORT_CANT_USE", &[]).map(Some);
    }
    cast(catalog, visit, item, db_id, recall.target).map(Some)
}

/// Casts the skill of `item`, which leads to `target` at its end.
pub(super) fn cast(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    item: u32,
    db_id: Option<i64>,
    target: RecallTarget,
) -> io::Result<Vec<Vec<u8>>> {
    let (Some(recall), Some(skill)) = (
        catalog.items.recall(item),
        catalog
            .items
            .link_skill(item)
            .and_then(|skill| u32::try_from(skill).ok()),
    ) else {
        return Ok(Vec::new());
    };
    let reading = Reading {
        item,
        db_id,
        effect: ScrollEffect::Teleport(target),
    };
    crate::combat::read_scroll(visit, skill, recall.cast_ms, reading)
}

fn cooldown_key(catalog: &RuntimeCatalog, item: u32) -> ItemCooldown {
    catalog
        .items
        .cooldown_group(item)
        .map_or(ItemCooldown::Item(item), ItemCooldown::Group)
}

/// The end of the cast: takes the scroll, counts its use for quest tasks and teleports its reader.
pub(crate) async fn arrive(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (item, db_id): (u32, Option<i64>),
    target: RecallTarget,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(place) = reachable(db.clone(), visit, target).await? else {
        return system_message("SMT_TOWN_TELEPORT_CANT_USE", &[]);
    };
    let fare = if tera_assets::is_reusable_travel_item(item) {
        Fare::Pass(item)
    } else {
        Fare::Item { item, db_id }
    };
    let heading = visit.heading();
    let Some(travel) = crate::teleports::travel_for(
        db.clone(),
        visit,
        (place.zone, place.xyz),
        heading,
        vec![fare],
    )
    .await?
    else {
        return system_message("SMT_NO_ITEM", &[]);
    };
    let mut frames = used(catalog, visit, item)?;
    // The journal is sent again on arrival.
    let (owner, class) = (visit.character().Id, visit.character().Class);
    let rules = catalog.clone();
    let progress = with_database(db.clone(), move |store| {
        let scope = crate::quests::engine::Scope::default();
        crate::quests::engine::credit(store, &rules, owner, class, scope, |_, task| {
            task.condition_item_credits(item)
        })
    })
    .await?;
    if !progress.is_empty() {
        frames.extend(progress.publish_awards(db, catalog.clone(), visit).await?);
    }
    frames.extend(travel);
    Ok(frames)
}

/// What the use of `item` starts: its cooldown, and achievements that count it.
pub(crate) fn used(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    item: u32,
) -> io::Result<Vec<Vec<u8>>> {
    visit
        .achievement_events
        .push(achievements::Event::ItemUsed(item));
    let cooldown = catalog.items.cooldown_sec(item);
    if cooldown <= 0 {
        return Ok(Vec::new());
    }
    visit.start_item_cooldown(
        cooldown_key(catalog, item),
        Duration::from_secs(cooldown as u64),
    );
    Ok(vec![
        S_START_COOLTIME_ITEM {
            ItemId: item,
            Cooldown: cooldown,
        }
        .encode()?,
    ])
}
