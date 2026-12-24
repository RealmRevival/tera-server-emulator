// SPDX-License-Identifier: AGPL-3.0-only
//! The trade broker (contract type 28), opened at an NPC. Characters offer items for a price
//! there. The client asks for each of its lists when a tab is opened.

pub(crate) mod expiry;
mod haggling;
pub(crate) mod sales;
mod search;

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
    time::Duration,
};

use tera_database::{NewOffer, Offer, OfferLimits, OfferOutcome, PricedKind, Withdrawal};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use search::List;

use crate::{
    handlers::interactions::has_walked_away,
    inventory, merchant,
    online::Players,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

const CONTRACT: i32 = 28;
/// The shortest time between two requests of one player that look through offers or sales. It
/// counts from the last answer, so a client that asks faster waits itself, not the others.
///
/// A search through 50,000 offers takes 0.12 s, with an option about 0.7 s. It holds the database
/// for 13 ms at a time at most; one through 200,000 past sales takes 45 ms and holds it for 28 ms.
const PAUSE: Duration = Duration::from_millis(250);
static NEXT_ID: AtomicI32 = AtomicI32::new(90_000);

/// The open window of a player.
pub(crate) struct Window {
    contract: i32,
    opened_at: (i32, [f32; 3]),
    /// What the last search found.
    found: search::Found,
    /// The same for past sales.
    past: search::Found,
}

/// `percent` of a price, rounded down.
fn share(price: i64, percent: i64) -> i64 {
    price / 100 * percent + price % 100 * percent / 100
}

fn limits() -> OfferLimits {
    let rules = tera_assets::trade_broker();
    OfferLimits {
        running: rules.running_offers,
        unsettled: rules.waiting_sales,
    }
}

/// What an offer costs its buyer besides the price.
fn buy_fee(price: i64) -> i64 {
    share(price, tera_assets::trade_broker().buy_fee_percent)
}

/// Opens the window at a broker. A shop that is open ends.
pub(crate) fn open(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = merchant::cancel_all(visit)?;
    let contract = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    frames.push(
        S_REQUEST_CONTRACT {
            SenderName: visit.character().Name.clone(),
            SenderId: visit.game_id(),
            Type: CONTRACT,
            Id: contract,
            ..Default::default()
        }
        .encode()?,
    );
    visit.contracts.broker = Some(Window {
        contract,
        opened_at: visit.location(),
        found: Default::default(),
        past: Default::default(),
    });
    Ok(frames)
}

/// Closes the window, if it is open.
pub(crate) fn cancel(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(window) = visit.contracts.broker.take() else {
        return Ok(Vec::new());
    };
    Ok(vec![
        S_CANCEL_CONTRACT {
            SenderId: visit.game_id(),
            Type: CONTRACT,
            Id: window.contract,
            ..Default::default()
        }
        .encode()?,
    ])
}

/// Closes the window once the player has moved away from where it was opened.
pub(crate) fn close_if_outside(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let window = visit.contracts.broker.as_ref();
    let outside = window.is_some_and(|window| has_walked_away(visit, window.opened_at));
    if outside {
        cancel(visit)
    } else {
        Ok(Vec::new())
    }
}

pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    // The window of a broker is needed only to name a price.
    let talk = haggling::dispatch(db.clone(), players, visit, code, packet).await?;
    // A party and a guild ask with the same packet.
    if talk.is_some() || code == opcode::C_REPLY_THROUGH_ARBITER_CONTRACT {
        return Ok(talk);
    }
    match code {
        // The client opens the window only at an NPC, by the server's contract.
        opcode::C_REQUEST_CONTRACT => {
            let ours = C_REQUEST_CONTRACT::decode(packet)?.Type == CONTRACT;
            return Ok(ours.then(Vec::new));
        }
        opcode::C_CANCEL_CONTRACT => {
            if C_CANCEL_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            return cancel(visit).map(Some);
        }
        opcode::C_TRADE_BROKER_CLOSE => return cancel(visit).map(Some),
        // Asked at every login.
        opcode::C_TRADE_BROKER_HIGHEST_ITEM_LEVEL => {
            let answer = S_TRADE_BROKER_HIGHEST_ITEM_LEVEL {
                Level: catalog.items.highest_item_level() as f32,
            };
            return Ok(Some(vec![answer.encode()?]));
        }
        _ => {}
    }
    // Death and moves without a position report (skills) close the window here.
    if visit.vitals().hp <= 0 {
        return cancel(visit).map(Some);
    }
    let closed = close_if_outside(visit)?;
    if !closed.is_empty() || visit.contracts.broker.is_none() {
        return Ok(Some(closed));
    }
    let paced = matches!(
        code,
        opcode::C_TRADE_BROKER_INPUT_PRICE
            | opcode::C_TRADE_BROKER_WAITING_ITEM_LIST_NEW
            | opcode::C_TRADE_BROKER_WAITING_ITEM_LIST_SORT
            | opcode::C_TRADE_BROKER_WAITING_ITEM_LIST_PAGE
            | opcode::C_TRADE_BROKER_HISTORY_ITEM_LIST_NEW
            | opcode::C_TRADE_BROKER_HISTORY_ITEM_LIST_SORT
            | opcode::C_TRADE_BROKER_HISTORY_ITEM_LIST_PAGE
    );
    if let Some(at) = visit.contracts.broker_asked.filter(|_| paced) {
        tokio::time::sleep_until(at + PAUSE).await;
    }
    let frames = match code {
        opcode::C_TRADE_BROKER_INPUT_PRICE => {
            let request = C_TRADE_BROKER_INPUT_PRICE::decode(packet)?;
            price(db, visit, request.DbId).await?
        }
        opcode::C_TRADE_BROKER_REGISTER_ITEM => {
            let request = C_TRADE_BROKER_REGISTER_ITEM::decode(packet)?;
            register(db, catalog, players, visit, request).await?
        }
        opcode::C_TRADE_BROKER_UNREGISTER_ITEM => {
            let id = C_TRADE_BROKER_UNREGISTER_ITEM::decode(packet)?.TradeId;
            if players.lock().haggling.is_talked_about(id) {
                return system_message("SMT_MEDIATE_CANT_CONTRACT_ALREADY_CONTRACT", &[]).map(Some);
            }
            withdraw(db, catalog, visit, id).await?
        }
        opcode::C_TRADE_BROKER_REGISTERED_ITEM_LIST => vec![own_offers(db, visit).await?],
        opcode::C_TRADE_BROKER_BUY_IT_NOW => {
            let request = C_TRADE_BROKER_BUY_IT_NOW::decode(packet)?;
            sales::buy(db, catalog, players, visit, request).await?
        }
        opcode::C_TRADE_BROKER_SUGGEST_DEAL => {
            let request = C_TRADE_BROKER_SUGGEST_DEAL::decode(packet)?;
            haggling::name_price(db, players, visit, request).await?
        }
        opcode::C_TRADE_BROKER_SOLD_ITEM_LIST => vec![sales::sold(db, visit).await?],
        opcode::C_TRADE_BROKER_BOUGHT_ITEM_LIST => vec![sales::bought(db, visit).await?],
        opcode::C_TRADE_BROKER_CALC_SOLD_ITEM => {
            let trades = C_TRADE_BROKER_CALC_SOLD_ITEM::decode(packet)?.Trades;
            sales::collect_money(db, catalog, visit, trades).await?
        }
        opcode::C_TRADE_BROKER_CALC_BOUGHT_ITEM => {
            let trades = C_TRADE_BROKER_CALC_BOUGHT_ITEM::decode(packet)?.Trades;
            sales::collect_items(db, catalog, visit, trades).await?
        }
        opcode::C_TRADE_BROKER_WAITING_ITEM_LIST_NEW => {
            let request = C_TRADE_BROKER_WAITING_ITEM_LIST_NEW::decode(packet)?;
            search::search(db, catalog, players, visit, request, List::Offers).await?
        }
        opcode::C_TRADE_BROKER_WAITING_ITEM_LIST_SORT => {
            let request = C_TRADE_BROKER_WAITING_ITEM_LIST_SORT::decode(packet)?;
            search::sort_by(
                db,
                catalog,
                players,
                visit,
                List::Offers,
                (request.Column, request.Descending),
            )
            .await?
        }
        opcode::C_TRADE_BROKER_WAITING_ITEM_LIST_PAGE => {
            let page = C_TRADE_BROKER_WAITING_ITEM_LIST_PAGE::decode(packet)?.Page;
            search::page(db, &catalog, players, visit, List::Offers, page).await?
        }
        opcode::C_TRADE_BROKER_HISTORY_ITEM_LIST_NEW => {
            let request = C_TRADE_BROKER_HISTORY_ITEM_LIST_NEW::decode(packet)?;
            search::search(
                db,
                catalog,
                players,
                visit,
                search::as_offers(request),
                List::Past,
            )
            .await?
        }
        opcode::C_TRADE_BROKER_HISTORY_ITEM_LIST_SORT => {
            let request = C_TRADE_BROKER_HISTORY_ITEM_LIST_SORT::decode(packet)?;
            search::sort_by(
                db,
                catalog,
                players,
                visit,
                List::Past,
                (request.Column, request.Descending),
            )
            .await?
        }
        opcode::C_TRADE_BROKER_HISTORY_ITEM_LIST_PAGE => {
            let page = C_TRADE_BROKER_HISTORY_ITEM_LIST_PAGE::decode(packet)?.Page;
            search::page(db, &catalog, players, visit, List::Past, page).await?
        }
        _ => return Ok(None),
    };
    if paced {
        visit.contracts.broker_asked = Some(Instant::now());
    }
    Ok(Some(frames))
}

/// Tells what others ask for the item and what it sold for, which opens the window for its price.
/// Unidentified gear has prices of its own.
async fn price(db: Database, visit: &Visit, instance: i64) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let rules = tera_assets::trade_broker();
    let seconds = rules.average_days * expiry::DAY_S;
    let prices = with_database(db, move |store| {
        let Some(item) = store.item(owner, instance).map_err(io::Error::other)? else {
            return Ok(None);
        };
        let kind = PricedKind {
            item: item.template,
            enchant: item.enchant,
            masterwork: item.state.traits.masterwork.is_some(),
            unidentified: item.state.traits.unidentified != 0,
        };
        let lowest = store.lowest_unit_price(kind).map_err(io::Error::other)?;
        let average = store
            .average_unit_price(kind, seconds)
            .map_err(io::Error::other)?;
        Ok(Some((lowest.unwrap_or(0), average.unwrap_or(0))))
    })
    .await?;
    let Some((lowest, average)) = prices else {
        return Ok(Vec::new());
    };
    Ok(vec![
        S_TRADE_BROKER_INPUT_PRICE {
            Lowest: lowest,
            Average: average,
            FeeRate: rules.register_fee_percent as f64 / 100.0,
            ..Default::default()
        }
        .encode()?,
    ])
}

async fn register(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
    visit: &mut Visit,
    request: C_TRADE_BROKER_REGISTER_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let rules = tera_assets::trade_broker();
    let item = request.ItemId;
    let price = request.UnitPrice.checked_mul(i64::from(request.Amount));
    let price = price.filter(|price| (1..=rules.highest_price).contains(price));
    let (Some(price), Ok(amount @ 1..)) = (price, u32::try_from(request.Amount)) else {
        return Ok(Vec::new());
    };
    if request.UnitPrice <= 0 || request.UnitPriceTcat != 0 {
        return Ok(Vec::new());
    }
    if catalog.broker.item(item).is_none() {
        return system_message("SMT_CANT_IS_NOT_TRADABLE", &[]);
    }
    if catalog.items.own_limit(item).is_some() {
        return system_message("SMT_MEDIATE_REG_FAIL_IS_NO_AGENT_TYPE", &[]);
    }
    let owner = visit.character().Id;
    let stack = StackRef::new(request.DbId, item);
    if visit.contracts.holds(stack) || players.lock().offers(owner, stack) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let offer = NewOffer {
        instance: request.DbId,
        item,
        amount,
        price,
        fee: share(price, rules.register_fee_percent),
    };
    let outcome = with_database(db.clone(), move |store| {
        store
            .offer_item(owner, &offer, limits())
            .map_err(io::Error::other)
    })
    .await?;
    let name = visit.character().Name.clone();
    match outcome {
        OfferOutcome::Offered(_) => {}
        OfferOutcome::TooMany => {
            let most = rules.running_offers.to_string();
            return system_message(
                "SMT_MEDIATE_CANT_REG_ITEM_LIMIT",
                &[("MaxRegisterItem", &most)],
            );
        }
        OfferOutcome::TooManyUnsettled => {
            return system_message("SMT_MEDIATE_CANT_REG_ITEM_CALCULATE_LIMIT", &[]);
        }
        OfferOutcome::Missing => return system_message("SMT_NO_ITEM", &[]),
        OfferOutcome::Bound => return system_message("SMT_BOUND_ITEM", &[("UserName", &name)]),
        OfferOutcome::Timed => {
            return system_message("SMT_MEDIATE_REG_FAIL_IS_NO_AGENT_TYPE", &[]);
        }
        OfferOutcome::NoMoney => return system_message("SMT_MEDIATE_REG_FAIL", &[]),
    }
    let mut frames = inventory::initial(db.clone(), catalog, visit).await?;
    let unit = request.UnitPrice.to_string();
    frames.extend(system_message(
        "SMT_MEDIATE_REG_SUCCESS_ITEM",
        &[
            ("Count", &amount.to_string()),
            ("ItemName", &format!("@item:{item}")),
            // The text of the client writes this one small, unlike the others.
            ("amount", &unit),
        ],
    )?);
    frames.push(own_offers(db, visit).await?);
    Ok(frames)
}

async fn withdraw(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    id: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let outcome = with_database(db.clone(), move |store| {
        store.withdraw_offer(owner, id).map_err(io::Error::other)
    })
    .await?;
    let mut frames = match outcome {
        Withdrawal::Done => inventory::initial(db.clone(), catalog, visit).await?,
        Withdrawal::BagFull => return system_message("SMT_MEDIATE_REG_CANCEL_FAIL", &[]),
        Withdrawal::Refused => Vec::new(),
    };
    // Also after a refusal: the list of the client is out of date.
    frames.push(own_offers(db, visit).await?);
    Ok(frames)
}

async fn own_offers(db: Database, visit: &Visit) -> io::Result<Vec<u8>> {
    let owner = visit.character().Id;
    let offers = with_database(db, move |store| {
        store.own_offers(owner).map_err(io::Error::other)
    })
    .await?;
    let entry = |offer: Offer| BrokerOwnOffer {
        TradeId: offer.id,
        DbId: offer.instance,
        ItemId: offer.item,
        Amount: offer.amount as i32,
        Enchant: offer.enchant as i32,
        RegisteredAt: offer.registered_at,
        Price: offer.price,
        Masterwork: offer.masterwork,
        Unidentified: offer.unidentified as i32,
        ..Default::default()
    };
    S_TRADE_BROKER_REGISTERED_ITEM_LIST {
        Offers: offers.into_iter().map(entry).collect(),
    }
    .encode()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_of_the_highest_price_is_exact() {
        assert_eq!(share(19, 5), 0);
        assert_eq!(share(20, 5), 1);
        assert_eq!(share(199, 15), 29);
        assert_eq!(share(99_900_000_000, 15), 14_985_000_000);
        assert_eq!(share(i64::MAX, 15), i64::MAX / 20 * 3 + 1);
    }
}
