// SPDX-License-Identifier: AGPL-3.0-only
//! A companion takes the look of another one, which is gone after that. It costs a Companion
//! Appearance Change Voucher.

use tera_database::{LookOutcome, Remodel};

use super::*;

/// The Companion Appearance Change Voucher.
const VOUCHER: u32 = 300;

/// The companions the window offers: all of them.
pub(super) async fn offer(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let list = owned(db, visit).await?.into_iter();
    let entries = list.filter_map(|companion| {
        let template = catalog.companions.get(companion.template)?;
        Some(ServantLook {
            Name: shown_name(&companion, template),
            CompanionId: companion.id as u64,
            Type: wire_type(template),
            ServantId: companion.template,
            Level: companion.level,
            Exp: companion.exp,
            Energy: companion.energy,
            MaxEnergy: template.max_energy,
            Fellowship: companion.fellowship,
            SlotOrder: companion.slot_order,
            StyleItem: companion.clothes.map_or(0, |worn| worn.template as i32),
            Timed: companion.expires_at > 0,
            ChangedLook: companion.look,
        })
    });
    let answer = S_REQUEST_CHANGE_LOOKS_SERVANT {
        Servants: entries.collect(),
    };
    Ok(vec![answer.encode()?])
}

pub(super) async fn change(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_CHANGE_LOOKS_SERVANT,
) -> io::Result<Vec<Vec<u8>>> {
    if request.Voucher != VOUCHER as i32 || visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    // One that is out cannot be used up.
    if visit.companion_id() == Some(request.MaterialId) {
        return system_message("SMT_CANNOT_SERVANT_DELETE_SPAWNED", &[]);
    }
    let owner = visit.character().Id;
    // Any stack of the vouchers may be used.
    let stack = StackRef::new(0, VOUCHER);
    if visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let remodel = Remodel {
        target: request.CompanionId as i64,
        material: request.MaterialId as i64,
        voucher: VOUCHER,
    };
    let outcome = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        store
            .change_companion_look(owner, remodel, now)
            .map_err(io::Error::other)
    })
    .await?;
    let refusal = match outcome {
        LookOutcome::Changed(changed) => {
            let mut frames = vec![S_CHANGE_LOOKS_SERVANT { Success: true }.encode()?];
            // One that is out comes again with its new look.
            if visit.companion_id() == Some(request.CompanionId)
                && let Some(actor) = actor(&catalog, visit, &changed)
            {
                frames.extend(show(&catalog, visit, &changed, actor)?);
            }
            frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
            frames.push(list(db, &catalog, visit, WINDOW_LIST).await?);
            return Ok(frames);
        }
        LookOutcome::Same => "SMT_CANNOT_CHANGE_LOOKS_SERVANT_SAME_LOOK",
        LookOutcome::Dressed => "SMT_CANNOT_SERVANT_DELETE_EQUIPSTYLE",
        LookOutcome::Away => "SMT_CANNOT_TARGET_ADVENTURING_SERVANT",
        LookOutcome::NoVoucher => "SMT_CANT_USE_ITEM_NOW",
        LookOutcome::Nothing => return Ok(Vec::new()),
    };
    system_message(refusal, &[])
}
