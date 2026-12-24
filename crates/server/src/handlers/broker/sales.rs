// SPDX-License-Identifier: AGPL-3.0-only
//! Buying an offer, and what waits at the broker afterwards: the money for its seller and the
//! item for its buyer. Both collect it at a broker themselves.

use std::{collections::BTreeSet, io, sync::Arc};

use tera_database::{Offer, Purchase, Sale};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::*, wire::Packet};

use super::{buy_fee, limits};
use crate::{
    inventory,
    online::Players,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Buys the whole of an offer.
pub(super) async fn buy(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
    visit: &mut Visit,
    request: C_TRADE_BROKER_BUY_IT_NOW,
) -> io::Result<Vec<Vec<u8>>> {
    let buyer = visit.character().Id;
    let id = request.TradeId;
    if players.lock().haggling.is_talked_about(id) {
        let mut frames = system_message("SMT_MEDIATE_CANT_BUY_ITEM", &[])?;
        frames.push(S_TRADE_BROKER_BUY_IT_NOW { Success: false }.encode()?);
        return Ok(frames);
    }
    let outcome = if request.PayWithTcat {
        Purchase::NoMoney
    } else {
        with_database(db.clone(), move |store| {
            store
                .buy_offer(buyer, id, buy_fee, limits().unsettled)
                .map_err(io::Error::other)
        })
        .await?
    };
    let refusal = match outcome {
        Purchase::Bought { offer, paid } => {
            let mut frames = inventory::initial(db.clone(), catalog, visit).await?;
            frames.extend(bought_for(&offer, paid)?);
            frames.push(S_TRADE_BROKER_BUY_IT_NOW { Success: true }.encode()?);
            tell_seller(db, players, &offer).await?;
            return Ok(frames);
        }
        Purchase::Gone => Some("SMT_CANT_BUY_ALREADY_SELLOUT"),
        // The window has no button for it.
        Purchase::Own => None,
        Purchase::TooMany => Some("SMT_MEDIATE_CANT_TRADE_BECUASE_FULL_PURCHASE"),
        Purchase::NoMoney => Some("SMT_NOT_ENOUGH_MONEY"),
    };
    let mut frames = Vec::new();
    if let Some(text) = refusal {
        frames.extend(system_message(text, &[])?);
    }
    // The client asks for its list again, which shows what is left.
    frames.push(S_TRADE_BROKER_BUY_IT_NOW { Success: false }.encode()?);
    Ok(frames)
}

/// What the buyer reads.
pub(super) fn bought_for(offer: &Offer, paid: i64) -> io::Result<Vec<Vec<u8>>> {
    let (name, paid) = (format!("@item:{}", offer.item), paid.to_string());
    let mut frames = system_message("SMT_MEDIATE_TRADE_FINISH_USE_MONEY", &[("Amount", &paid)])?;
    frames.extend(system_message(
        "SMT_MEDIATE_SUCCESS_BUY",
        &[("ItemName", &name)],
    )?);
    Ok(frames)
}

/// Tells the seller, if it is online, what was sold and how much waits for it.
pub(super) async fn tell_seller(db: Database, players: &Players, offer: &Offer) -> io::Result<()> {
    let name = format!("@item:{}", offer.item);
    let sold = system_message("SMT_MEDIATE_SUCCESS_SELL", &[("ItemName", &name)])?;
    tell(db, players, offer.seller, sold).await
}

/// Sends `frames` and what waits for `target`, if it is online.
pub(super) async fn tell(
    db: Database,
    players: &Players,
    target: i32,
    mut frames: Vec<Vec<u8>>,
) -> io::Result<()> {
    frames.extend(waiting(db, target).await?);
    let players = players.lock();
    if let Some(player) = players.players.values().find(|player| player.id == target) {
        for frame in frames {
            let _ = player.mailbox.try_send(frame);
        }
    }
    Ok(())
}

/// How much waits at the broker for a character, when anything does.
pub(crate) async fn waiting(db: Database, owner: i32) -> io::Result<Option<Vec<u8>>> {
    let (sold, bought) = with_database(db, move |store| {
        store.waiting_sales(owner).map_err(io::Error::other)
    })
    .await?;
    let notice = S_TRADE_BROKER_CALC_NOTIFY {
        Sold: sold,
        Bought: bought,
    };
    (sold > 0 || bought > 0)
        .then(|| notice.encode())
        .transpose()
}

pub(super) async fn sold(db: Database, visit: &Visit) -> io::Result<Vec<u8>> {
    let owner = visit.character().Id;
    let sales = with_database(db, move |store| {
        store.sold_offers(owner).map_err(io::Error::other)
    })
    .await?;
    let total = sales.iter().map(|sale| sale.offer.price);
    let entry = |Sale {
                     offer,
                     seller,
                     paid,
                     sold_at,
                 }: &Sale| BrokerSoldOffer {
        Seller: seller.clone(),
        TradeId: offer.id,
        DbId: offer.instance,
        ItemId: offer.item,
        Amount: offer.amount as i32,
        Enchant: offer.enchant as i32,
        Masterwork: offer.masterwork,
        Unidentified: offer.unidentified as i32,
        RegisteredAt: offer.registered_at,
        Price: offer.price,
        SellerId: offer.seller,
        SoldAt: *sold_at,
        Paid: *paid,
        Proceeds: offer.price,
        ..Default::default()
    };
    S_TRADE_BROKER_SOLD_ITEM_LIST {
        Total: total.fold(0, i64::saturating_add),
        Offers: sales.iter().map(entry).collect(),
        ..Default::default()
    }
    .encode()
}

pub(super) async fn bought(db: Database, visit: &Visit) -> io::Result<Vec<u8>> {
    let owner = visit.character().Id;
    let sales = with_database(db, move |store| {
        store.bought_offers(owner).map_err(io::Error::other)
    })
    .await?;
    let entry = |Sale {
                     offer,
                     seller,
                     paid,
                     sold_at,
                 }: Sale| BrokerBoughtOffer {
        Seller: seller,
        TradeId: offer.id,
        DbId: offer.instance,
        ItemId: offer.item,
        Amount: offer.amount as i32,
        Enchant: offer.enchant as i32,
        Masterwork: offer.masterwork,
        Unidentified: offer.unidentified as i32,
        RegisteredAt: offer.registered_at,
        Price: offer.price,
        SellerId: offer.seller,
        SoldAt: sold_at,
        Paid: paid,
        ..Default::default()
    };
    S_TRADE_BROKER_BOUGHT_ITEM_LIST {
        Offers: sales.into_iter().map(entry).collect(),
    }
    .encode()
}

/// The offers a request names, each once and no more than can wait.
fn named(trades: Vec<BrokerTradeId>) -> Vec<i32> {
    let mut seen = BTreeSet::new();
    let ids = trades.into_iter().map(|trade| trade.TradeId);
    ids.filter(|&id| seen.insert(id))
        .take(limits().unsettled as usize)
        .collect()
}

/// Pays the player for sold offers.
pub(super) async fn collect_money(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    trades: Vec<BrokerTradeId>,
) -> io::Result<Vec<Vec<u8>>> {
    let (owner, ids) = (visit.character().Id, named(trades));
    let collected = with_database(db.clone(), move |store| {
        store.collect_money(owner, &ids).map_err(io::Error::other)
    })
    .await?;
    let mut frames = Vec::new();
    if !collected.got.is_empty() {
        frames.extend(inventory::initial(db.clone(), catalog, visit).await?);
        frames.extend(system_message("SMT_MEDIATE_CALCULATE", &[])?);
        let amount = collected.got.iter().sum::<i64>().to_string();
        frames.extend(system_message(
            "SMT_MEDIATE_CALCULATE_GET_MONEY",
            &[("Amount", &amount)],
        )?);
    }
    if collected.full {
        frames.extend(system_message("SMT_MEDIATE_ACCOUNT_FAIL", &[])?);
    }
    frames.push(sold(db, visit).await?);
    Ok(frames)
}

/// Hands bought items to the player.
pub(super) async fn collect_items(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    trades: Vec<BrokerTradeId>,
) -> io::Result<Vec<Vec<u8>>> {
    let (owner, ids) = (visit.character().Id, named(trades));
    let collected = with_database(db.clone(), move |store| {
        store.collect_items(owner, &ids).map_err(io::Error::other)
    })
    .await?;
    let mut frames = Vec::new();
    if !collected.got.is_empty() {
        frames.extend(inventory::initial(db.clone(), catalog, visit).await?);
        frames.extend(system_message("SMT_MEDIATE_CALCULATE", &[])?);
    }
    for offer in &collected.got {
        frames.extend(system_message(
            "SMT_MEDIATE_CALCULATE_GET_ITEM",
            &[
                ("ItemName", &format!("@item:{}", offer.item)),
                ("ItemAmount", &offer.amount.to_string()),
            ],
        )?);
    }
    if collected.full {
        frames.extend(system_message("SMT_INVEN_FULL", &[])?);
    }
    frames.push(bought(db, visit).await?);
    Ok(frames)
}
