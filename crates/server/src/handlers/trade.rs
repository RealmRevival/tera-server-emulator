// SPDX-License-Identifier: AGPL-3.0-only
//! Trade requests: contract 3 and the trade window, and the log of past trades. The trade itself lives in
//! `state/trade.rs`, the exchange in `Store::settle_trade`.

use std::{io, sync::Arc};
use tokio::time::Instant;

use tera_database::{Container, PastTrade, TradeItem};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    online::{Players, find_player},
    persistence::{Database, with_database},
    social::system_message,
    trade::CONTRACT,
    world::{StackRef, Visit},
};

/// `None` for packets that are not about trades.
pub async fn dispatch(
    db: Database,
    catalog: &RuntimeCatalog,
    players: &Players,
    visit: &Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let player = visit.character().Id;
    match code {
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            return self::request(db, players, visit, request.Name.trim())
                .await
                .map(Some);
        }
        opcode::C_ACCEPT_CONTRACT => {
            let answer = C_ACCEPT_CONTRACT::decode(packet)?;
            if answer.Type != CONTRACT {
                return Ok(None);
            }
            players
                .lock()
                .accept_trade(player, answer.Id, Instant::now())?;
        }
        opcode::C_REJECT_CONTRACT => {
            let answer = C_REJECT_CONTRACT::decode(packet)?;
            if answer.Type != CONTRACT {
                return Ok(None);
            }
            players.lock().reject_trade(player, answer.Id)?;
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            players.lock().cancel_trade(player, request.Id)?;
        }
        opcode::C_ADD_TRADE_BAG => {
            let request = C_ADD_TRADE_BAG::decode(packet)?;
            return offer(db, catalog, players, visit, &request).await.map(Some);
        }
        opcode::C_TRADE_BAG_DONE => {
            let request = C_TRADE_BAG_DONE::decode(packet)?;
            if request.GameId == visit.game_id() {
                let id = request.Contract;
                if let Some(hours) = ends_too_soon(&db, catalog, players, player, id).await? {
                    let refusal = "SMT_TRADE_CANNOT_TRADE_COMPLETE_PERIOD_ITEM";
                    let hours = hours.to_string();
                    return system_message(refusal, &[("hour", &hours)]).map(Some);
                }
                confirm(db, players, player, id).await?;
            }
        }
        opcode::C_TRADE_BAG_CLOSE => {
            let request = C_TRADE_BAG_CLOSE::decode(packet)?;
            players.lock().close_trade(player, request.Contract)?;
        }
        opcode::C_SHOW_TRADE_LOG => {
            let page = C_SHOW_TRADE_LOG::decode(packet)?.Page;
            return past_trades(db, player, page).await.map(Some);
        }
        opcode::C_SHOW_TRADE_ITEM => {
            let id = C_SHOW_TRADE_ITEM::decode(packet)?.Id;
            return past_trade(db, player, id).await.map(Some);
        }
        _ => return Ok(None),
    }
    Ok(Some(Vec::new()))
}

/// Trades on a page of the log.
const LOG_ROWS: i32 = 17;

async fn past_trades(db: Database, player: i32, page: i32) -> io::Result<Vec<Vec<u8>>> {
    let (trades, pages) = with_database(db, move |db| {
        db.trade_log(player, page, LOG_ROWS)
            .map_err(io::Error::other)
    })
    .await?;
    let entry = |PastTrade { id, names, at, .. }: PastTrade| {
        let [requester, recipient] = names;
        TradeLogEntry {
            Requester: requester,
            Recipient: recipient,
            Id: id,
            Time: at,
        }
    };
    let log = S_SHOW_TRADE_LOG {
        Trades: trades.into_iter().map(entry).collect(),
        Pages: pages,
        Page: page.clamp(1, pages),
    };
    Ok(vec![log.encode()?])
}

async fn past_trade(db: Database, player: i32, id: i32) -> io::Result<Vec<Vec<u8>>> {
    let known = with_database(db, move |db| {
        db.past_trade(player, id).map_err(io::Error::other)
    });
    let Some((trade, items)) = known.await? else {
        return Ok(Vec::new());
    };
    let given = |by_requester: bool| {
        let items = items
            .iter()
            .filter(move |item| item.from_requester == by_requester);
        let items = items.map(|item| TradeLogItem {
            Item: item.template,
            DbId: item.instance,
            Amount: item.amount as i32,
            Masterwork: item.masterwork,
            Enchant: item.enchant as i32,
            Unidentified: item.unidentified as i32,
            ..Default::default()
        });
        items.collect()
    };
    let shown = S_SHOW_TRADE_ITEM {
        RequesterItems: given(true),
        RecipientItems: given(false),
        Details: Vec::new(),
        Id: id,
        RequesterMoney: trade.money[0],
        RecipientMoney: trade.money[1],
    };
    Ok(vec![shown.encode()?])
}

async fn request(
    db: Database,
    players: &Players,
    visit: &Visit,
    name: &str,
) -> io::Result<Vec<Vec<u8>>> {
    let requester = visit.character().Id;
    let Some(target) = find_player(players, name) else {
        return system_message("SMT_OPPONENT_NO_EXIST", &[]);
    };
    if let Some(refusal) = players.lock().trade_refusal(requester, target.id) {
        return system_message(refusal, &[]);
    }
    let (target_id, target_name) = (target.id, target.name.clone());
    let requester_name = visit.character().Name.clone();
    let (blocked, blocked_by) = with_database(db, move |db| {
        let blocks = |owner, name: &str| db.blocks(owner, name).map_err(io::Error::other);
        Ok((
            blocks(requester, &target_name)?,
            blocks(target_id, &requester_name)?,
        ))
    })
    .await?;
    let user = [("UserName", target.name.as_str())];
    if blocked {
        return system_message("SMT_CANT_CONTRACT_BLOCK_USER", &user);
    }
    if blocked_by {
        return system_message("SMT_BANLIST_CANT_CONTRACT_YOUR_SMH", &user);
    }
    match players
        .lock()
        .request_trade(requester, target_id, Instant::now())?
    {
        Some(refusal) => system_message(refusal, &[]),
        None => Ok(Vec::new()),
    }
}

/// An item or a new amount of money for the player's side.
async fn offer(
    db: Database,
    catalog: &RuntimeCatalog,
    players: &Players,
    visit: &Visit,
    request: &C_ADD_TRADE_BAG,
) -> io::Result<Vec<Vec<u8>>> {
    let (player, id) = (visit.character().Id, request.Contract);
    if !players.lock().change_trade(player, id)? {
        return Ok(Vec::new());
    }
    if request.Slot < 0 && request.Amount == 0 {
        let purse = with_database(db, move |db| db.money(player).map_err(io::Error::other)).await?;
        players
            .lock()
            .offer_money(player, id, request.Money, purse)?;
        return Ok(Vec::new());
    }
    let Some(container) = Container::bag(request.Pocket) else {
        return system_message("SMT_NO_ITEM", &[]);
    };
    let slot = request.Slot;
    let (stack, now) = with_database(db, move |db| {
        let items = db.items(player, container).map_err(io::Error::other)?;
        let stack = items
            .into_iter()
            .find(|item| i64::from(item.position.slot) == i64::from(slot));
        Ok((stack, db.clock().now()))
    })
    .await?;
    let Some(stack) = stack else {
        return system_message("SMT_NO_ITEM", &[]);
    };
    if stack.soulbound {
        let owner = visit.character().Name.as_str();
        return system_message("SMT_BOUND_ITEM", &[("UserName", owner)]);
    }
    if visit
        .contracts
        .holds(StackRef::new(stack.db_id, stack.template))
    {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    if !catalog.items.is_tradable(stack.template) {
        let link = format!("@item:{}", stack.template);
        return system_message("SMT_CANNOT_TRADE_THISITEM", &[("ItemName", &link)]);
    }
    let hours = catalog.items.hours_to_trade(stack.template);
    if stack.ends_at.is_some_and(|end| end - now <= hours * 3_600) {
        let hours = hours.to_string();
        return system_message("SMT_TRADE_CANNOT_TRADE_PERIOD_ITEM", &[("hour", &hours)]);
    }
    let item = TradeItem {
        db_id: stack.db_id,
        template: stack.template,
        amount: u32::try_from(request.Amount).unwrap_or(0),
        condition: stack.condition(),
        state: stack.state.clone(),
        stackable: catalog.items.slot(stack.template).is_none(),
    };
    players.lock().offer_item(player, id, item, stack.amount)?;
    Ok(Vec::new())
}

/// The hours an item must have left, when one that `player` offers no longer has them: time went
/// on since it was put into the window.
async fn ends_too_soon(
    db: &Database,
    catalog: &RuntimeCatalog,
    players: &Players,
    player: i32,
    id: i32,
) -> io::Result<Option<i64>> {
    let offered = players.lock().offered_items(player, id);
    if offered.is_empty() {
        return Ok(None);
    }
    let (held, now) = with_database(db.clone(), move |store| {
        let items = store.items(player, Container::Inventory);
        Ok((items.map_err(io::Error::other)?, store.clock().now()))
    })
    .await?;
    let ending = held.iter().filter(|item| offered.contains(&item.db_id));
    let ending = ending.filter_map(|item| {
        let hours = catalog.items.hours_to_trade(item.template);
        (item.ends_at? - now <= hours * 3_600).then_some(hours)
    });
    Ok(ending.max())
}

async fn confirm(db: Database, players: &Players, player: i32, id: i32) -> io::Result<()> {
    let Some(offers) = players.lock().confirm_trade(player, id)? else {
        return Ok(());
    };
    // The task reports the result itself, so the trade ends even when this session does.
    let players = Arc::clone(players);
    tokio::task::spawn_blocking(move || {
        let settled = db.lock().settle_trade(&offers);
        players
            .lock()
            .finish_trade(id, settled.as_ref().ok().copied())?;
        settled.map(|_| ()).map_err(io::Error::other)
    })
    .await
    .map_err(io::Error::other)?
}
