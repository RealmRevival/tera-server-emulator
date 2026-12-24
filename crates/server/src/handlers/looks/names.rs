// SPDX-License-Identifier: AGPL-3.0-only
//! A new name for a character, for a Name Change Voucher. The client asks whether the name is
//! free, lets the player confirm it and asks for the change.

use tera_database::{NameOutcome, Voucher};
use tera_protocol::{packets::*, wire::Packet};

use super::*;
use crate::{
    handlers::{lobby, social},
    inventory,
    persistence::with_database,
    social::system_message,
};

const FREE: i32 = 0;
const TAKEN: i32 = 1;
const FORBIDDEN: i32 = 2;

/// Why the character cannot change its name now. The client asks for party, match and duel before
/// it shows the window. Trades and talks about a price show both names until they end.
fn refusal(visit: &Visit) -> Option<&'static str> {
    let me = visit.character().Id;
    if !visit.party_member_names().is_empty() {
        return Some("SMT_CHANGENAME_IMPOSSIBLE_1");
    }
    let online = visit.online().lock();
    let player = online.players.get(&me);
    if online.is_in_battleground(me) {
        Some("SMT_CHANGENAME_IMPOSSIBLE_2")
    } else if player.is_some_and(|player| player.duel.is_some()) {
        Some("SMT_CHANGENAME_IMPOSSIBLE_3")
    } else if online.is_trading(me) || online.haggling.talks(me) {
        Some("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT")
    } else {
        None
    }
}

/// Opens the window for the new name.
pub(super) async fn open(
    db: Database,
    visit: &mut Visit,
    offer: Offer,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 || !holds(db, visit, offer).await? {
        return Ok(Vec::new());
    }
    if let Some(message) = refusal(visit) {
        return system_message(message, &[]);
    }
    visit.contracts.new_name = Some(offer);
    Ok(vec![S_OPEN_CHANGE_CHARACTER_NAME_POPUP {}.encode()?])
}

fn answer(result: i32) -> io::Result<Vec<Vec<u8>>> {
    Ok(vec![
        S_RESULT_USABLE_CHARACTER_NAME { Result: result }.encode()?,
    ])
}

/// Tells whether the character may have a name.
pub(super) async fn check(
    ctx: &ServerContext,
    visit: &Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let name = C_REQUEST_USABLE_CHARACTER_NAME::decode(packet)?.Name;
    if visit.contracts.new_name.is_none() {
        return Ok(Vec::new());
    }
    if !lobby::is_name(&name) {
        return answer(FORBIDDEN);
    }
    let free = with_database(ctx.db.clone(), move |store| {
        store.name_available(&name).map_err(io::Error::other)
    });
    answer(if free.await? { FREE } else { TAKEN })
}

/// Gives the character its new name and uses the voucher up.
pub(super) async fn change(
    ctx: &ServerContext,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let name = C_REQUEST_CHANGE_CHARACTER_NAME::decode(packet)?.Name;
    let Some(offer) = visit.contracts.new_name else {
        return Ok(Vec::new());
    };
    if !lobby::is_name(&name) {
        return answer(FORBIDDEN);
    }
    if let Some(message) = refusal(visit) {
        return system_message(message, &[]);
    }
    if visit.vitals().hp <= 0 || !holds(ctx.db.clone(), visit, offer).await? {
        visit.contracts.new_name = None;
        return system_message("SMT_CANT_USE_ITEM_NOW", &[]);
    }
    let (owner, new) = (visit.character().Id, name.clone());
    let voucher = Voucher {
        item: offer.item,
        instance: offer.instance,
    };
    let outcome = with_database(ctx.db.clone(), move |store| {
        store
            .change_character_name(owner, voucher, &new)
            .map_err(io::Error::other)
    });
    match outcome.await? {
        NameOutcome::Changed => visit.contracts.new_name = None,
        // Somebody was faster: the client asks for another one.
        NameOutcome::Taken => return answer(TAKEN),
        NameOutcome::NoVoucher => {
            visit.contracts.new_name = None;
            return system_message("SMT_CANT_USE_ITEM_NOW", &[]);
        }
    }
    let renamed = S_USER_CHANGE_NAME {
        Name: name.clone(),
        GameId: visit.game_id(),
    };
    visit.rename(name);
    visit.tell_viewers(&renamed.encode()?);
    social::renamed(ctx, owner).await?;
    guild::renamed(ctx, owner).await?;
    let mut frames = vec![S_RESULT_CHANGE_CHARACTER_NAME { Success: true }.encode()?];
    frames.extend(inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
    Ok(frames)
}
