// SPDX-License-Identifier: AGPL-3.0-only
//! Items that change how a character looks and what it is called.

pub(crate) mod coupons;
pub(crate) mod dyes;
pub(crate) mod fitting;
pub(crate) mod makeover;
mod names;

use std::{io, sync::Arc};

use tera_datacenter::{LookVoucher, RuntimeCatalog};
use tera_protocol::opcode;

use crate::{
    handlers::guild,
    persistence::Database,
    session::ServerContext,
    world::{StackRef, Visit},
};

/// What the character is about to change. The windows of these items tell the server nothing when
/// the player closes them, so an offer keeps nobody from anything else.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Offer {
    item: u32,
    instance: Option<i64>,
}

/// Uses a voucher; `None` for other items.
pub(crate) async fn use_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if catalog.items.looks().dye(item).is_some() {
        return dyes::open(db, visit, Offer { item, instance })
            .await
            .map(Some);
    }
    let offer = Offer { item, instance };
    if catalog.items.looks().coupon(item).is_some() {
        return coupons::open(db, &catalog, visit, offer).await.map(Some);
    }
    let kind = match catalog.items.looks().voucher(item) {
        None => return Ok(None),
        Some(LookVoucher::Name) => return names::open(db, visit, offer).await.map(Some),
        Some(LookVoucher::Race) => makeover::Kind::Race,
        Some(LookVoucher::Gender) => makeover::Kind::Gender,
        Some(LookVoucher::Appearance) => makeover::Kind::Appearance,
    };
    makeover::open(db, &catalog, visit, kind, offer)
        .await
        .map(Some)
}

pub(crate) async fn dispatch(
    ctx: &ServerContext,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    match code {
        opcode::C_REQUEST_USABLE_CHARACTER_NAME => names::check(ctx, visit, packet).await,
        opcode::C_REQUEST_CHANGE_CHARACTER_NAME => names::change(ctx, visit, packet).await,
        opcode::C_CANCEL_PREPARE_CHANGE_USER_APPEARANCE => makeover::cancel(visit),
        opcode::C_CHANGE_LOOKS_PREMIUM_TRY => coupons::try_on(ctx, visit, packet).await,
        opcode::C_REQUEST_ACCESSORY_COST_INFO => fitting::price(visit, packet),
        opcode::C_COMMIT_ACCESSORY_TRANSFORM => fitting::save(ctx, visit, packet).await,
        opcode::C_COMMIT_FACE_BONE_DATA => coupons::keep(ctx, visit, packet).await,
        _ => {
            let (db, catalog) = (ctx.db.clone(), Arc::clone(&ctx.catalog));
            dyes::dispatch(db, catalog, visit, code, packet).await
        }
    }
}

/// Closes a window of these items; `None` when it is another one.
pub(crate) fn cancel(visit: &mut Visit, packet: &[u8]) -> io::Result<Option<Vec<Vec<u8>>>> {
    if let Some(frames) = coupons::cancel(visit, packet)? {
        return Ok(Some(frames));
    }
    dyes::cancel(visit, packet)
}

/// Whether the player still has what `offer` was opened with, and nothing else uses it.
async fn holds(db: Database, visit: &Visit, offer: Offer) -> io::Result<bool> {
    let stack = StackRef::new(offer.instance.unwrap_or(0), offer.item);
    let owner = visit.character().Id;
    if visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack) {
        return Ok(false);
    }
    crate::persistence::with_database(db, move |store| {
        let bag = store.items(owner, tera_database::Container::Inventory);
        let bag = bag.map_err(io::Error::other)?;
        let fits = |id: i64| offer.instance.is_none_or(|wanted| wanted == id);
        Ok(bag
            .iter()
            .any(|entry| entry.template == offer.item && fits(entry.db_id)))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever players can get must do something.
    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn every_dye_and_voucher_of_the_client_is_known() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::from_cache(&path).unwrap();
        let looks = catalog.items.looks();
        let all = 1..1_000_000;
        let vouchers = |kind| {
            all.clone()
                .filter(|&item| looks.voucher(item) == Some(kind))
                .count()
        };
        assert_eq!(vouchers(LookVoucher::Name), 10);
        assert_eq!(vouchers(LookVoucher::Appearance), 14);
        assert_eq!(vouchers(LookVoucher::Race), 23);
        assert_eq!(vouchers(LookVoucher::Gender), 19);
        // The free store has one of each kind that boxes do not give.
        let sold: Vec<_> = tera_assets::store_additions()
            .map(|id| {
                let offer = catalog.shop_items().iter().find(|it| it.template_id == id);
                assert_eq!(offer.unwrap().shop_category, "Consumables", "{id}");
                assert!(!catalog.items.is_tradable(id), "{id}");
                looks.voucher(id).unwrap()
            })
            .collect();
        let kinds = [LookVoucher::Name, LookVoucher::Race, LookVoucher::Gender];
        assert_eq!(sold, kinds);
        let dyes: Vec<_> = all.clone().filter_map(|item| looks.dye(item)).collect();
        assert_eq!(dyes.len(), 62);
        assert!(dyes.iter().all(|dye| !dye.colours.is_empty()));
        // An hour, and for good.
        assert_eq!(looks.dye(201).unwrap().hours, Some(1));
        assert_eq!(looks.dye(168_005).unwrap().hours, None);
        assert_eq!(
            all.clone()
                .filter(|&item| looks.coupon(item).is_some())
                .count(),
            79
        );
        // Those that boxes, shops and a quest give: for women of the human race, or for men.
        for item in [99_023, 99_025, 149_996, 202_196, 202_197, 202_205] {
            assert!(
                looks.coupon(item).unwrap().styles((0, 1)).is_some(),
                "{item}"
            );
        }
        for item in [202_192, 202_193] {
            let jewels = looks.coupon(item).unwrap();
            assert!(jewels.styles((0, 1)).is_none(), "{item}");
            assert_eq!(jewels.styles((0, 0)).unwrap()[0].hair_tone, Some(253));
        }
        let magic = looks.coupon(99_025).unwrap();
        assert!(magic.drawn && magic.may_refuse);
        let dyeable = all.filter(|&item| looks.is_dyeable(item)).count();
        assert!(dyeable > 1_000, "{dyeable}");
    }

    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn real_characters_pass_and_impossible_ones_do_not() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::from_cache(&path).unwrap();
        let looks = catalog.items.looks();
        let bodies = (0..6).flat_map(|race| (0..2).map(move |gender| (race, gender)));
        let bodies: Vec<_> = bodies.collect();
        let characters = bodies
            .iter()
            .flat_map(|&(race, gender)| (0..13).map(move |class| (race, gender, class)));
        assert_eq!(characters.filter(|&who| looks.exists(who)).count(), 99);
        // A reaper is an elin, and there are no women among baraka.
        assert!(looks.exists((4, 1, 8)) && !looks.exists((0, 1, 8)) && !looks.exists((5, 1, 0)));
        // Made with the client.
        for (body, face) in [
            ((0, 1), [0x65, 0x16, 0, 0x10, 0x0F, 0x1B, 3, 0]),
            ((3, 1), [0x65, 0x0D, 0, 0x0F, 0x10, 0x0C, 1, 0]),
            ((4, 1), [0x65, 5, 0x0A, 0, 0x0A, 0x1A, 4, 0]),
            ((3, 0), [0x65, 0x13, 4, 4, 5, 0x12, 2, 0]),
            ((5, 0), [0x65, 0, 2, 2, 2, 1, 1, 0]),
            ((1, 1), [0x65, 0x15, 3, 2, 0x0E, 0x11, 2, 0]),
        ] {
            assert!(looks.is_face(body, face, None), "{body:?} {face:?}");
            let mut forged = face;
            forged[2] = 250;
            assert!(!looks.is_face(body, forged, None), "{body:?}");
        }
        let talent = 9_030_100;
        assert!(catalog.skill_fits((0, 4, 1), talent) && !catalog.skill_fits((0, 0, 1), talent));
    }
}
