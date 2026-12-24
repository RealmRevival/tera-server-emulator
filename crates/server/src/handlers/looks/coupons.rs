// SPDX-License-Identifier: AGPL-3.0-only
//! Coupons for hair, hair colours, skin and faces (contract 92). The player chooses one of the
//! styles the coupon has for its race and gender, or the server draws one. The coupon goes with
//! the first try. Some let the player keep the old look after seeing the new one.

use std::sync::atomic::{AtomicI32, Ordering};

use tera_database::{BodyOutcome, NewFace, Voucher};
use tera_datacenter::FacePart;
use tera_protocol::{packets::*, wire::Packet};

use super::*;
use crate::{handlers::enchanting, inventory, persistence::with_database, social::system_message};

pub(crate) const CONTRACT: i32 = 92;
static NEXT_ID: AtomicI32 = AtomicI32::new(90_000);

/// The open coupon. The client may leave the window without a word, so it never counts as taken.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Window {
    pub id: i32,
    coupon: Offer,
    /// The look that was paid for and waits for a yes.
    chosen: Option<[u8; 8]>,
}

pub(super) async fn open(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    offer: Offer,
) -> io::Result<Vec<Vec<u8>>> {
    let body = (visit.character().Race, visit.character().Gender);
    let looks = catalog.items.looks();
    let styles = looks
        .coupon(offer.item)
        .and_then(|coupon| coupon.styles(body));
    if styles.is_none() {
        let name = format!("@item:{}", offer.item);
        let message = "SMT_CANNOT_USE_CHANGE_GENDER_ITEM";
        return system_message(message, &[("ItemName", &name)]);
    }
    if visit.vitals().hp <= 0 || visit.combat.in_combat() || !holds(db, visit, offer).await? {
        return system_message("SMT_CANT_USE_ITEM_NOW", &[]);
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.coupon = Some(Window {
        id,
        coupon: offer,
        chosen: None,
    });
    let mut frames = enchanting::opened(visit, CONTRACT, id)?;
    let start = S_CHANGE_LOOKS_PREMIUM_START {
        ContractId: id,
        Item: offer.item as i32,
    };
    frames.push(start.encode()?);
    Ok(frames)
}

/// Uses the coupon up for the style the player chose, or for one that the server draws.
pub(super) async fn try_on(
    ctx: &ServerContext,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let request = C_CHANGE_LOOKS_PREMIUM_TRY::decode(packet)?;
    let open = visit.contracts.coupon;
    let Some(mut window) = open.filter(|open| open.id == request.ContractId) else {
        return Ok(Vec::new());
    };
    let now = visit.character().Appearance;
    let body = (visit.character().Race, visit.character().Gender);
    let looks = ctx.catalog.items.looks();
    let coupon = looks.coupon(window.coupon.item);
    let Some((coupon, styles)) = coupon.and_then(|it| Some((it, it.styles(body)?))) else {
        return Ok(Vec::new());
    };
    let wanted = request.Choices.first().map(|choice| choice.Id);
    let style = if coupon.drawn {
        // Never the look the character has, unless there is no other.
        let others: Vec<_> = styles
            .iter()
            .filter(|style| !style.is_worn(coupon.part, now))
            .collect();
        let roll = getrandom::u32().unwrap_or_default() as usize;
        others
            .get(roll % others.len().max(1))
            .copied()
            .or_else(|| styles.first())
    } else {
        styles
            .iter()
            .find(|style| Some(i32::from(style.id)) == wanted)
    };
    let Some(style) = style else {
        return Ok(Vec::new());
    };
    let chosen = style.on(coupon.part, now);
    if window.chosen.is_some() || !holds(ctx.db.clone(), visit, window.coupon).await? {
        return system_message("SMT_CANT_USE_ITEM_NOW", &[]);
    }
    let waits = coupon.may_refuse;
    let face = NewFace {
        appearance: if waits { now } else { chosen },
        details: None,
    };
    if !put_on(ctx, visit, Some(window.coupon), face).await? {
        return system_message("SMT_CANT_USE_ITEM_NOW", &[]);
    }
    window.chosen = waits.then_some(chosen);
    let result = S_CHANGE_LOOKS_PREMIUM_RESULT {
        ContractId: window.id,
        Choice: i32::from(style.id),
    };
    let mut frames = vec![result.encode()?];
    if waits {
        visit.contracts.coupon = Some(window);
    } else {
        visit.contracts.coupon = None;
        frames.extend(shown(visit)?);
        frames.push(enchanting::cancelled(visit, CONTRACT, window.id)?);
    }
    frames.extend(inventory::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
    Ok(frames)
}

/// The player keeps the new look.
pub(super) async fn keep(
    ctx: &ServerContext,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let request = C_COMMIT_FACE_BONE_DATA::decode(packet)?;
    let open = visit.contracts.coupon;
    let open = open.filter(|open| open.id == request.ContractId);
    let Some((window, chosen)) = open.and_then(|open| Some((open, open.chosen?))) else {
        return Ok(Vec::new());
    };
    let part = ctx.catalog.items.looks().coupon(window.coupon.item);
    // Only a new face comes with new sliders.
    let details = part.is_some_and(|coupon| coupon.part == FacePart::Face)
        && request.Details.len() == visit.character().Details.len();
    let face = NewFace {
        appearance: chosen,
        details: details.then_some(request.Details),
    };
    visit.contracts.coupon = None;
    if !put_on(ctx, visit, None, face).await? {
        return Ok(Vec::new());
    }
    let mut frames = shown(visit)?;
    frames.push(enchanting::cancelled(visit, CONTRACT, window.id)?);
    Ok(frames)
}

/// Closes the window. What was tried on and not kept is gone, and so is the coupon.
pub(super) fn cancel(visit: &mut Visit, packet: &[u8]) -> io::Result<Option<Vec<Vec<u8>>>> {
    let request = C_CANCEL_CONTRACT::decode(packet)?;
    if request.Type != CONTRACT {
        return Ok(None);
    }
    let open = visit.contracts.coupon.take_if(|open| open.id == request.Id);
    let ended = open.map(|open| enchanting::cancelled(visit, CONTRACT, open.id));
    ended.transpose().map(|frame| Some(Vec::from_iter(frame)))
}

async fn put_on(
    ctx: &ServerContext,
    visit: &mut Visit,
    coupon: Option<Offer>,
    face: NewFace,
) -> io::Result<bool> {
    let owner = visit.character().Id;
    let voucher = coupon.map(|coupon| Voucher {
        item: coupon.item,
        instance: coupon.instance,
    });
    let new = face.clone();
    let outcome = with_database(ctx.db.clone(), move |store| {
        store
            .change_face(owner, voucher, &new)
            .map_err(io::Error::other)
    });
    let changed = outcome.await? == BodyOutcome::Changed;
    if changed {
        visit.set_face(face.appearance, face.details);
    }
    Ok(changed)
}

/// Shows the look of the character to itself and to everybody near.
fn shown(visit: &Visit) -> io::Result<Vec<Vec<u8>>> {
    let character = visit.character();
    let frame = S_USER_CHANGE_FACE_CUSTOM {
        Details: character.Details.clone(),
        GameId: visit.game_id(),
        Appearance: character.Appearance,
    }
    .encode()?;
    visit.tell_viewers(&frame);
    Ok(vec![frame])
}
