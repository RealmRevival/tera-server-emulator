// SPDX-License-Identifier: AGPL-3.0-only
//! "Neophyte Resuscitation": in many dungeons the dead may get up where they lie for gold
//! (`services/dungeon_retries.tsv`), each player for itself. It brings all HP and MP, a battle
//! elixir for the class and some seconds of invincibility. The fight goes on as it is: whether a
//! boss has given up meanwhile is its own business.
//!
//! The offer (`S_SHOW_DUNGEON_RETRY_UI`) comes with the death and again a few seconds after the
//! player has declined it (`C_CANCEL_DUNGEON_RETRY`). How often somebody has used it belongs to the
//! copy of the dungeon, so nobody gets more by going out and in.

use std::{io, sync::Arc, time::Duration};

use tera_assets::DungeonRetry;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    combat::get_up_for,
    npcs::WorldNpcs,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

type Frames = io::Result<Vec<Vec<u8>>>;

/// The retry the dead player may use now, and how often it has done so in this copy.
async fn open(
    db: &Database,
    npcs: &WorldNpcs,
    visit: &Visit,
) -> io::Result<Option<(&'static DungeonRetry, u32)>> {
    let (dungeon, space) = (visit.location().0, visit.world_space());
    let retry = tera_assets::dungeon_retry(dungeon).filter(|_| space.copy().is_some());
    let Some(retry) = retry.filter(|_| visit.vitals().hp <= 0 && !visit.in_battleground()) else {
        return Ok(None);
    };
    let owner = visit.character().Id;
    let used = npcs.lock().retries(space, owner);
    if used >= retry.uses {
        return Ok(None);
    }
    let clears = with_database(db.clone(), move |store| {
        store.dungeon_clears(owner).map_err(io::Error::other)
    })
    .await?;
    let cleared = clears.iter().find(|(id, _)| *id == dungeon);
    let open = cleared.is_none_or(|(_, clears)| *clears < retry.clears_below);
    Ok(open.then_some((retry, used)))
}

fn window(retry: &DungeonRetry, used: u32) -> Frames {
    let window = S_SHOW_DUNGEON_RETRY_UI {
        Retry: retry.id,
        Price: retry.price(used),
        Used: used as i32,
    };
    Ok(vec![window.encode()?])
}

/// Offers the retry to a player who has died, or who has declined it a while ago.
pub(crate) async fn offer(db: &Database, npcs: &WorldNpcs, visit: &mut Visit) -> Frames {
    visit.retry_again = None;
    match open(db, npcs, visit).await? {
        Some((retry, used)) => window(retry, used),
        None => Ok(Vec::new()),
    }
}

/// The player would rather wait or go back: the ordinary window opens, and the offer comes again.
pub(crate) fn decline(visit: &mut Visit) -> Frames {
    let offered = tera_assets::dungeon_retry(visit.location().0).is_some();
    if visit.vitals().hp > 0 || !offered || visit.in_battleground() {
        return Ok(Vec::new());
    }
    let again = Duration::from_secs(tera_assets::constant("dungeon_retry_again_sec") as u64);
    visit.retry_again = Some(Instant::now() + again);
    let mut frames = vec![visit.death_window().encode()?];
    frames.extend(system_message(
        "SMT_SHOW_DUNGEON_RETRY_CANCEL_REACTION",
        &[],
    )?);
    Ok(frames)
}

/// Gets the player up where it lies, for the price of the offer.
pub(crate) async fn accept(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
) -> Frames {
    if visit.vitals().hp > 0 || visit.death_pending() {
        return Ok(Vec::new());
    }
    let Some((retry, used)) = open(&db, npcs, visit).await? else {
        return Ok(vec![visit.death_window().encode()?]);
    };
    let (vitals, space) = (visit.vitals(), visit.world_space());
    let pools = (vitals.max_hp, vitals.max_mp);
    let price = retry.price(used);
    let paid = get_up_for(db, catalog.clone(), visit, pools, (0, price)).await?;
    let Some(mut frames) = paid else {
        let mut frames = system_message("SMT_NOT_ENOUGH_MONEY", &[])?;
        frames.extend(window(retry, used)?);
        return Ok(frames);
    };
    visit.retry_again = None;
    // Somebody else's offer has become needless.
    visit.take_resurrection();
    npcs.lock().note_retry(space, visit.character().Id);
    for &gift in retry.gifts(visit.character().Class) {
        if let Some(duration_ms) = catalog.abnormality_duration(gift) {
            frames.extend(visit.apply_abnormality(gift, duration_ms)?);
        }
    }
    Ok(frames)
}
