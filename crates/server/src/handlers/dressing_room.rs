// SPDX-License-Identifier: AGPL-3.0-only
//! The dressing room (contract type 77), which sells costumes for reputation points. The client
//! knows the price itself and takes it from the reputation of the Vanguard requests; which
//! costumes are for sale, the server tells it on opening.

use std::{
    io,
    sync::atomic::{AtomicI32, Ordering},
};

use tera_database::ShopPurchase;
use tera_datacenter::{Reputation, ReputationGood, RuntimeCatalog};
use tera_protocol::{packets::*, wire::Packet};

use crate::{
    achievements, inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

pub(crate) const CONTRACT_TYPE: i32 = 77;
/// A costume that is paid with points, not with the money of the web shop.
const FOR_POINTS: i32 = 2;
static NEXT_ID: AtomicI32 = AtomicI32::new(70_000);

/// The reputation whose points pay here, and the costumes that it buys.
fn offers(
    catalog: &RuntimeCatalog,
) -> Option<(&Reputation, impl Iterator<Item = (u32, ReputationGood)>)> {
    let reputation = catalog.reputation(catalog.vanguard().reputation)?;
    let goods = reputation.goods.iter().map(|(&item, &good)| (item, good));
    let shown =
        goods.filter(|&(item, good)| good.dressing_room && !catalog.items.is_event_item(item));
    Some((reputation, shown))
}

/// Begins a contract and lists the costumes. An older one ends.
pub(crate) fn open(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.dressing_room = Some(id);
    let contract = S_REQUEST_CONTRACT {
        SenderName: visit.character().Name.clone(),
        SenderId: visit.game_id(),
        Type: CONTRACT_TYPE,
        Id: id,
        ..Default::default()
    };
    let offers = offers(catalog).into_iter().flat_map(|(_, goods)| goods);
    let products = offers.map(|(item, _)| StyleShopProduct {
        ItemId: item,
        SaleType: FOR_POINTS,
        ..Default::default()
    });
    let list = S_REQUEST_STYLE_SHOP_MARK_PRODUCTLIST {
        Products: products.collect(),
    };
    Ok(vec![contract.encode()?, list.encode()?])
}

pub(crate) fn cancel(visit: &mut Visit, id: i32) -> io::Result<Vec<Vec<u8>>> {
    visit.contracts.dressing_room.take_if(|open| *open == id);
    let ended = S_CANCEL_CONTRACT {
        SenderId: visit.game_id(),
        Type: CONTRACT_TYPE,
        Id: id,
        ..Default::default()
    };
    Ok(vec![ended.encode()?])
}

/// Buys one `item` while the dressing room is open. The client does not wait for the answer, but
/// it always gets one.
pub(crate) async fn buy(
    db: Database,
    catalog: std::sync::Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
) -> io::Result<Vec<Vec<u8>>> {
    let refused = || system_message("SMT_STYLESHOP_BUY_ERROR", &[]);
    if visit.contracts.dressing_room.is_none() || visit.vitals().hp <= 0 {
        return refused();
    }
    let Some((reputation, mut goods)) = offers(&catalog) else {
        return refused();
    };
    let Some((_, good)) = goods.find(|&(offered, _)| offered == item) else {
        return refused();
    };
    if let Some(message) = inventory::not_for(&catalog, visit, item) {
        return system_message(message, &[]);
    }
    if reputation.grade < good.grade {
        return system_message("SMT_CANNOT_BUY_REPUTATION_ITEM", &[]);
    }
    let (owner, id, price) = (visit.character().Id, reputation.id, good.price as u32);
    let (outcome, known) = with_database(db.clone(), move |store| {
        let outcome = store
            .buy_with_points(owner, id, price, &[(item, 1)])
            .map_err(io::Error::other)?;
        Ok((outcome, store.reputations(owner).map_err(io::Error::other)?))
    })
    .await?;
    match outcome {
        ShopPurchase::TooLittle => {
            return system_message("SMT_STYLESHOP_REPUTATION_POINT_ERROR", &[]);
        }
        ShopPurchase::BagFull => return system_message("SMT_INVEN_FULL", &[]),
        ShopPurchase::Bought => {}
    }
    let bought = achievements::Event::ItemBought(item);
    visit.achievement_events.push(bought);
    let left = known.iter().find(|&&(known, _)| known == id);
    let left = left.map_or(0, |&(_, points)| points);
    let mut frames = vec![S_SUCCESS_STYLE_SHOP_BUY_REPUTATION_ITEM {}.encode()?];
    frames.extend(super::vanguard::points(&catalog, visit, id, left)?);
    frames.extend(inventory::initial(db, catalog.clone(), visit).await?);
    Ok(frames)
}
