// SPDX-License-Identifier: AGPL-3.0-only
//! Pegasus flights. An NPC's menu shows the routes on the client's map, which requests contract
//! 14 by itself, or starts its only route at once. The fee is taken together with saving the
//! landing. The server then moves the rider along the client's path and tells everyone the time
//! every three seconds. A path over two continents loads the second map on the way.

use std::{io, sync::Arc, time::Duration};

use tera_assets::PegasusRoute;
use tera_database::Fare;
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use super::{Offer, close};
use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{Flight, Visit},
};

/// `S_USER_STATUS@Status` of a rider, and of a player at peace.
const FLYING: u32 = 3;
const AT_PEACE: u32 = 0;
/// Pause between two reports of the flight time.
const SYNC_INTERVAL: Duration = Duration::from_millis(3_000);
/// `S_SYNC_PEGASUS_TIME@Stage` while the map changes; the stages of a path are 0 and 1.
const CHANGING_MAP: i32 = 2;

fn routes(menu: i32) -> impl Iterator<Item = &'static PegasusRoute> {
    tera_assets::pegasus_routes()
        .iter()
        .filter(move |route| route.menu == menu)
}

/// The menu entry of an NPC: shows its routes, or starts the only one if it needs no map.
pub(crate) async fn open(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    menu: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let mut all = routes(menu);
    if let (Some(route), None) = (all.next(), all.next())
        && route.direct
    {
        return ride(db, catalog, visit, route).await;
    }
    visit.contracts.pegasus_map = Some((menu, visit.location().1));
    Ok(vec![
        S_SHOW_PEGASUS_MAP {
            Routes: routes(menu)
                .map(|route| PegasusRouteEntry {
                    Route: route.route,
                    Fee: route.fee as i32,
                    StartRegion: route.start_region,
                    DestinationRegion: route.destination_region,
                    Level: route.min_level,
                })
                .collect(),
        }
        .encode()?,
    ])
}

/// The client's contract request after it has opened the map, as long as the player still stands
/// where the menu was.
pub(super) fn show_map(visit: &mut Visit) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some((menu, chosen_at)) = visit.contracts.pegasus_map.take() else {
        return Ok(None);
    };
    if super::is_away(visit, chosen_at) {
        return Ok(Some(Vec::new()));
    }
    let frames = super::open(visit, Offer::Pegasus { menu })?;
    if let Some(open) = &mut visit.contracts.travel {
        open.opened_at = chosen_at;
    }
    Ok(Some(frames))
}

/// `C_RIDE_PEGASUS`: a route of the open map, which it closes.
pub(super) async fn choose(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let id = C_RIDE_PEGASUS::decode(packet)?.Route;
    let Some(Offer::Pegasus { menu }) = visit.contracts.travel.map(|open| open.offer) else {
        return Ok(Vec::new());
    };
    let mut frames = close(visit)?;
    if let Some(route) = routes(menu).find(|route| route.route == id) {
        frames.extend(ride(db, catalog, visit, route).await?);
    }
    Ok(frames)
}

async fn ride(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    route: &PegasusRoute,
) -> io::Result<Vec<Vec<u8>>> {
    let (Some(landing), Some(pegasus)) = (
        catalog
            .flight_path(route.path)
            .and_then(|path| path.landing()),
        catalog.pegasus(route.path),
    ) else {
        return Ok(Vec::new());
    };
    if super::occupied(visit) || visit.character().Level < route.min_level {
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let (zone, xyz, heading) = landing;
    let fee = route.fee;
    let paid = with_database(db.clone(), move |store| {
        store
            .depart(owner, (zone, xyz), heading, &[Fare::Gold(fee)])
            .map_err(io::Error::other)
    })
    .await?;
    if !paid {
        return system_message("SMT_INVEN_NOT_ENOUGH_MONEY", &[]);
    }
    let mut frames = super::end_dealings(visit)?;
    frames.extend(inventory::initial(db, catalog.clone(), visit).await?);
    if visit.mount_id != 0 {
        frames.extend(visit.set_mount(0, 0)?);
        frames.push(visit.build_stat_update().encode()?);
    }
    frames.extend(crate::combat::leave_fight(visit)?);
    visit.take_off(Flight {
        path: route.path,
        pegasus,
        stage: 0,
        started: None,
        next_sync: None,
        landing,
    });
    frames.push(status(visit, FLYING)?);
    frames.extend(begin_stage(&catalog, visit)?);
    Ok(frames)
}

/// Sends a frame to everyone who sees the rider, and returns it for the rider.
fn show(visit: &Visit, frame: Vec<u8>) -> Vec<u8> {
    visit.broadcast_space_except(&frame);
    frame
}

fn status(visit: &Visit, status: u32) -> io::Result<Vec<u8>> {
    let frame = S_USER_STATUS {
        GameId: visit.game_id(),
        Status: status,
        BySkill: false,
    }
    .encode()?;
    Ok(show(visit, frame))
}

/// Takes the rider off the Pegasus where it is.
fn dismount(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let end = S_END_PEGASUS {
        GameId: visit.game_id(),
    }
    .encode()?;
    let frames = vec![status(visit, AT_PEACE)?, show(visit, end)];
    visit.touch_down();
    Ok(frames)
}

fn sync(visit: &Visit, flight: &Flight, stage: i32, elapsed_ms: u32) -> io::Result<Vec<u8>> {
    let frame = S_SYNC_PEGASUS_TIME {
        GameId: visit.game_id(),
        Path: flight.path,
        Stage: stage,
        ElapsedMs: elapsed_ms as i32,
    }
    .encode()?;
    Ok(show(visit, frame))
}

fn mount(visit: &Visit, flight: &Flight) -> io::Result<Vec<u8>> {
    let frame = S_START_PEGASUS {
        GameId: visit.game_id(),
        Pegasus: flight.pegasus,
    }
    .encode()?;
    Ok(show(visit, frame))
}

/// Starts the stage that waits for its map, or the first one.
pub(crate) fn begin_stage(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(mut flight) = visit.flight.filter(|flight| flight.started.is_none()) else {
        return Ok(Vec::new());
    };
    let stage = catalog
        .flight_path(flight.path)
        .and_then(|path| path.stages.get(flight.stage));
    let Some((stage, (xyz, heading))) = stage.and_then(|stage| Some((stage, stage.at(0)?))) else {
        visit.touch_down();
        return Ok(Vec::new());
    };
    let now = Instant::now();
    let end = now + Duration::from_millis(u64::from(stage.duration_ms()));
    flight.started = Some(now);
    flight.next_sync = Some((now + SYNC_INTERVAL).min(end));
    visit.flight = Some(flight);
    visit.fly_to(xyz, heading)?;
    Ok(vec![
        mount(visit, &flight)?,
        sync(visit, &flight, flight.stage as i32, 0)?,
    ])
}

/// What a report of the flight time leads to.
pub(crate) struct Progress {
    pub(crate) frames: Vec<Vec<u8>>,
    /// The rider stands on the ground of the same map again.
    pub(crate) landed: bool,
}

/// Moves the rider to where the flight is now, and on to the next stage or the landing at its
/// end.
pub(crate) fn tick(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Progress> {
    let mut progress = Progress {
        frames: Vec::new(),
        landed: false,
    };
    let Some(mut flight) = visit.flight else {
        return Ok(progress);
    };
    let (Some(started), Some(path)) = (flight.started, catalog.flight_path(flight.path)) else {
        return Ok(progress);
    };
    // Nothing can attack a rider, but a rider who dies all the same dies here: a death must not
    // travel on to the next map, which would bring the player back to life.
    if visit.vitals().hp <= 0 {
        progress.frames = dismount(visit)?;
        progress.landed = true;
        return Ok(progress);
    }
    let stage = &path.stages[flight.stage];
    let end = stage.duration_ms();
    let now = Instant::now();
    let elapsed = u32::try_from((now - started).as_millis())
        .unwrap_or(u32::MAX)
        .min(end);
    if let Some((xyz, heading)) = stage.at(elapsed) {
        visit.fly_to(
            xyz,
            if elapsed == end {
                stage.heading
            } else {
                heading
            },
        )?;
    }
    // Who comes into view on the way sees the Pegasus from here on; the client ignores a second
    // start.
    visit.broadcast_space_except(
        &S_START_PEGASUS {
            GameId: visit.game_id(),
            Pegasus: flight.pegasus,
        }
        .encode()?,
    );
    progress
        .frames
        .push(sync(visit, &flight, flight.stage as i32, elapsed)?);
    if elapsed < end {
        let landing = started + Duration::from_millis(u64::from(end));
        flight.next_sync = Some((now + SYNC_INTERVAL).min(landing));
        visit.flight = Some(flight);
        return Ok(progress);
    }
    if let Some(next) = path.stages.get(flight.stage + 1)
        && let Some((xyz, heading)) = next.at(0)
    {
        progress.frames.push(sync(visit, &flight, CHANGING_MAP, 0)?);
        progress
            .frames
            .extend(visit.teleport_to(next.continent, xyz, heading)?);
        visit.flight = Some(Flight {
            stage: flight.stage + 1,
            started: None,
            next_sync: None,
            ..flight
        });
        return Ok(progress);
    }
    progress.frames.extend(dismount(visit)?);
    let (zone, xyz, heading) = flight.landing;
    if zone == visit.location().0 {
        progress.frames.extend(visit.fetch_followers()?);
        progress.landed = true;
    } else {
        progress
            .frames
            .extend(visit.teleport_to(zone, xyz, heading)?);
    }
    Ok(progress)
}
