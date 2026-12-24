// SPDX-License-Identifier: AGPL-3.0-only
//! Emotes that come with a costume. The client shows them on a page of their own as soon as it is
//! told which the character has.

use std::io;

use tera_database::Container;
use tera_protocol::{packets::*, wire::Packet};

use crate::{
    persistence::{Database, with_database},
    world::Visit,
};

/// The profile slots for costumes: on the body and on the back.
const COSTUMES: [u32; 2] = [17, 18];

/// Tells the player which emotes the costumes `worn` on body and back give, if that has
/// changed.
pub(crate) fn sync(visit: &mut Visit, worn: [u32; 2]) -> io::Result<Option<Vec<u8>>> {
    let character = visit.character();
    let (race, gender) = (character.Race, character.Gender);
    let emotes = visit
        .catalog_handle()
        .items
        .costume_emotes(&worn, race, gender);
    if emotes == visit.costume_emotes {
        return Ok(None);
    }
    let list = emotes
        .iter()
        .map(|&id| SocialId { Id: id as i32 })
        .collect();
    visit.costume_emotes = emotes;
    S_AVAILABLE_SOCIAL_LIST { Emotes: list }.encode().map(Some)
}

/// The same for a character that has just entered the world.
pub(crate) async fn enter(db: Database, visit: &mut Visit) -> io::Result<Option<Vec<u8>>> {
    let owner = visit.character().Id;
    let worn = with_database(db, move |store| {
        store
            .items(owner, Container::Equipment)
            .map_err(io::Error::other)
    })
    .await?;
    let costume = |slot| worn.iter().find(|item| item.position.slot == slot);
    let costumes = COSTUMES.map(|slot| costume(slot).map_or(0, |item| item.template));
    sync(visit, costumes)
}
