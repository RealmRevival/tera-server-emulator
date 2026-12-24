// SPDX-License-Identifier: AGPL-3.0-only
//! Trade requests: contract 3 and the trade window. The trade itself lives in
//! `state/trade.rs`, the exchange in `Store::settle_trade`.

use std::{io, sync::Arc};
use tokio::time::Instant;

use tera_database::{Container, TradeItem};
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
                confirm(db, players, player, request.Contract).await?;
            }
        }
        opcode::C_TRADE_BAG_CLOSE => {
            let request = C_TRADE_BAG_CLOSE::decode(packet)?;
            players.lock().close_trade(player, request.Contract)?;
        }
        _ => return Ok(None),
    }
    Ok(Some(Vec::new()))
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
    let container = match request.Pocket {
        0 => Container::Inventory,
        1 => Container::Pocket,
        _ => return system_message("SMT_NO_ITEM", &[]),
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
