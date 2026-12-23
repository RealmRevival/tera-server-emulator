// SPDX-License-Identifier: AGPL-3.0-only
//! Token shops (contract type 20): using a token from the bag opens the shop that takes it
//! (`services/token_shops.tsv`). The token is not used up; the goods cost copies of it.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, TokenPurchase};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    achievements, inventory, merchant,
    persistence::{Database, with_database},
    social::{system_chat, system_message},
    world::{StackRef, Visit},
};

const CONTRACT_TYPE: i32 = 20;
/// The most stacks one basket holds.
const MAX_STACKS: u32 = 18;
/// Moving this far from where the shop was opened closes it.
const MAX_DISTANCE: f32 = 200.0;
static NEXT_ID: AtomicI32 = AtomicI32::new(80_000);

pub(crate) struct TokenShop {
    /// The open contract. A purchase ends it, and the client then asks for the next one.
    contract: Option<i32>,
    goods: tera_assets::TokenShop,
    opened_at: (i32, [f32; 3]),
    basket: Basket,
}

/// Items and amounts to buy: one line per stackable item, and one per copy of the others.
#[derive(Default)]
struct Basket(Vec<(u32, u32)>);

impl Basket {
    /// The price of everything in tokens. [`Self::add`] keeps it within an `i32`.
    fn cost(&self, goods: &tera_assets::TokenShop) -> i32 {
        self.0
            .iter()
            .map(|&(item, amount)| goods.price(item).unwrap_or(0) * amount as i32)
            .sum()
    }

    /// Adds `amount` copies, fewer if the cost would not fit an `i32`. `false`, with nothing
    /// changed, when that leaves none, when they would need more than [`MAX_STACKS`] stacks, or
    /// for several copies at once of an item that does not stack.
    fn add(
        &mut self,
        goods: &tera_assets::TokenShop,
        (item, price): (u32, i32),
        amount: i32,
        max_stack: impl Fn(u32) -> u32,
    ) -> bool {
        let amount = amount.min((i32::MAX - self.cost(goods)) / price);
        let stackable = max_stack(item) > 1;
        if amount < 1 || (amount > 1 && !stackable) {
            return false;
        }
        let amount = amount as u32;
        let line = self.0.iter().position(|line| stackable && line.0 == item);
        let stacks = |(index, &(id, held)): (usize, &(u32, u32))| {
            let added = if line == Some(index) { amount } else { 0 };
            (held + added).div_ceil(max_stack(id))
        };
        let new = line.map_or(amount.div_ceil(max_stack(item)), |_| 0);
        if self.0.iter().enumerate().map(stacks).sum::<u32>() + new > MAX_STACKS {
            return false;
        }
        match line {
            Some(index) => self.0[index].1 += amount,
            None => self.0.push((item, amount)),
        }
        true
    }

    /// Takes `amount` copies out again, the newest line first. `false`, with nothing changed,
    /// when the newest line of the item holds fewer.
    fn remove(&mut self, item: u32, amount: i32) -> bool {
        let Some(index) = self.0.iter().rposition(|line| line.0 == item) else {
            return false;
        };
        let held = &mut self.0[index].1;
        match u32::try_from(amount) {
            Ok(amount) if (1..=*held).contains(&amount) => *held -= amount,
            _ => return false,
        }
        if *held == 0 {
            self.0.remove(index);
        }
        true
    }

    /// The basket in whole stacks, as the window shows it.
    fn stacks(&self, max_stack: impl Fn(u32) -> u32) -> Vec<TokenShopBasketItem> {
        let mut stacks = Vec::new();
        for &(item, mut left) in &self.0 {
            while left > 0 {
                let amount = left.min(max_stack(item));
                stacks.push(TokenShopBasketItem {
                    ItemId: item,
                    Amount: amount as i32,
                });
                left -= amount;
            }
        }
        stacks
    }
}

impl TokenShop {
    fn sell_list(&self, game_id: u64, contract: i32, owned: i64) -> io::Result<Vec<u8>> {
        let tabs = self.goods.tabs.iter().map(|tab| TokenShopTab {
            Items: tab
                .goods
                .iter()
                .map(|&(item, price)| TokenShopItem {
                    ItemId: item,
                    Price: price,
                    ..Default::default()
                })
                .collect(),
            NameId: tab.name_id,
        });
        S_MEDAL_STORE_SELL_LIST {
            Tabs: tabs.collect(),
            GameId: game_id,
            ContractId: contract,
            MenuId: self.goods.menu_id,
            TokensOwned: owned,
            TokenItemId: self.goods.token_id,
            ..Default::default()
        }
        .encode()
    }

    fn basket(
        &self,
        catalog: &RuntimeCatalog,
        game_id: u64,
        contract: i32,
        owned: i64,
    ) -> io::Result<Vec<u8>> {
        S_MEDAL_STORE_BASKET {
            Items: self.basket.stacks(|item| catalog.items.max_stack(item)),
            GameId: game_id,
            ContractId: contract,
            TokensOwned: owned,
            Cost: self.basket.cost(&self.goods),
        }
        .encode()
    }

    fn in_range(&self, (zone, xyz): (i32, [f32; 3])) -> bool {
        let (opened_in, from) = self.opened_at;
        zone == opened_in && (xyz[0] - from[0]).hypot(xyz[1] - from[1]) < MAX_DISTANCE
    }
}

/// What `shop` sells here. Goods of an event are kept out, and a token of one opens nothing:
/// nobody knows when they should end, so they would last for good.
fn on_offer(
    catalog: &RuntimeCatalog,
    shop: &tera_assets::TokenShop,
) -> Option<tera_assets::TokenShop> {
    let mut shop = shop.clone();
    if catalog.items.is_event_item(shop.token_id) {
        return None;
    }
    for tab in &mut shop.tabs {
        tab.goods
            .retain(|&(item, _)| !catalog.items.is_event_item(item));
    }
    shop.tabs.retain(|tab| !tab.goods.is_empty());
    (!shop.tabs.is_empty()).then_some(shop)
}

/// The stacks of `token` in the bag and the extra pocket, as instance and amount.
async fn stacks(db: Database, visit: &Visit, token: u32) -> io::Result<Vec<(i64, u32)>> {
    let owner = visit.character().Id;
    with_database(db, move |store| {
        let mut stacks = Vec::new();
        for container in [Container::Inventory, Container::Pocket] {
            let items = store.items(owner, container).map_err(io::Error::other)?;
            let tokens = items.iter().filter(|item| item.template == token);
            stacks.extend(tokens.map(|item| (item.db_id, item.amount)));
        }
        Ok(stacks)
    })
    .await
}

async fn owned(db: Database, visit: &Visit, token: u32) -> io::Result<i64> {
    let stacks = stacks(db, visit, token).await?;
    Ok(stacks.iter().map(|&(_, amount)| i64::from(amount)).sum())
}

/// Opens the shop of the token that the player used, or says why there is none. The player must
/// carry the token, as the very stack `instance` when the request names one, and keeps it.
pub(crate) async fn open(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    token: u32,
    instance: Option<i64>,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    let stacks = stacks(db.clone(), visit, token).await?;
    if !stacks
        .iter()
        .any(|&(id, _)| instance.is_none_or(|used| used == id))
    {
        return Ok(Vec::new());
    }
    let shop = tera_assets::token_shop(token);
    if let Some(goods) = shop.and_then(|shop| on_offer(catalog, shop)) {
        return begin(db, visit, goods).await;
    }
    system_chat(if shop.is_some() {
        "The shop for this token is closed: its event is over."
    } else if tera_assets::merchant_takes_token(token) {
        "A merchant takes this token, but token merchants do not trade yet."
    } else {
        "No shop for this token is known."
    })
}

/// Starts a new contract with an empty basket. Any other trade ends.
async fn begin(
    db: Database,
    visit: &mut Visit,
    goods: tera_assets::TokenShop,
) -> io::Result<Vec<Vec<u8>>> {
    let owned = owned(db, visit, goods.token_id).await?;
    let mut frames = merchant::cancel(visit)?;
    frames.extend(cancel(visit)?);
    let contract = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let shop = TokenShop {
        contract: Some(contract),
        goods,
        opened_at: visit.location(),
        basket: Basket::default(),
    };
    let game_id = visit.game_id();
    frames.push(
        S_REQUEST_CONTRACT {
            SenderName: visit.character().Name.clone(),
            SenderId: game_id,
            Type: CONTRACT_TYPE,
            Id: contract,
            ..Default::default()
        }
        .encode()?,
    );
    frames.push(shop.sell_list(game_id, contract, owned)?);
    visit.contracts.token_shop = Some(shop);
    Ok(frames)
}

/// Ends the open contract, if any, which closes the window.
pub(crate) fn cancel(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let shop = visit.contracts.token_shop.take();
    let Some(contract) = shop.and_then(|shop| shop.contract) else {
        return Ok(Vec::new());
    };
    Ok(vec![
        S_CANCEL_CONTRACT {
            SenderId: visit.game_id(),
            Type: CONTRACT_TYPE,
            Id: contract,
            ..Default::default()
        }
        .encode()?,
    ])
}

/// Ends the contract once the player has moved away from where it began.
pub(crate) fn close_if_outside(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let place = visit.location();
    match &visit.contracts.token_shop {
        Some(shop) if !shop.in_range(place) => cancel(visit),
        _ => Ok(Vec::new()),
    }
}

pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let ours = match code {
        opcode::C_REQUEST_CONTRACT => C_REQUEST_CONTRACT::decode(packet)?.Type == CONTRACT_TYPE,
        opcode::C_CANCEL_CONTRACT => C_CANCEL_CONTRACT::decode(packet)?.Type == CONTRACT_TYPE,
        opcode::C_MEDAL_STORE_BUY_ADD_BASKET
        | opcode::C_MEDAL_STORE_BUY_DEL_BASKET
        | opcode::C_MEDAL_STORE_COMMIT => true,
        _ => false,
    };
    if !ours {
        return Ok(None);
    }
    // Death and moves without a position report (skills) close the shop here.
    if visit.vitals().hp <= 0 {
        return cancel(visit).map(Some);
    }
    let closed = close_if_outside(visit)?;
    if !closed.is_empty() {
        return Ok(Some(closed));
    }
    let (user, contract) = match code {
        // The client asks for this only after a purchase, for the shop it was in.
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            let menu = <[u8; 4]>::try_from(request.Data.as_slice()).ok();
            let menu = menu.map(i32::from_le_bytes);
            let shop = visit.contracts.token_shop.as_ref();
            return match shop.filter(|shop| menu == Some(shop.goods.menu_id)) {
                Some(shop) => {
                    let goods = shop.goods.clone();
                    begin(db, visit, goods).await.map(Some)
                }
                None => Ok(Some(Vec::new())),
            };
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            (visit.game_id(), request.Id)
        }
        opcode::C_MEDAL_STORE_BUY_ADD_BASKET => {
            let request = C_MEDAL_STORE_BUY_ADD_BASKET::decode(packet)?;
            (request.GameId, request.ContractId)
        }
        opcode::C_MEDAL_STORE_BUY_DEL_BASKET => {
            let request = C_MEDAL_STORE_BUY_DEL_BASKET::decode(packet)?;
            (request.GameId, request.ContractId)
        }
        opcode::C_MEDAL_STORE_COMMIT => {
            let request = C_MEDAL_STORE_COMMIT::decode(packet)?;
            (request.GameId, request.ContractId)
        }
        _ => return Ok(None),
    };
    let game_id = visit.game_id();
    let Some(shop) = visit
        .contracts
        .token_shop
        .as_mut()
        .filter(|shop| shop.contract == Some(contract) && user == game_id)
    else {
        return Ok(Some(Vec::new()));
    };
    match code {
        opcode::C_CANCEL_CONTRACT => return cancel(visit).map(Some),
        opcode::C_MEDAL_STORE_COMMIT => {
            return commit(db, catalog, visit, contract).await.map(Some);
        }
        opcode::C_MEDAL_STORE_BUY_ADD_BASKET => {
            let request = C_MEDAL_STORE_BUY_ADD_BASKET::decode(packet)?;
            let Some(price) = shop.goods.price(request.ItemId) else {
                return Ok(Some(Vec::new()));
            };
            let offer = (request.ItemId, price);
            let stack = |item| catalog.items.max_stack(item);
            if !shop.basket.add(&shop.goods, offer, request.Amount, stack) {
                return system_message("SMT_MERCHANT_CANNOT_INSERT_BASKET_FULL", &[]).map(Some);
            }
        }
        _ => {
            let request = C_MEDAL_STORE_BUY_DEL_BASKET::decode(packet)?;
            if !shop.basket.remove(request.ItemId, request.Amount) {
                return Ok(Some(Vec::new()));
            }
        }
    }
    show_basket(db, &catalog, visit).await.map(Some)
}

async fn show_basket(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let Some((shop, contract)) = visit
        .contracts
        .token_shop
        .as_ref()
        .and_then(|shop| Some((shop, shop.contract?)))
    else {
        return Ok(Vec::new());
    };
    let owned = owned(db, visit, shop.goods.token_id).await?;
    let basket = shop.basket(catalog, visit.game_id(), contract, owned)?;
    Ok(vec![basket])
}

/// Buys what is in the basket. The tokens are counted and taken only now, together with the
/// goods, wherever they went since the window opened. A refused basket stays as it is.
async fn commit(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    contract: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(shop) = &visit.contracts.token_shop else {
        return Ok(Vec::new());
    };
    let (token, cost) = (shop.goods.token_id, shop.basket.cost(&shop.goods) as u32);
    let bought = shop.basket.0.clone();
    if bought.is_empty() {
        return Ok(Vec::new());
    }
    if visit.contracts.attached(StackRef::new(0, token)) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let (owner, goods) = (visit.character().Id, bought.clone());
    let outcome = with_database(db.clone(), move |store| {
        store
            .buy_with_tokens(owner, token, cost, &goods)
            .map_err(io::Error::other)
    })
    .await?;
    match outcome {
        TokenPurchase::TooFewTokens => {
            let name = format!("@item:{token}");
            return system_message("SMT_MEDALSTORE_LACK_MEDAL_ITEM", &[("ItemName", &name)]);
        }
        TokenPurchase::BagFull => {
            let mut frames = system_message("SMT_INVEN_FULL", &[])?;
            frames.extend(show_basket(db, &catalog, visit).await?);
            return Ok(frames);
        }
        TokenPurchase::Bought => {}
    }
    if let Some(shop) = &mut visit.contracts.token_shop {
        shop.contract = None;
        shop.basket = Basket::default();
    }
    let events = bought
        .iter()
        .map(|&(item, _)| achievements::Event::ItemBought(item));
    visit.achievement_events.extend(events);
    // The client answers this one by asking for a new contract on the same menu.
    let accepted = S_ACCEPT_CONTRACT {
        SenderId: visit.game_id(),
        RecipientId: 0,
        Type: CONTRACT_TYPE,
        Id: contract,
    };
    let mut frames = vec![accepted.encode()?];
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xx_shop() -> &'static tera_assets::TokenShop {
        tera_assets::token_shop(98309).unwrap()
    }

    #[test]
    fn a_basket_holds_eighteen_stacks_and_a_cost_that_fits() {
        let shop = xx_shop();
        let price = shop.price(19740).unwrap();
        let offer = (19740, price);

        // Gear does not stack: one copy per request and line.
        let mut basket = Basket::default();
        assert!(!basket.add(shop, offer, 2, |_| 1));
        for _ in 0..MAX_STACKS {
            assert!(basket.add(shop, offer, 1, |_| 1));
        }
        assert!(!basket.add(shop, offer, 1, |_| 1));
        assert_eq!(basket.cost(shop), price * 18);
        assert_eq!(basket.stacks(|_| 1).len(), 18);
        assert!(!basket.remove(19740, 2) && !basket.remove(19741, 1));
        assert!(basket.remove(19740, 1) && basket.add(shop, offer, 1, |_| 1));

        // Items that stack share a line, and its whole stacks count.
        let mut basket = Basket::default();
        assert!(basket.add(shop, offer, 95, |_| 10));
        assert!(basket.add(shop, offer, 85, |_| 10));
        assert!(!basket.add(shop, offer, 1, |_| 10));
        assert_eq!(basket.0, [(19740, 180)]);
        let last = basket.stacks(|_| 100).pop().unwrap();
        assert_eq!((last.ItemId, last.Amount), (19740, 80));
        for forged in [0, -1, i32::MIN, 181] {
            assert!(!basket.remove(19740, forged));
        }
        assert!(basket.remove(19740, 180) && basket.0.is_empty());

        // The amount is cut so that the cost still fits.
        for forged in [0, -1, i32::MIN] {
            assert!(!basket.add(shop, offer, forged, |_| u32::MAX));
        }
        assert!(basket.add(shop, offer, i32::MAX, |_| u32::MAX));
        assert_eq!(basket.0[0].1 as i32, i32::MAX / price);
        assert!(i32::MAX - basket.cost(shop) < price);
        assert!(!basket.add(shop, offer, 1, |_| u32::MAX));
    }
}
