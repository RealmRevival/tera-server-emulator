// SPDX-License-Identifier: AGPL-3.0-only
//! NPC merchant contracts (type 9): opening storefronts, buy/sell basket management, and atomic
//! purchase/sale settlement.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, Item, SaleStack};
use tera_datacenter::{RuntimeCatalog, Storefront};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    handlers::{broker, currency_shop, interactions::has_walked_away, training},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

const CONTRACT_TYPE: i32 = 9;
const MAX_BASKET_LINES: usize = 72;
static NEXT_ID: AtomicI32 = AtomicI32::new(20_000);

struct BasketLine {
    item: u32,
    amount: u32,
    price: i64,
}

impl BasketLine {
    /// `None` for more than a purse can hold.
    fn total(&self) -> Option<i64> {
        self.price.checked_mul(i64::from(self.amount))
    }
}

pub struct Merchant {
    id: i32,
    cost: i64,
    profit: i64,
    storefront: Storefront,
    opened_at: (i32, [f32; 3]),
    purchases: Vec<BasketLine>,
    sales: Vec<(BasketLine, SaleStack)>,
}

impl Merchant {
    /// Whether the sell basket holds this stack.
    pub(crate) fn sells(&self, stack: StackRef) -> bool {
        self.sales
            .iter()
            .any(|(_, sale)| stack.overlaps(StackRef::new(sale.db_id, sale.item)))
    }

    fn basket(&self, game_id: u64) -> io::Result<Vec<u8>> {
        let entry = |line: &BasketLine| StoreBasketItem {
            ItemId: line.item,
            Amount: line.amount,
            DbId: 0,
        };
        S_STORE_BASKET {
            BuyItems: self.purchases.iter().map(entry).collect(),
            SellItems: self
                .sales
                .iter()
                .map(|(line, stack)| StoreBasketSale {
                    ItemId: line.item,
                    Amount: line.amount,
                    Pocket: stack.container.bag_number().unwrap_or(0) as u32,
                    Slot: stack.slot,
                    DbId: stack.db_id as u64,
                })
                .collect(),
            GameId: game_id,
            ContractId: self.id,
            Cost: self.cost,
            Profit: self.profit,
        }
        .encode()
    }

    fn sell_list(&self, game_id: u64) -> io::Result<Vec<u8>> {
        const MAX_STORE_ITEMS: usize = 120;
        let items = self
            .storefront
            .offers()
            .take(MAX_STORE_ITEMS)
            .map(|(item_id, price)| StoreSellItem {
                ItemId: item_id,
                Price: price,
                ..Default::default()
            })
            .collect();
        S_STORE_SELL_LIST {
            Tabs: vec![StoreSellTab {
                Items: items,
                TabId: 2900,
            }],
            GameId: game_id,
            ContractId: self.id,
            ButtonId: 0,
            CanBuy: true,
        }
        .encode()
    }

    fn available(&self, game_id: u64, contract: i32, visit_game_id: u64) -> bool {
        self.id == contract && game_id == visit_game_id
    }

    fn add_purchase(&mut self, item: u32, amount: u32, game_id: u64) -> io::Result<Vec<Vec<u8>>> {
        let Some(price) = self.storefront.price(item, true) else {
            return Ok(Vec::new());
        };
        if amount == 0 || amount > i32::MAX as u32 || self.purchases.len() >= MAX_BASKET_LINES {
            return Ok(Vec::new());
        }
        let line = BasketLine {
            item,
            amount,
            price,
        };
        let cost = line.total().and_then(|total| self.cost.checked_add(total));
        let Some(cost) = cost else {
            return Ok(Vec::new());
        };
        self.purchases.push(line);
        self.cost = cost;
        Ok(vec![self.basket(game_id)?])
    }

    /// Removes `amount` of `item` from the purchases, newest lines first.
    fn remove_purchase(
        &mut self,
        item: u32,
        amount: u32,
        game_id: u64,
    ) -> io::Result<Vec<Vec<u8>>> {
        let removed = remove_lines(&mut self.purchases, purchase_line, |_| true, item, amount);
        self.cost -= removed;
        Ok(vec![self.basket(game_id)?])
    }

    fn remove_sale(
        &mut self,
        item: u32,
        amount: u32,
        place: (Container, u32),
        game_id: u64,
    ) -> io::Result<Vec<Vec<u8>>> {
        let removed = remove_lines(
            &mut self.sales,
            sale_line,
            |(_, stack)| (stack.container, stack.slot) == place,
            item,
            amount,
        );
        self.profit -= removed;
        for (line, stack) in &mut self.sales {
            stack.amount = line.amount;
        }
        Ok(vec![self.basket(game_id)?])
    }

    /// Adds `rows` to the sales, all or none. `false` stands for a request that the client does
    /// not make, an error for a message with the item it is about.
    fn stage(
        &mut self,
        catalog: &RuntimeCatalog,
        carried: &[Item],
        rows: &[SellBasketItem],
        used: impl Fn(StackRef) -> bool,
    ) -> Result<bool, (&'static str, Option<u32>)> {
        if rows.is_empty() {
            return Ok(false);
        }
        if rows.len() > MAX_BASKET_LINES - self.sales.len() {
            return Err(("SMT_MERCHANT_CANNOT_INSERT_BASKET_FULL", None));
        }
        let mut pending: Vec<(BasketLine, SaleStack)> = Vec::new();
        let mut profit = self.profit;
        for row in rows {
            let Some(stock) = carried.iter().find(|item| {
                Some(item.position.container) == bag(row.Pocket)
                    && item.position.slot == row.Slot
                    && item.template == row.ItemId
            }) else {
                return Ok(false);
            };
            let own_price = self.storefront.price(stock.template, false);
            let given = stock.is_from_starting_kit();
            let price = catalog.merchant_pays(stock.template, own_price);
            let Some(price) = price.filter(|&price| price == 0 || !given) else {
                return Err(("SMT_MERCHANT_CANT_SELL_ITEM", Some(stock.template)));
            };
            // They would be lost with the item.
            if !stock.state.crystals.is_empty() {
                return Err(("SMT_YOU_MUST_DETACH_CRYSTAL", None));
            }
            if used(StackRef::new(stock.db_id, stock.template)) {
                return Err(("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", None));
            }
            let allocated: u64 = self
                .sales
                .iter()
                .chain(&pending)
                .filter(|(_, stack)| stack.db_id == stock.db_id)
                .map(|(line, _)| u64::from(line.amount))
                .sum();
            if row.Amount == 0 || allocated + u64::from(row.Amount) > u64::from(stock.amount) {
                return Ok(false);
            }
            let line = BasketLine {
                item: stock.template,
                amount: row.Amount,
                price,
            };
            let total = line.total().and_then(|total| profit.checked_add(total));
            let Some(total) = total else {
                return Ok(false);
            };
            profit = total;
            pending.push((
                line,
                SaleStack {
                    container: stock.position.container,
                    db_id: stock.db_id,
                    slot: row.Slot,
                    item: stock.template,
                    amount: row.Amount,
                },
            ));
        }
        self.sales.extend(pending);
        self.profit = profit;
        Ok(true)
    }
}

/// The bag a pocket number of the client means.
fn bag(pocket: u32) -> Option<Container> {
    Container::bag(i32::try_from(pocket).ok()?)
}

/// Puts a selection of stacks in the sell basket and answers with the basket and its sum. One
/// refused row refuses the whole selection.
async fn add_sale(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    items: &[SellBasketItem],
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let game_id = visit.game_id();
    let carried =
        with_database(db, move |db| db.bag_items(owner).map_err(io::Error::other)).await?;
    // The merchant's own basket counts by amount, every other window blocks the whole stack.
    let Some(mut merchant) = visit.contracts.merchant.take() else {
        return Ok(Vec::new());
    };
    let used = |stack| visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack);
    let answer = match merchant.stage(catalog, &carried, items, used) {
        Ok(true) => merchant.basket(game_id).map(|basket| vec![basket]),
        Ok(false) => Ok(Vec::new()),
        Err((message, None)) => system_message(message, &[]),
        Err((message, Some(item))) => {
            let name = format!("@item:{item}");
            system_message(message, &[("ItemName", &name)])
        }
    };
    visit.contracts.merchant = Some(merchant);
    answer
}

/// Takes up to `amount` of `item` from the newest eligible lines and returns their value.
/// Nothing changes when the eligible lines hold less than `amount`.
fn remove_lines<T>(
    lines: &mut Vec<T>,
    view: fn(&mut T) -> &mut BasketLine,
    eligible: impl Fn(&T) -> bool,
    item: u32,
    amount: u32,
) -> i64 {
    let mut held = 0_u64;
    for row in lines.iter_mut() {
        if eligible(row) && view(row).item == item {
            held += u64::from(view(row).amount);
        }
    }
    if amount == 0 || held < u64::from(amount) {
        return 0;
    }
    let mut left = amount;
    let mut value = 0;
    for index in (0..lines.len()).rev() {
        if left == 0 {
            break;
        }
        if !eligible(&lines[index]) {
            continue;
        }
        let row = view(&mut lines[index]);
        if row.item != item {
            continue;
        }
        let taken = row.amount.min(left);
        row.amount -= taken;
        left -= taken;
        value += row.price * i64::from(taken);
        if row.amount == 0 {
            lines.remove(index);
        }
    }
    value
}

fn purchase_line(line: &mut BasketLine) -> &mut BasketLine {
    line
}

fn sale_line(row: &mut (BasketLine, SaleStack)) -> &mut BasketLine {
    &mut row.0
}

/// Ends the open trade, if any.
pub(crate) fn cancel(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(merchant) = visit.contracts.merchant.take() else {
        return Ok(Vec::new());
    };
    Ok(vec![
        S_CANCEL_CONTRACT {
            SenderId: visit.game_id(),
            Type: CONTRACT_TYPE,
            Id: merchant.id,
            ..Default::default()
        }
        .encode()?,
    ])
}

/// Ends a trade, with an NPC or in a token shop, that the player walked away from.
pub fn close_if_outside(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let merchant = visit.contracts.merchant.as_ref();
    if merchant.is_some_and(|merchant| has_walked_away(visit, merchant.opened_at)) {
        return cancel(visit);
    }
    let mut frames = currency_shop::close_if_outside(visit)?;
    frames.extend(broker::close_if_outside(visit)?);
    frames.extend(training::close_if_outside(visit)?);
    Ok(frames)
}

/// Ends every trade with an NPC or in a token shop. Only one can be open.
pub(crate) fn cancel_all(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = cancel(visit)?;
    frames.extend(currency_shop::cancel(visit)?);
    frames.extend(broker::cancel(visit)?);
    frames.extend(training::cancel(visit)?);
    Ok(frames)
}

pub fn open(storefront: &Storefront, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let merchant = Merchant {
        id,
        cost: 0,
        profit: 0,
        storefront: storefront.clone(),
        opened_at: visit.location(),
        purchases: Vec::new(),
        sales: Vec::new(),
    };
    let game_id = visit.game_id();
    let mut frames = cancel_all(visit)?;
    frames.extend([
        S_REQUEST_CONTRACT {
            SenderName: visit.character().Name.clone(),
            RecipientName: storefront.name.clone(),
            SenderId: game_id,
            Type: CONTRACT_TYPE,
            Id: id,
            ServerId: 2800,
            ..Default::default()
        }
        .encode()?,
        merchant.sell_list(game_id)?,
        merchant.basket(game_id)?,
    ]);
    visit.contracts.merchant = Some(merchant);
    Ok(frames)
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if let Some(frames) =
        currency_shop::dispatch(db.clone(), catalog.clone(), visit, code, packet).await?
    {
        return Ok(Some(frames));
    }
    if code == opcode::C_REQUEST_CONTRACT {
        if packet.len() < 34 || C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT_TYPE {
            return Ok(None);
        }
        let (zone, xyz) = visit.location();
        return catalog
            .storefront(zone, xyz)
            .map_or(Ok(Some(Vec::new())), |storefront| {
                open(storefront, visit).map(Some)
            });
    }
    if code == opcode::C_CANCEL_CONTRACT {
        if packet.len() < 20 {
            return Ok(None);
        }
        let request = C_CANCEL_CONTRACT::decode(packet)?;
        if request.Type != CONTRACT_TYPE {
            return Ok(None);
        }
        return if visit
            .contracts
            .merchant
            .as_ref()
            .is_some_and(|merchant| request.Id == merchant.id)
        {
            cancel(visit).map(Some)
        } else {
            Ok(Some(Vec::new()))
        };
    }
    let game_id = visit.game_id();
    let opened = visit.contracts.merchant.as_ref().map(|it| it.opened_at);
    if opened.is_some_and(|opened| has_walked_away(visit, opened)) {
        return cancel(visit).map(Some);
    }
    let Some(merchant) = &mut visit.contracts.merchant else {
        return Ok(Some(Vec::new()));
    };
    let replies = match code {
        opcode::C_STORE_BUY_ADD_BASKET => {
            let request = C_STORE_BUY_ADD_BASKET::decode(packet)?;
            if !merchant.available(request.GameId, request.ContractId, game_id) {
                return Ok(Some(Vec::new()));
            }
            merchant.add_purchase(request.ItemId, request.Amount, game_id)?
        }
        opcode::C_STORE_SELL_ADD_BASKET => {
            let request = C_STORE_SELL_ADD_BASKET::decode(packet)?;
            if !merchant.available(request.GameId, request.ContractId, game_id) {
                return Ok(Some(Vec::new()));
            }
            return add_sale(db, &catalog, visit, &request.Items)
                .await
                .map(Some);
        }
        opcode::C_STORE_BUY_DEL_BASKET => {
            let request = C_STORE_BUY_DEL_BASKET::decode(packet)?;
            if !merchant.available(request.GameId, request.ContractId, game_id) {
                return Ok(Some(Vec::new()));
            }
            merchant.remove_purchase(request.ItemId, request.Amount, game_id)?
        }
        opcode::C_STORE_SELL_DEL_BASKET => {
            let request = C_STORE_SELL_DEL_BASKET::decode(packet)?;
            if !merchant.available(request.GameId, request.ContractId, game_id) {
                return Ok(Some(Vec::new()));
            }
            let Some(bag) = bag(request.Pocket) else {
                return Ok(Some(Vec::new()));
            };
            let place = (bag, request.Slot);
            merchant.remove_sale(request.ItemId, request.Amount, place, game_id)?
        }
        opcode::C_STORE_COMMIT => {
            let request = C_STORE_COMMIT::decode(packet)?;
            if !merchant.available(request.GameId, request.ContractId, game_id) {
                return Ok(Some(Vec::new()));
            }
            return commit(db, catalog, visit).await.map(Some);
        }
        _ => return Ok(None),
    };
    Ok(Some(replies))
}

async fn commit(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let game_id = visit.game_id();
    let owner = visit.character().Id;
    let merchant = visit
        .contracts
        .merchant
        .as_mut()
        .expect("checked open trade");
    let money_delta = std::mem::take(&mut merchant.profit) - std::mem::take(&mut merchant.cost);
    let purchases: Vec<_> = merchant
        .purchases
        .drain(..)
        .map(|row| (row.item, row.amount))
        .collect();
    let sales: Vec<_> = merchant.sales.drain(..).map(|(_, row)| row).collect();
    let bought: Vec<_> = purchases.iter().map(|&(item, _)| item).collect();
    let empty = merchant.basket(game_id)?;
    if purchases.is_empty() && sales.is_empty() {
        return Ok(vec![empty]);
    }
    let (only_buys, price) = (sales.is_empty(), -money_delta);
    let (updated, gold) = with_database(db.clone(), move |db| {
        let updated = db
            .commit_storefront(owner, &purchases, &sales, money_delta)
            .map_err(io::Error::other)?;
        Ok((updated, db.money(owner).map_err(io::Error::other)?))
    })
    .await?;
    let mut frames = if updated {
        for item in bought {
            visit
                .achievement_events
                .push(crate::achievements::Event::ItemBought(item));
        }
        visit
            .achievement_events
            .push(crate::achievements::Event::MoneyEarned(money_delta.max(0)));
        inventory::initial(db, catalog, visit).await?
    } else {
        let refusal = if gold < price {
            "SMT_MERCHANT_CANNOT_TRADE_LOW_MONEY"
        } else if only_buys {
            "SMT_INVEN_FULL"
        } else {
            "SMT_TRADE_CANCEL"
        };
        system_message(refusal, &[])?
    };
    frames.push(empty);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smelting shop of Highwatch.
    fn smelter() -> Merchant {
        let goods = tera_assets::merchant_items(183, 2007);
        let storefront = Storefront::for_merchant_goods("Shop".into(), 7031, [0.0; 3], goods);
        Merchant {
            id: 1,
            cost: 0,
            profit: 0,
            storefront: storefront.unwrap(),
            opened_at: (5, [0.0; 3]),
            purchases: Vec::new(),
            sales: Vec::new(),
        }
    }

    #[test]
    fn the_dearest_designs_have_their_price() {
        /// Design: Dauntless Mahtnan Twin Swords (Mythical), 800,000 gold.
        const DESIGN: u32 = 4_813;
        let mut shop = smelter();
        let list = S_STORE_SELL_LIST::decode(&shop.sell_list(1).unwrap()).unwrap();
        let goods = &list.Tabs[0].Items;
        // Nothing is cut off the list.
        assert_eq!(goods.len(), tera_assets::merchant_items(183, 2007).len());
        let design = goods.iter().find(|good| good.ItemId == DESIGN).unwrap();
        assert_eq!(design.Price, 8_000_000_000);
        // A forged amount costs more than any purse holds.
        assert!(
            shop.add_purchase(DESIGN, i32::MAX as u32, 1)
                .unwrap()
                .is_empty()
        );
        assert_eq!((shop.cost, shop.purchases.len()), (0, 0));
        assert_eq!(shop.add_purchase(DESIGN, 2, 1).unwrap().len(), 1);
        assert_eq!(shop.cost, 16_000_000_000);
        shop.remove_purchase(DESIGN, 1, 1).unwrap();
        assert_eq!(shop.cost, 8_000_000_000);
    }
}
