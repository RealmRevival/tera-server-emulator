// SPDX-License-Identifier: AGPL-3.0-only
//! Clothes of partners. The partner that is out puts on a piece that is made for its kind. The
//! first time binds the piece, so the client asks for the contract of `handlers/binding.rs` then.

use tera_database::{Clothes, Container, DressOutcome, UndressOutcome};

use super::*;

/// The partner that is out, if it can wear `item`; else the message for the player.
fn wearer(catalog: &RuntimeCatalog, visit: &Visit, item: u32) -> Result<u64, &'static str> {
    let partner = visit.companion().filter(|actor| actor.Type == 1);
    let Some(partner) = partner else {
        return Err("SMT_CANNOT_EQUIP_PARTNER_STYLE_DESPAWN");
    };
    let style = catalog.items.companion_style(item);
    let template = catalog.companions.get(partner.ServantId);
    let fits = template.zip(style).is_some_and(|(template, style)| {
        let mut styles = template.styles.iter();
        styles.any(|&one| one == style)
    });
    if fits {
        Ok(partner.CompanionId)
    } else {
        Err("SMT_CANNOT_EQUIP_PARTNER_STYLE_MISMATCH")
    }
}

/// Which partner the player is asked to dress in `item`, a piece of clothing that is not bound
/// yet; or the answer to a player who cannot.
pub(crate) fn may_dress(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    item: u32,
) -> io::Result<Result<u64, Vec<Vec<u8>>>> {
    Ok(match wearer(catalog, visit, item) {
        Ok(partner) => Ok(partner),
        Err(refusal) => Err(system_message(refusal, &[])?),
    })
}

pub(super) async fn equip(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_EQUIP_SERVANT_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let container = match request.Pocket {
        0 => Container::Inventory,
        1 => Container::Pocket,
        _ => return Ok(Vec::new()),
    };
    let owner = visit.character().Id;
    let bag = with_database(db.clone(), move |store| {
        store.items(owner, container).map_err(io::Error::other)
    })
    .await?;
    let Some(item) = bag
        .into_iter()
        .find(|item| item.position.slot == request.Slot)
    else {
        return Ok(Vec::new());
    };
    if catalog.items.companion_style(item.template).is_none() {
        return Ok(Vec::new());
    }
    let stack = StackRef::new(item.db_id, item.template);
    if visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    if !item.soulbound && catalog.items.binds_when_worn(item.template) {
        return system_message("SMT_CANT_UNBIND_NOT_BOUND", &[]);
    }
    let clothes = Clothes {
        db_id: item.db_id,
        template: item.template,
    };
    dress(db, catalog, visit, clothes, None).await
}

/// Puts `clothes` on the partner that is out, which has to be `agreed` when the player was asked
/// about one. All else is checked again: time has passed since the question.
pub(crate) async fn dress(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    clothes: Clothes,
    agreed: Option<u64>,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    let partner = match wearer(&catalog, visit, clothes.template) {
        Ok(partner) if agreed.is_none_or(|agreed| agreed == partner) => partner,
        Ok(_) => return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]),
        Err(refusal) => return system_message(refusal, &[]),
    };
    let owner = visit.character().Id;
    let outcome = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        store
            .dress_companion(owner, partner as i64, clothes.db_id, now)
            .map_err(io::Error::other)
    })
    .await?;
    match outcome {
        DressOutcome::Dressed => {}
        DressOutcome::BagFull => return system_message("SMT_INVEN_FULL", &[]),
        DressOutcome::Nothing => return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]),
    }
    let item = clothes.template as i32;
    visit.change_companion(|actor| actor.StyleItem = item);
    let news = S_EQUIP_SERVANT_ITEM {
        Success: true,
        GameId: visit.companion().map_or(0, |actor| actor.GameId),
        Item: item,
        DbId: clothes.db_id,
    }
    .encode()?;
    visit.tell_viewers(&news);
    let mut frames = vec![news];
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

/// Takes off what a companion wears, also of one that is not out.
pub(super) async fn unequip(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_UNEQUIP_SERVANT_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    let (owner, id) = (visit.character().Id, request.CompanionId as i64);
    let outcome = with_database(db.clone(), move |store| {
        store.undress_companion(owner, id).map_err(io::Error::other)
    })
    .await?;
    match outcome {
        UndressOutcome::Undressed => {}
        UndressOutcome::BagFull => return system_message("SMT_INVEN_FULL", &[]),
        UndressOutcome::Nothing => return Ok(Vec::new()),
    }
    let out = visit.companion();
    let out = out.filter(|actor| actor.CompanionId == request.CompanionId);
    let news = S_UNEQUIP_SERVANT_ITEM {
        GameId: out.as_ref().map_or(0, |actor| actor.GameId),
        CompanionId: request.CompanionId,
    }
    .encode()?;
    if out.is_some() {
        visit.change_companion(|actor| actor.StyleItem = 0);
        visit.tell_viewers(&news);
    }
    let mut frames = vec![news];
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}
