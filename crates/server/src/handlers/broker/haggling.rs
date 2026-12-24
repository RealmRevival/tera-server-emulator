// SPDX-License-Identifier: AGPL-3.0-only
//! The requests of haggling. What is named, asked and agreed lives in `state/haggling.rs`; the
//! store sells the offer in the end.

use std::{io, sync::Arc};

use tera_database::Purchase;
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use super::{buy_fee, limits, sales};
use crate::{
    handlers::party::ARBITER_YES,
    online::Players,
    persistence::{Database, with_database},
    social::system_message,
    state::haggling::{Agreement, QUESTION},
    world::Visit,
};

type Frames = Vec<Vec<u8>>;

/// Everything but naming a price, for which a broker is needed. `None` for other requests.
pub(super) async fn dispatch(
    db: Database,
    players: &Players,
    visit: &Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Frames>> {
    let (player, now) = (visit.character().Id, Instant::now());
    let frames = match code {
        opcode::C_TRADE_BROKER_REJECT_SUGGEST => {
            let request = C_TRADE_BROKER_REJECT_SUGGEST::decode(packet)?;
            let (buyer, offer) = (request.BuyerId, request.TradeId);
            players.lock().refuse_price(player, buyer, offer, now)?
        }
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if request.Type != QUESTION {
                return Ok(None);
            }
            // The numbers of the buyer and the offer; the rest is empty.
            let number = |at: usize| {
                let bytes = request.Data.get(at..at + 4)?;
                Some(i32::from_le_bytes(bytes.try_into().ok()?))
            };
            let (Some(buyer), Some(offer)) = (number(0), number(4)) else {
                return Ok(Some(Vec::new()));
            };
            let running = with_database(db, move |store| {
                store.running_offer(offer).map_err(io::Error::other)
            });
            let running = running.await?.map(|(offer, _)| offer);
            players
                .lock()
                .ask_for_talk(player, (buyer, offer), running, now)?
        }
        opcode::C_REPLY_THROUGH_ARBITER_CONTRACT => {
            let reply = C_REPLY_THROUGH_ARBITER_CONTRACT::decode(packet)?;
            if reply.Type != QUESTION {
                return Ok(None);
            }
            let yes = reply.Answer == ARBITER_YES;
            let mut online = players.lock();
            online.answer_talk(player, reply.Id, yes, buy_fee, now)?;
            Vec::new()
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            let mut online = players.lock();
            let ours = online.cancel_haggling(player, request.Type, request.Id)?;
            return Ok(ours.map(|()| Vec::new()));
        }
        opcode::C_TRADE_BROKER_DEAL_PRICE_UPDATE => {
            let request = C_TRADE_BROKER_DEAL_PRICE_UPDATE::decode(packet)?;
            let highest = tera_assets::trade_broker().highest_price;
            let (offer, price) = (request.TradeId, request.Price);
            let mut online = players.lock();
            online.change_price(player, offer, price, highest, buy_fee)?
        }
        opcode::C_TRADE_BROKER_DEAL_CONFIRM => {
            let request = C_TRADE_BROKER_DEAL_CONFIRM::decode(packet)?;
            let (offer, state) = (request.TradeId, request.State);
            let agreed = players.lock().agree(player, offer, state, buy_fee)?;
            if let Some(agreement) = agreed {
                sell(db, players, agreement).await?;
            }
            Vec::new()
        }
        _ => return Ok(None),
    };
    Ok(Some(frames))
}

/// `C_TRADE_BROKER_SUGGEST_DEAL`: names a price to the seller, at least half of the one asked.
pub(super) async fn name_price(
    db: Database,
    players: &Players,
    visit: &mut Visit,
    request: C_TRADE_BROKER_SUGGEST_DEAL,
) -> io::Result<Frames> {
    let (buyer, name) = (visit.character().Id, visit.character().Name.clone());
    let (id, price) = (request.TradeId, request.Price);
    let refused = |mut frames: Frames| {
        frames.push(S_TRADE_BROKER_SUGGEST_DEAL { Success: false }.encode()?);
        Ok(frames)
    };
    let now = Instant::now();
    if !visit.prices_named.allows(now) {
        return refused(system_message("SMT_CHAT_PENALTY_START", &[])?);
    }
    let known = with_database(db, move |store| {
        let Some((offer, seller)) = store.running_offer(id).map_err(io::Error::other)? else {
            return Ok(None);
        };
        let blocks = |owner, name: &str| store.blocks(owner, name).map_err(io::Error::other);
        let blocked = blocks(buyer, &seller)?;
        let blocked_by = blocks(offer.seller, &name)?;
        let waiting = store.bought_offers(buyer).map_err(io::Error::other)?.len();
        Ok(Some((offer, seller, blocked, blocked_by, waiting)))
    })
    .await?;
    let Some((offer, seller, blocked, blocked_by, waiting)) = known else {
        return refused(system_message("SMT_CANT_BUY_ALREADY_SELLOUT", &[])?);
    };
    let highest = tera_assets::trade_broker().highest_price;
    // The client does not send these.
    if offer.seller == buyer || price < 1.max(offer.price / 2) || price > highest {
        return refused(Vec::new());
    }
    let who = [("UserName", seller.as_str())];
    if blocked {
        return refused(system_message("SMT_CANT_CONTRACT_BLOCK_USER", &who)?);
    }
    if blocked_by {
        return refused(system_message("SMT_BANLIST_CANT_CONTRACT_YOUR_SMH", &who)?);
    }
    if waiting >= limits().unsettled as usize {
        let full = "SMT_MEDIATE_CANT_TRADE_BECUASE_FULL_PURCHASE";
        return refused(system_message(full, &[])?);
    }
    if let Some(frames) = players.lock().name_price(buyer, &offer, price, now)? {
        return refused(frames);
    }
    let mut frames = system_message("SMT_MEDIATE_CONTRACT_BARGAIN", &[])?;
    frames.push(S_TRADE_BROKER_SUGGEST_DEAL { Success: true }.encode()?);
    Ok(frames)
}

/// Sells the offer for the price both have agreed on. The task goes on when the session of who
/// agreed last ends, so that the talk ends in any case.
async fn sell(db: Database, players: &Players, agreement: Agreement) -> io::Result<()> {
    let players = Arc::clone(players);
    tokio::spawn(async move {
        let Agreement {
            offer,
            buyer,
            price,
            ..
        } = agreement;
        let sold = with_database(db.clone(), move |store| {
            store
                .buy_offer_for(buyer, offer, price, buy_fee, limits().unsettled)
                .map_err(io::Error::other)
        })
        .await;
        players.lock().end_sale(&agreement)?;
        let refusal = match sold? {
            Purchase::Bought { offer, paid } => {
                players.lock().show_bag_again(buyer);
                let bought = sales::bought_for(&offer, paid)?;
                sales::tell(db.clone(), &players, buyer, bought).await?;
                return sales::tell_seller(db, &players, &offer).await;
            }
            Purchase::NoMoney => "SMT_INVEN_NOT_ENOUGH_MONEY",
            Purchase::TooMany => "SMT_MEDIATE_CANT_TRADE_BECUASE_FULL_PURCHASE",
            Purchase::Gone | Purchase::Own => "SMT_CANT_BUY_ALREADY_SELLOUT",
        };
        let frames = system_message(refusal, &[])?;
        if let Some(buyer) = players.lock().players.get(&buyer) {
            for frame in frames {
                let _ = buyer.mailbox.try_send(frame);
            }
        }
        Ok(())
    })
    .await
    .map_err(io::Error::other)?
}
