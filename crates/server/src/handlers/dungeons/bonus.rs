// SPDX-License-Identifier: AGPL-3.0-only
//! What dungeons give their players while they are inside (`services/dungeon_bonuses.tsv`): by how
//! many they are, and to those who have seldom cleared it. While one of these is there, the last
//! boss gives everybody more.

use std::{io, time::Duration};

use tera_assets::{dungeon_bonus, is_dungeon_bonus};
use tokio::time::Instant;

use crate::{
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Who has cleared a dungeon less often than this is a rookie there.
const CLEARS: u32 = 10;
/// Whether somebody with so many clears of a dungeon is a rookie there.
pub(crate) fn is_rookie(clears: u32) -> bool {
    clears < CLEARS
}

/// How often the company is counted.
const PAUSE: Duration = Duration::from_secs(1);

/// What a session knows of the bonuses of the dungeon it is in.
#[derive(Default)]
pub(crate) struct Bonus {
    rookie: bool,
    /// The player knows that a rookie is with it.
    told: bool,
    next: Option<Instant>,
}

impl Bonus {
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.next
    }
}

/// Begins the bonuses of the place the player has come to, and ends those of the last one.
pub(crate) async fn on_arrival(db: Database, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let (owner, zone) = (visit.character().Id, visit.location().0);
    visit.dungeon_bonus = Bonus::default();
    let Some(bonus) = dungeon_bonus(zone).filter(|_| !visit.is_guest_here()) else {
        return visit.end_abnormalities(is_dungeon_bonus);
    };
    let clears = with_database(db, move |store| {
        store.dungeon_clears(owner).map_err(io::Error::other)
    })
    .await?;
    let cleared = clears.iter().find(|(dungeon, _)| *dungeon == zone);
    let rookie = cleared.is_none_or(|(_, times)| is_rookie(*times));
    visit.dungeon_bonus.rookie = rookie;
    let mut frames = Vec::new();
    // The resurrection is there once in each copy, however often the player goes in and out.
    if rookie && visit.is_welcomed(visit.run_key(zone)) {
        let catalog = visit.catalog.clone();
        let once = bonus.rookie.iter().copied();
        for id in once.filter(|&id| catalog.abnormality_rebirth(id).is_some()) {
            frames.extend(give(visit, id)?);
        }
    }
    frames.extend(renew(visit)?);
    Ok(frames)
}

/// Gives what fits the company of the moment and takes back the rest.
pub(crate) fn renew(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(bonus) = dungeon_bonus(visit.location().0) else {
        visit.dungeon_bonus = Bonus::default();
        return visit.end_abnormalities(is_dungeon_bonus);
    };
    visit.dungeon_bonus.next = Some(Instant::now() + PAUSE);
    if visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    let catalog = visit.catalog.clone();
    let rookie = visit.dungeon_bonus.rookie;
    let (players, accompanied) = visit.company(&bonus.rookie);
    let mut wanted: Vec<u32> = Vec::new();
    if rookie {
        let lasting = bonus.rookie.iter().copied();
        wanted.extend(lasting.filter(|&id| catalog.abnormality_rebirth(id).is_none()));
    }
    let lucky = !bonus.party.is_empty() && (rookie || accompanied);
    if lucky {
        wanted.extend(&bonus.party);
    }
    let steps = bonus.by_players.iter();
    let fits = steps.filter(|(least, most, _)| (*least..=*most).contains(&players));
    wanted.extend(fits.flat_map(|(_, _, ids)| ids));

    let mut frames = visit.end_abnormalities(|id| {
        let once = rookie && catalog.abnormality_rebirth(id).is_some();
        is_dungeon_bonus(id) && !wanted.contains(&id) && !once
    })?;
    for id in wanted {
        if !visit.has_abnormality(id) {
            frames.extend(give(visit, id)?);
        }
    }
    let lucky = lucky && bonus.party.iter().any(|&id| visit.has_abnormality(id));
    if lucky && !std::mem::replace(&mut visit.dungeon_bonus.told, true) {
        frames.extend(system_message("SMT_GET_DUNGEON_NEWBIE_BONUS", &[])?);
    }
    Ok(frames)
}

fn give(visit: &mut Visit, id: u32) -> io::Result<Vec<Vec<u8>>> {
    match visit.catalog.abnormality_duration(id) {
        Some(duration) => visit.apply_abnormality(id, duration),
        None => Ok(Vec::new()),
    }
}
