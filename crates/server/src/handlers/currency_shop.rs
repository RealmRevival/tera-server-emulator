// SPDX-License-Identifier: AGPL-3.0-only
//! Shops that take something else than gold; the matching window has one for the medals of Ace
//! dungeons (contract type 80), which opens anywhere. The others take a token (contract type 20) or the points of a
//! reputation (type 49). Using a token from the bag opens its own shop
//! (`services/token_shops.tsv`) and does not use it up; other shops are at merchants
//! (`services/shop_npcs.tsv`). What points buy, and for how much, comes from the client data.
//! The battleground window opens the shop for its credits anywhere (type 50).

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_assets::{Currency, CurrencyShop};
use tera_database::{Container, ShopPurchase};
use tera_datacenter::{QuestNpc, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    achievements,
    handlers::interactions::has_walked_away,
    inventory, merchant,
    persistence::{Database, with_database},
    social::{system_chat, system_message},
    world::{StackRef, Visit},
};

const ACE_CONTRACT: i32 = 80;
const TOKEN_CONTRACT: i32 = 20;
const POINT_CONTRACT: i32 = 49;
const BATTLEGROUND_CONTRACT: i32 = 50;
/// The most stacks one basket holds.
const MAX_STACKS: u32 = 18;
static NEXT_ID: AtomicI32 = AtomicI32::new(80_000);

/// Whether these are the medals of Ace dungeons.
fn is_medals(currency: Currency) -> bool {
    tera_assets::ace_shop().is_some_and(|shop| shop.currency == currency)
}

fn contract_type(currency: Currency) -> i32 {
    match currency {
        currency if is_medals(currency) => ACE_CONTRACT,
        Currency::Token(_) => TOKEN_CONTRACT,
        Currency::Reputation(id) if tera_assets::battleground_shop(id).is_some() => {
            BATTLEGROUND_CONTRACT
        }
        Currency::Reputation(_) => POINT_CONTRACT,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Offer {
    item: u32,
    price: i32,
    /// The grade of the reputation that it takes.
    grade: i32,
}

/// What a shop sells on this server.
#[derive(Clone)]
struct Goods {
    currency: Currency,
    menu_id: i32,
    /// The name of each tab and its offers.
    tabs: Vec<(i32, Vec<Offer>)>,
}

impl Goods {
    /// Goods of an event are kept out, and a token of one opens nothing: nobody knows when they
    /// should end, so they would last for good. So are goods for points that the client data has
    /// no price for.
    fn on_offer(catalog: &RuntimeCatalog, shop: &CurrencyShop) -> Option<Self> {
        let priced = |&(item, price): &(u32, i32)| match shop.currency {
            Currency::Token(_) => Some(Offer {
                item,
                price,
                grade: 0,
            }),
            Currency::Reputation(id) => {
                let good = catalog.reputation(id)?.goods.get(&item)?;
                Some(Offer {
                    item,
                    price: good.price,
                    grade: good.grade,
                })
            }
        };
        if let Currency::Token(token) = shop.currency
            && catalog.items.is_event_item(token)
        {
            return None;
        }
        let tabs: Vec<_> = shop
            .tabs
            .iter()
            .map(|tab| {
                let offers = tab.goods.iter().filter_map(priced);
                let offers = offers
                    .filter(|offer| offer.price > 0 && !catalog.items.is_event_item(offer.item));
                (tab.name_id, offers.collect::<Vec<_>>())
            })
            .filter(|(_, offers)| !offers.is_empty())
            .collect();
        (!tabs.is_empty()).then_some(Self {
            currency: shop.currency,
            menu_id: shop.menu_id,
            tabs,
        })
    }

    fn offer(&self, item: u32) -> Option<Offer> {
        let mut offers = self.tabs.iter().flat_map(|(_, offers)| offers);
        offers.find(|offer| offer.item == item).copied()
    }
}

/// What the player has of a currency.
#[derive(Clone, Copy, Default)]
struct Held {
    amount: i64,
    /// The grade with the reputation.
    grade: i32,
}

pub(crate) struct OpenShop {
    /// The open contract. A purchase ends it, and the client then asks for the next one.
    contract: Option<i32>,
    goods: Goods,
    /// Where the player stood.
    opened_at: (i32, [f32; 3]),
    basket: Basket,
}

/// Items and amounts to buy: one line per stackable item, and one per copy of the others.
#[derive(Default)]
struct Basket(Vec<(u32, u32)>);

impl Basket {
    /// The price of everything. [`Self::add`] keeps it within an `i32`.
    fn cost(&self, goods: &Goods) -> i32 {
        self.0
            .iter()
            .map(|&(item, amount)| goods.offer(item).map_or(0, |offer| offer.price) * amount as i32)
            .sum()
    }

    /// Adds `amount` copies, fewer if the cost would not fit an `i32`. `false`, with nothing
    /// changed, when that leaves none, when they would need more than [`MAX_STACKS`] stacks, or
    /// for several copies at once of an item that does not stack.
    fn add(
        &mut self,
        goods: &Goods,
        offer: Offer,
        amount: i32,
        max_stack: impl Fn(u32) -> u32,
    ) -> bool {
        let Offer { item, price, .. } = offer;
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
    fn stacks(&self, max_stack: impl Fn(u32) -> u32) -> Vec<ShopBasketItem> {
        let mut stacks = Vec::new();
        for &(item, mut left) in &self.0 {
            while left > 0 {
                let amount = left.min(max_stack(item));
                stacks.push(ShopBasketItem {
                    ItemId: item,
                    Amount: amount as i32,
                });
                left -= amount;
            }
        }
        stacks
    }
}

impl OpenShop {
    fn sell_list(&self, game_id: u64, contract: i32, held: Held) -> io::Result<Vec<u8>> {
        let tabs = &self.goods.tabs;
        match self.goods.currency {
            Currency::Reputation(reputation) if is_medals(self.goods.currency) => {
                let tabs = tabs.iter().map(|(name, offers)| AceShopTab {
                    Items: offers
                        .iter()
                        .map(|offer| AceShopItem {
                            ItemId: offer.item,
                            Price: offer.price,
                            Grade: offer.grade,
                        })
                        .collect(),
                    NameId: *name,
                });
                S_DUNGEON_WORK_POINT_STORE_SELL_LIST {
                    Tabs: tabs.collect(),
                    GameId: game_id,
                    ContractId: contract,
                    MenuId: self.goods.menu_id,
                    Points: held.amount as i32,
                    Grade: held.grade,
                    Reputation: reputation,
                }
                .encode()
            }
            Currency::Token(token) => {
                let tabs = tabs.iter().map(|(name, offers)| TokenShopTab {
                    Items: offers
                        .iter()
                        .map(|offer| TokenShopItem {
                            ItemId: offer.item,
                            Price: offer.price,
                            ..Default::default()
                        })
                        .collect(),
                    NameId: *name,
                });
                S_MEDAL_STORE_SELL_LIST {
                    Tabs: tabs.collect(),
                    GameId: game_id,
                    ContractId: contract,
                    MenuId: self.goods.menu_id,
                    TokensOwned: held.amount,
                    TokenItemId: token,
                    ..Default::default()
                }
                .encode()
            }
            Currency::Reputation(reputation)
                if contract_type(self.goods.currency) == BATTLEGROUND_CONTRACT =>
            {
                let tabs = tabs.iter().map(|(name, offers)| BattlegroundShopTab {
                    Items: offers
                        .iter()
                        .map(|offer| BattlegroundShopItem {
                            ItemId: offer.item,
                            Price: offer.price,
                            Grade: offer.grade,
                        })
                        .collect(),
                    NameId: *name,
                });
                S_BATTLE_FIELD_POINT_STORE_SELL_LIST {
                    Tabs: tabs.collect(),
                    GameId: game_id,
                    ContractId: contract,
                    MenuId: self.goods.menu_id,
                    Points: held.amount as i32,
                    Grade: held.grade,
                    Reputation: reputation,
                }
                .encode()
            }
            Currency::Reputation(reputation) => {
                let tabs = tabs.iter().map(|(name, offers)| PointShopTab {
                    Items: offers
                        .iter()
                        .map(|offer| PointShopItem {
                            ItemId: offer.item,
                            Price: offer.price,
                            Grade: offer.grade,
                            ..Default::default()
                        })
                        .collect(),
                    NameId: *name,
                });
                S_POINT_STORE_SELL_LIST {
                    Tabs: tabs.collect(),
                    GameId: game_id,
                    ContractId: contract,
                    MenuId: self.goods.menu_id,
                    Points: held.amount as i32,
                    Grade: held.grade,
                    Reputation: reputation,
                    ..Default::default()
                }
                .encode()
            }
        }
    }

    fn basket(
        &self,
        catalog: &RuntimeCatalog,
        game_id: u64,
        contract: i32,
        held: Held,
    ) -> io::Result<Vec<u8>> {
        let items = self.basket.stacks(|item| catalog.items.max_stack(item));
        let cost = self.basket.cost(&self.goods);
        match self.goods.currency {
            currency if is_medals(currency) => S_DUNGEON_WORK_POINT_STORE_BASKET {
                Items: items,
                GameId: game_id,
                ContractId: contract,
                Points: held.amount as i32,
                Grade: held.grade,
                Cost: cost,
            }
            .encode(),
            Currency::Token(_) => S_MEDAL_STORE_BASKET {
                Items: items,
                GameId: game_id,
                ContractId: contract,
                TokensOwned: held.amount,
                Cost: cost,
            }
            .encode(),
            currency if contract_type(currency) == BATTLEGROUND_CONTRACT => {
                S_BATTLE_FIELD_POINT_STORE_BASKET {
                    Items: items,
                    GameId: game_id,
                    ContractId: contract,
                    Points: held.amount as i32,
                    Grade: held.grade,
                    Cost: cost,
                }
                .encode()
            }
            Currency::Reputation(_) => S_POINT_STORE_BASKET {
                Items: items,
                GameId: game_id,
                ContractId: contract,
                Points: held.amount as i32,
                Grade: held.grade,
                Cost: cost,
            }
            .encode(),
        }
    }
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

async fn held(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    currency: Currency,
) -> io::Result<Held> {
    match currency {
        Currency::Token(token) => {
            let stacks = stacks(db, visit, token).await?;
            Ok(Held {
                amount: stacks.iter().map(|&(_, amount)| i64::from(amount)).sum(),
                grade: 0,
            })
        }
        Currency::Reputation(id) => {
            let owner = visit.character().Id;
            let known = with_database(db, move |store| {
                store.reputations(owner).map_err(io::Error::other)
            })
            .await?;
            let points = known.iter().find(|&&(known, _)| known == id);
            Ok(Held {
                amount: points.map_or(0, |&(_, points)| i64::from(points)),
                grade: catalog.reputation(id).map_or(0, |known| known.grade),
            })
        }
    }
}

/// Opens the shop of the token that the player used, or says why there is none. The player must
/// carry the token, as the very stack `instance` when the request names one, and keeps it.
pub(crate) async fn use_token(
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
    if let Some(goods) = shop.and_then(|shop| Goods::on_offer(catalog, shop)) {
        let here = visit.location();
        return begin(db, catalog, visit, goods, here).await;
    }
    if shop.is_some() {
        return system_chat("The shop for this token is closed: its event is over.");
    }
    if let Some((zone, template)) = tera_assets::token_merchant(token) {
        let npc = QuestNpc {
            hunting_zone_id: zone,
            template_id: template,
        };
        let name = catalog.combat.npc(npc).map(|npc| npc.name.trim());
        let name = name.filter(|name| !name.is_empty());
        let name = name.unwrap_or("A merchant");
        return system_chat(&format!("{name} takes this token."));
    }
    system_chat(if tera_assets::merchant_takes_token(token) {
        "A merchant takes this token, but does not trade yet."
    } else {
        "No shop for this token is known."
    })
}

/// Opens the shop for ace medals from the matching window, wherever the player is.
async fn for_medals(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    let shop = tera_assets::ace_shop();
    let Some(goods) = shop.and_then(|shop| Goods::on_offer(catalog, shop)) else {
        return Ok(Vec::new());
    };
    let here = visit.location();
    begin(db, catalog, visit, goods, here).await
}

/// Opens `shop` at its merchant.
pub(crate) async fn at_merchant(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    shop: &CurrencyShop,
) -> io::Result<Vec<Vec<u8>>> {
    let here = visit.location();
    match Goods::on_offer(catalog, shop) {
        Some(goods) => begin(db, catalog, visit, goods, here).await,
        None => system_chat("This merchant has nothing to sell yet."),
    }
}

/// Opens the shop for the credits `reputation` from the battleground window, wherever the player
/// is. A forged request for the points of merchants opens nothing.
async fn from_battleground_window(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    reputation: i32,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 {
        return Ok(Vec::new());
    }
    let shop = tera_assets::battleground_shop(reputation);
    let Some(goods) = shop.and_then(|shop| Goods::on_offer(catalog, shop)) else {
        return Ok(Vec::new());
    };
    let here = visit.location();
    begin(db, catalog, visit, goods, here).await
}

/// Starts a new contract with an empty basket. Any other trade ends.
async fn begin(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    goods: Goods,
    opened_at: (i32, [f32; 3]),
) -> io::Result<Vec<Vec<u8>>> {
    let held = held(db, catalog, visit, goods.currency).await?;
    let mut frames = merchant::cancel_all(visit)?;
    let contract = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let game_id = visit.game_id();
    frames.push(
        S_REQUEST_CONTRACT {
            SenderName: visit.character().Name.clone(),
            SenderId: game_id,
            Type: contract_type(goods.currency),
            Id: contract,
            ..Default::default()
        }
        .encode()?,
    );
    let shop = OpenShop {
        contract: Some(contract),
        goods,
        opened_at,
        basket: Basket::default(),
    };
    frames.push(shop.sell_list(game_id, contract, held)?);
    visit.contracts.currency_shop = Some(shop);
    Ok(frames)
}

/// Ends the open contract, if any, which closes the window.
pub(crate) fn cancel(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some(shop) = visit.contracts.currency_shop.take() else {
        return Ok(Vec::new());
    };
    let Some(contract) = shop.contract else {
        return Ok(Vec::new());
    };
    Ok(vec![
        S_CANCEL_CONTRACT {
            SenderId: visit.game_id(),
            Type: contract_type(shop.goods.currency),
            Id: contract,
            ..Default::default()
        }
        .encode()?,
    ])
}

/// Ends the contract once the player has moved away from the shop.
pub(crate) fn close_if_outside(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    match &visit.contracts.currency_shop {
        Some(shop) if has_walked_away(visit, shop.opened_at) => cancel(visit),
        _ => Ok(Vec::new()),
    }
}

enum Wish {
    /// The client asks for this only after a purchase, for the shop it was in.
    GoOn(Option<i32>),
    Leave,
    Add(u32, i32),
    Remove(u32, i32),
    Commit,
}

/// A request to one of these shops: the contract type, the player and contract it names, and
/// what it wants.
fn wish(code: u16, packet: &[u8]) -> io::Result<Option<(i32, u64, i32, Wish)>> {
    macro_rules! change {
        ($packet:ident, $kind:expr, $wish:expr) => {{
            let request = $packet::decode(packet)?;
            let wish = $wish(request.ItemId, request.Amount);
            ($kind, request.GameId, request.ContractId, wish)
        }};
    }
    macro_rules! commit {
        ($packet:ident, $kind:expr) => {{
            let request = $packet::decode(packet)?;
            ($kind, request.GameId, request.ContractId, Wish::Commit)
        }};
    }
    let wish = match code {
        opcode::C_DUNGEON_WORK_POINT_STORE_BUY_ADD_BASKET => change!(
            C_DUNGEON_WORK_POINT_STORE_BUY_ADD_BASKET,
            ACE_CONTRACT,
            Wish::Add
        ),
        opcode::C_DUNGEON_WORK_POINT_STORE_BUY_DEL_BASKET => change!(
            C_DUNGEON_WORK_POINT_STORE_BUY_DEL_BASKET,
            ACE_CONTRACT,
            Wish::Remove
        ),
        opcode::C_DUNGEON_WORK_POINT_STORE_COMMIT => {
            commit!(C_DUNGEON_WORK_POINT_STORE_COMMIT, ACE_CONTRACT)
        }
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            let menu = <[u8; 4]>::try_from(request.Data.as_slice()).ok();
            let wish = Wish::GoOn(menu.map(i32::from_le_bytes));
            (request.Type, 0, 0, wish)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            (request.Type, 0, request.Id, Wish::Leave)
        }
        opcode::C_MEDAL_STORE_BUY_ADD_BASKET => {
            change!(C_MEDAL_STORE_BUY_ADD_BASKET, TOKEN_CONTRACT, Wish::Add)
        }
        opcode::C_MEDAL_STORE_BUY_DEL_BASKET => {
            change!(C_MEDAL_STORE_BUY_DEL_BASKET, TOKEN_CONTRACT, Wish::Remove)
        }
        opcode::C_MEDAL_STORE_COMMIT => commit!(C_MEDAL_STORE_COMMIT, TOKEN_CONTRACT),
        opcode::C_POINT_STORE_BUY_ADD_BASKET => {
            change!(C_POINT_STORE_BUY_ADD_BASKET, POINT_CONTRACT, Wish::Add)
        }
        opcode::C_POINT_STORE_BUY_DEL_BASKET => {
            change!(C_POINT_STORE_BUY_DEL_BASKET, POINT_CONTRACT, Wish::Remove)
        }
        opcode::C_POINT_STORE_COMMIT => commit!(C_POINT_STORE_COMMIT, POINT_CONTRACT),
        opcode::C_BATTLE_FIELD_POINT_STORE_BUY_ADD_BASKET => change!(
            C_BATTLE_FIELD_POINT_STORE_BUY_ADD_BASKET,
            BATTLEGROUND_CONTRACT,
            Wish::Add
        ),
        opcode::C_BATTLE_FIELD_POINT_STORE_BUY_DEL_BASKET => change!(
            C_BATTLE_FIELD_POINT_STORE_BUY_DEL_BASKET,
            BATTLEGROUND_CONTRACT,
            Wish::Remove
        ),
        opcode::C_BATTLE_FIELD_POINT_STORE_COMMIT => {
            commit!(C_BATTLE_FIELD_POINT_STORE_COMMIT, BATTLEGROUND_CONTRACT)
        }
        _ => return Ok(None),
    };
    Ok([
        ACE_CONTRACT,
        TOKEN_CONTRACT,
        POINT_CONTRACT,
        BATTLEGROUND_CONTRACT,
    ]
    .contains(&wish.0)
    .then_some(wish))
}

pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if code == opcode::C_VIEW_BATTLEFIELD_STORE {
        let reputation = C_VIEW_BATTLEFIELD_STORE::decode(packet)?.Reputation;
        return from_battleground_window(db, &catalog, visit, reputation)
            .await
            .map(Some);
    }
    if code == opcode::C_VIEW_DUNGEONWORK_STORE {
        return for_medals(db, &catalog, visit).await.map(Some);
    }
    let Some((kind, user, contract, wish)) = wish(code, packet)? else {
        return Ok(None);
    };
    // Death and moves without a position report (skills) close the shop here.
    if visit.vitals().hp <= 0 {
        return cancel(visit).map(Some);
    }
    let closed = close_if_outside(visit)?;
    if !closed.is_empty() {
        return Ok(Some(closed));
    }
    let game_id = visit.game_id();
    let shop = visit.contracts.currency_shop.as_mut();
    let Some(shop) = shop.filter(|shop| contract_type(shop.goods.currency) == kind) else {
        return Ok(Some(Vec::new()));
    };
    if let Wish::GoOn(menu) = wish {
        if menu != Some(shop.goods.menu_id) {
            return Ok(Some(Vec::new()));
        }
        // It stays where it was, wherever the player has gone since.
        let (goods, opened_at) = (shop.goods.clone(), shop.opened_at);
        return begin(db, &catalog, visit, goods, opened_at).await.map(Some);
    }
    let own = user == game_id || matches!(wish, Wish::Leave);
    if shop.contract != Some(contract) || !own {
        return Ok(Some(Vec::new()));
    }
    match wish {
        Wish::GoOn(_) => {}
        Wish::Leave => return cancel(visit).map(Some),
        Wish::Commit => return commit(db, catalog, visit, contract).await.map(Some),
        Wish::Add(item, amount) => {
            let Some(offer) = shop.goods.offer(item) else {
                return Ok(Some(Vec::new()));
            };
            if !reaches(&catalog, shop.goods.currency, offer) {
                return system_message("SMT_CANNOT_BUY_REPUTATION_ITEM", &[]).map(Some);
            }
            let stack = |item| catalog.items.max_stack(item);
            if !shop.basket.add(&shop.goods, offer, amount, stack) {
                return system_message("SMT_MERCHANT_CANNOT_INSERT_BASKET_FULL", &[]).map(Some);
            }
        }
        Wish::Remove(item, amount) => {
            if !shop.basket.remove(item, amount) {
                return Ok(Some(Vec::new()));
            }
        }
    }
    show_basket(db, &catalog, visit).await.map(Some)
}

/// Whether a character has the grade that `offer` takes. All have the same: the first one.
fn reaches(catalog: &RuntimeCatalog, currency: Currency, offer: Offer) -> bool {
    match currency {
        Currency::Token(_) => true,
        Currency::Reputation(id) => catalog
            .reputation(id)
            .is_some_and(|known| known.grade >= offer.grade),
    }
}

async fn show_basket(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let shop = visit.contracts.currency_shop.as_ref();
    let Some((shop, contract)) = shop.and_then(|shop| Some((shop, shop.contract?))) else {
        return Ok(Vec::new());
    };
    let held = held(db, catalog, visit, shop.goods.currency).await?;
    let basket = shop.basket(catalog, visit.game_id(), contract, held)?;
    Ok(vec![basket])
}

/// Buys what is in the basket. The currency is counted and taken only now, together with the
/// goods, wherever it went since the window opened. A refused basket stays as it is.
async fn commit(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    contract: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(shop) = &visit.contracts.currency_shop else {
        return Ok(Vec::new());
    };
    let (currency, cost) = (shop.goods.currency, shop.basket.cost(&shop.goods) as u32);
    let bought = shop.basket.0.clone();
    if bought.is_empty() {
        return Ok(Vec::new());
    }
    if let Currency::Token(token) = currency
        && visit.contracts.attached(StackRef::new(0, token))
    {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let (owner, goods) = (visit.character().Id, bought.clone());
    let outcome = with_database(db.clone(), move |store| {
        match currency {
            Currency::Token(token) => store.buy_with_tokens(owner, token, cost, &goods),
            Currency::Reputation(id) => store.buy_with_points(owner, id, cost, &goods),
        }
        .map_err(io::Error::other)
    })
    .await?;
    match outcome {
        ShopPurchase::TooLittle => {
            return match currency {
                Currency::Token(token) => {
                    let name = format!("@item:{token}");
                    system_message("SMT_MEDALSTORE_LACK_MEDAL_ITEM", &[("ItemName", &name)])
                }
                Currency::Reputation(id) => {
                    let name = format!("@npcguild:{id}");
                    system_message("SMT_POINTSTORE_LACK_REPUTATION", &[("NPCGuildName", &name)])
                }
            };
        }
        ShopPurchase::BagFull => {
            let mut frames = system_message("SMT_INVEN_FULL", &[])?;
            frames.extend(show_basket(db, &catalog, visit).await?);
            return Ok(frames);
        }
        ShopPurchase::Bought => {}
    }
    if let Some(shop) = &mut visit.contracts.currency_shop {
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
        Type: contract_type(currency),
        Id: contract,
    };
    let mut frames = vec![accepted.encode()?];
    if let Currency::Reputation(id) = currency {
        let left = held(db.clone(), &catalog, visit, currency).await?;
        frames.extend(crate::handlers::vanguard::points(
            &catalog,
            visit,
            id,
            left.amount as i32,
        )?);
        if is_medals(currency) {
            let medals = left.amount as i32;
            frames.push(S_DUNGEON_WORK_UPDATE_MEDAL_COUNT { Medals: medals }.encode()?);
        }
    }
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xx_shop() -> Goods {
        let shop = tera_assets::token_shop(98309).unwrap();
        Goods::on_offer(&RuntimeCatalog::default(), shop).unwrap()
    }

    #[test]
    fn a_basket_holds_eighteen_stacks_and_a_cost_that_fits() {
        let shop = &xx_shop();
        let offer = shop.offer(19740).unwrap();
        let price = offer.price;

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
