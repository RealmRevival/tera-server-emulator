// SPDX-License-Identifier: AGPL-3.0-only
//! Searching the offers. What can be told from the kind of an item is worked out from the catalog,
//! before the database is asked for the offers of the kinds that are left.

use std::{cmp::Ordering, collections::BTreeSet, io, sync::Arc};

use tera_database::{Listing, Store};
use tera_datacenter::{ItemQuery, Limits, RuntimeCatalog};
use tera_protocol::{packets::*, wire::Packet};

use super::{Window, buy_fee};
use crate::{
    enchanting::item_level,
    online::Players,
    persistence::{Database, with_database},
    social::system_message,
    world::Visit,
};

/// Offers on one page of the client's list.
const PAGE: usize = 9;
/// The column a new search is sorted by: the price of one copy.
const UNIT_PRICE: i32 = 8;
/// When an offer was made or sold.
const DATE: i32 = 12;

/// The most past sales one search goes through: the last ones of the kinds it asks for.
const MOST_SALES: u32 = 5_000;
/// Kinds whose offers, and items whose options, are read at once. The others get to the database
/// in between.
const KINDS: usize = 2_000;
const ITEMS: usize = 500;
/// The most names of categories and item IDs of one request that count (emulator choice). The
/// categories of the client's window do not name that many together.
const MOST_CATEGORIES: usize = 256;
const MOST_ITEMS: usize = 1_000;

/// The two lists that can be searched.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum List {
    Offers,
    /// Sales of the last days.
    Past,
}

impl List {
    /// How a new search is sorted: the column, and whether the highest comes first.
    fn order(self) -> (i32, bool) {
        match self {
            Self::Offers => (UNIT_PRICE, false),
            Self::Past => (DATE, true),
        }
    }

    fn found(self, window: &mut Window) -> &mut Found {
        match self {
            Self::Offers => &mut window.found,
            Self::Past => &mut window.past,
        }
    }
}

/// Past sales are asked for like offers, only that their sellers need not be online.
pub(super) fn as_offers(
    request: C_TRADE_BROKER_HISTORY_ITEM_LIST_NEW,
) -> C_TRADE_BROKER_WAITING_ITEM_LIST_NEW {
    C_TRADE_BROKER_WAITING_ITEM_LIST_NEW {
        Name: request.Name,
        Categories: request.Categories,
        Items: request.Items,
        TypedName: request.TypedName,
        MinLevel: request.MinLevel,
        MaxLevel: request.MaxLevel,
        MinGrade: request.MinGrade,
        SellerOnline: false,
        Identified: request.Identified,
        Masterwork: request.Masterwork,
        Enchantable: request.Enchantable,
        MinItemLevel: request.MinItemLevel,
        MaxItemLevel: request.MaxItemLevel,
        Option: request.Option,
        OptionValue: request.OptionValue,
        OptionCompare: request.OptionCompare,
        MinRank: request.MinRank,
        MaxRank: request.MaxRank,
        MinEnchant: request.MinEnchant,
        MaxEnchant: request.MaxEnchant,
        MinPrice: request.MinPrice,
        MaxPrice: request.MaxPrice,
        Exact: request.Exact,
        WithSets: request.WithSets,
        MinPriceTcat: request.MinPriceTcat,
        MaxPriceTcat: request.MaxPriceTcat,
        Everything: request.Everything,
        Awakened: request.Awakened,
        Unbound: request.Unbound,
        Usable: request.Usable,
    }
}

/// The offers a player found, in the order the list shows them.
#[derive(Default)]
pub(super) struct Found {
    hits: Vec<Hit>,
}

pub(super) struct Hit {
    listing: Listing,
    item_level: f32,
}

/// What an offer must have, besides its kind.
#[derive(Clone, Default)]
struct Conditions {
    /// Nobody but these characters may sell it.
    sellers: Option<BTreeSet<i32>>,
    unidentified: Option<bool>,
    masterwork: bool,
    item_level: Limits,
    enchant: Limits,
    unit_price: (i64, i64),
    /// Nothing on this server is awakened or unbound.
    impossible: bool,
}

/// An option, or an enchant effect, that an item must have.
#[derive(Clone, Copy)]
struct OptionLine {
    /// A passivity type; 0 for any.
    kind: i32,
    value: f64,
    compare: i32,
}

impl OptionLine {
    fn fits(self, (kind, value): (i32, f32)) -> bool {
        let value = f64::from(value) - self.value;
        (self.kind <= 0 || self.kind == kind)
            && match self.compare {
                1 => value.abs() < 1e-6,
                2 => value < 1e-6,
                _ => value > -1e-6,
            }
    }
}

impl Conditions {
    fn fit(&self, catalog: &RuntimeCatalog, listing: &Listing) -> Option<f32> {
        let level = item_level(catalog, listing.item, listing.enchant);
        let unit = listing.price / i64::from(listing.amount.max(1));
        let (least, most) = self.unit_price;
        let fits = !self.impossible
            && self
                .sellers
                .as_ref()
                .is_none_or(|sellers| sellers.contains(&listing.seller))
            && self
                .unidentified
                .is_none_or(|unidentified| unidentified == (listing.unidentified != 0))
            && (!self.masterwork || listing.masterwork)
            && self.item_level.holds_level(level)
            && self.enchant.hold(listing.enchant as i32)
            && unit >= least
            && (most <= 0 || unit <= most);
        fits.then_some(level)
    }
}

/// The names, separated by `;`, that a request carries.
fn list(text: &str) -> impl Iterator<Item = &str> {
    text.split(';')
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

/// Kinds of items and conditions a request asks for. A text can stand for two searches: the client
/// takes words such as "masterwork" out of it and asks for the typed words besides.
fn parse(
    request: &C_TRADE_BROKER_WAITING_ITEM_LIST_NEW,
    catalog: &RuntimeCatalog,
    class: i32,
    sellers: Option<BTreeSet<i32>>,
) -> Vec<(BTreeSet<u32>, Conditions)> {
    let query = |text: &str| ItemQuery {
        text: text.to_owned(),
        exact: request.Exact,
        with_sets: request.WithSets,
        categories: list(&request.Categories)
            .take(MOST_CATEGORIES)
            .map(str::to_owned)
            .collect(),
        items: list(&request.Items)
            .take(MOST_ITEMS)
            .filter_map(|id| id.parse().ok())
            .collect(),
        level: Limits(
            request.MinLevel.max(0),
            Some(request.MaxLevel).filter(|&max| max > 0),
        ),
        rank: Limits::or_open(request.MinRank, request.MaxRank),
        min_grade: request.MinGrade,
        enchantable: request.Enchantable,
        class: request.Usable.then_some(class),
    };
    let item_level = Limits(
        request.MinItemLevel.max(0),
        Some(request.MaxItemLevel).filter(|&max| max > 0),
    );
    let conditions = Conditions {
        sellers,
        unidentified: match request.Identified {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        },
        masterwork: request.Masterwork,
        item_level,
        enchant: Limits::or_open(request.MinEnchant, request.MaxEnchant),
        unit_price: (request.MinPrice, request.MaxPrice),
        impossible: request.Awakened || request.Unbound,
    };
    let mut searches = vec![(query(&request.Name), conditions.clone())];
    if request.TypedName.trim() != request.Name.trim() && !request.TypedName.trim().is_empty() {
        let typed = Conditions {
            unidentified: None,
            masterwork: false,
            impossible: false,
            ..conditions
        };
        searches.push((query(&request.TypedName), typed));
    }
    searches
        .into_iter()
        .map(|(query, conditions)| (catalog.broker.find(&catalog.items, &query), conditions))
        .collect()
}

/// Goes through the offers or sales. The database is held for one batch at a time, and not while
/// anything is compared.
fn gather(
    db: &Database,
    catalog: &RuntimeCatalog,
    request: &C_TRADE_BROKER_WAITING_ITEM_LIST_NEW,
    (class, sellers): (i32, Option<BTreeSet<i32>>),
    list: List,
) -> io::Result<Vec<Hit>> {
    let searches = parse(request, catalog, class, sellers);
    let all = searches.iter().flat_map(|(kinds, _)| kinds.iter().copied());
    let all: Vec<u32> = all.collect::<BTreeSet<u32>>().into_iter().collect();
    let mut listings = Vec::new();
    match list {
        List::Offers => {
            for kinds in all.chunks(KINDS) {
                let found = db.lock().running_offers(kinds).map_err(io::Error::other)?;
                listings.extend(found);
            }
        }
        List::Past => {
            let found = db.lock().past_sales(&all, MOST_SALES);
            listings = found.map_err(io::Error::other)?;
        }
    }
    let fits = |listing: Listing| {
        let mut asked = searches
            .iter()
            .filter(|(kinds, _)| kinds.contains(&listing.item));
        let item_level = asked.find_map(|(_, conditions)| conditions.fit(catalog, &listing))?;
        Some(Hit {
            listing,
            item_level,
        })
    };
    let mut hits: Vec<Hit> = listings.into_iter().filter_map(fits).collect();
    if request.Option > 0 || request.OptionValue != 0.0 {
        let wanted = OptionLine {
            kind: request.Option,
            value: request.OptionValue,
            compare: request.OptionCompare,
        };
        hits = with_option(db, catalog, wanted, hits)?;
    }
    sort(&mut hits, catalog, list.order());
    Ok(hits)
}

/// Those that have an option: a line of the option set that works, or an effect of enchanting,
/// whatever the enchant of the item is now. Unidentified gear has no options yet, so none of it is
/// found, also not by its fixed effects.
fn with_option(
    db: &Database,
    catalog: &RuntimeCatalog,
    wanted: OptionLine,
    mut hits: Vec<Hit>,
) -> io::Result<Vec<Hit>> {
    hits.retain(|hit| hit.listing.unidentified == 0);
    let mut found = Vec::new();
    let mut hits = hits.into_iter().peekable();
    while hits.peek().is_some() {
        let batch: Vec<Hit> = hits.by_ref().take(ITEMS).collect();
        let instances: Vec<i64> = batch.iter().map(|hit| hit.listing.instance).collect();
        let lines = db
            .lock()
            .option_lines(&instances)
            .map_err(io::Error::other)?;
        found.extend(batch.into_iter().filter(|hit| {
            let lines = lines
                .get(&hit.listing.instance)
                .map_or(&[][..], Vec::as_slice);
            catalog
                .option_lines(hit.listing.item, lines)
                .filter_map(|(_, id)| catalog.passivity_value(id))
                .any(|line| wanted.fits(line))
        }));
    }
    Ok(found)
}

/// Answers a new search with its first page, the cheapest first.
pub(super) async fn search(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
    visit: &mut Visit,
    request: C_TRADE_BROKER_WAITING_ITEM_LIST_NEW,
    list: List,
) -> io::Result<Vec<Vec<u8>>> {
    let named = [
        &request.Name,
        &request.Categories,
        &request.Items,
        &request.TypedName,
    ];
    if !request.Everything && named.iter().all(|text| text.trim().is_empty()) {
        return system_message("SMT_TRADE_BROKER_CANT_SEARCH_ALL", &[]);
    }
    let own = visit.character().Id;
    let sellers = request.SellerOnline.then(|| {
        let players = players.lock();
        let ids = players.players.values().map(|player| player.id);
        ids.filter(|&id| id != own).collect()
    });
    let who = (visit.character().Class, sellers);
    let (store, known) = (db.clone(), catalog.clone());
    let hits =
        tokio::task::spawn_blocking(move || gather(&store, &known, &request, who, list)).await;
    let hits = hits.map_err(io::Error::other)??;
    if let Some(window) = &mut visit.contracts.broker {
        *list.found(window) = Found { hits };
    }
    page(db, &catalog, players, visit, list, 0).await
}

/// Sorts what was found by a column of the list and shows the first page.
pub(super) async fn sort_by(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    players: &Players,
    visit: &mut Visit,
    list: List,
    order: (i32, bool),
) -> io::Result<Vec<Vec<u8>>> {
    if let Some(window) = &mut visit.contracts.broker {
        let mut hits = std::mem::take(&mut list.found(window).hits);
        let known = catalog.clone();
        let sorted = tokio::task::spawn_blocking(move || {
            sort(&mut hits, &known, order);
            hits
        });
        list.found(window).hits = sorted.await.map_err(io::Error::other)?;
    }
    page(db, &catalog, players, visit, list, 0).await
}

/// Shows a page of what was found. What is gone since is left out; a page that is not there gets
/// no answer.
pub(super) async fn page(
    db: Database,
    catalog: &RuntimeCatalog,
    players: &Players,
    visit: &mut Visit,
    list: List,
    page: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(window) = &mut visit.contracts.broker else {
        return Ok(Vec::new());
    };
    let found = &list.found(window).hits;
    let pages = found.len().div_ceil(PAGE).max(1);
    let Some(index) = usize::try_from(page).ok().filter(|&index| index < pages) else {
        return Ok(Vec::new());
    };
    let shown: Vec<Shown> = found
        .iter()
        .skip(index * PAGE)
        .take(PAGE)
        .map(|hit| Shown {
            id: hit.listing.id,
            item_level: hit.item_level,
            rank: rank(catalog, hit.listing.item),
        })
        .collect();
    let own = visit.character().Id;
    let pages = pages as i32;
    let players = Arc::clone(players);
    let frame = with_database(db, move |store| match list {
        List::Offers => S_TRADE_BROKER_WAITING_ITEM_LIST {
            Offers: offers(store, &players, &shown, own)?,
            Page: page,
            Pages: pages,
        }
        .encode(),
        List::Past => S_TRADE_BROKER_HISTORY_ITEM_LIST {
            Sales: past_sales(store, &shown)?,
            Page: page,
            Pages: pages,
        }
        .encode(),
    })
    .await?;
    Ok(vec![frame])
}

fn rank(catalog: &RuntimeCatalog, item: u32) -> i32 {
    catalog.broker.item(item).map_or(0, |item| item.rank)
}

/// A line of a page, before the rest of it is read again.
struct Shown {
    id: i32,
    item_level: f32,
    rank: i32,
}

fn offers(
    store: &Store,
    players: &Players,
    shown: &[Shown],
    own: i32,
) -> io::Result<Vec<BrokerFoundOffer>> {
    let mut offers = Vec::new();
    let now = tokio::time::Instant::now();
    for &Shown {
        id,
        item_level,
        rank,
    } in shown
    {
        if let Some((offer, seller)) = store.running_offer(id).map_err(io::Error::other)? {
            let (there, wait) = {
                let online = players.lock();
                let there = online.players.contains_key(&offer.seller);
                (there, online.haggling.wait(own, offer.id, now))
            };
            offers.push(BrokerFoundOffer {
                Seller: seller,
                TradeId: offer.id,
                DbId: offer.instance,
                ItemId: offer.item,
                Amount: offer.amount as i32,
                Enchant: offer.enchant as i32,
                Masterwork: offer.masterwork,
                Unidentified: offer.unidentified as i32,
                Price: offer.price,
                PriceWithFee: offer.price + buy_fee(offer.price),
                SellerState: match offer.seller == own {
                    true => 3,
                    false => i32::from(!there),
                },
                BargainWait: wait.as_millis() as i64,
                SellerId: offer.seller,
                ItemLevel: item_level,
                Rank: rank,
                ..Default::default()
            });
        }
    }
    Ok(offers)
}

fn past_sales(store: &Store, shown: &[Shown]) -> io::Result<Vec<BrokerPastSale>> {
    let mut sales = Vec::new();
    for &Shown {
        id,
        item_level,
        rank,
    } in shown
    {
        if let Some((sale, seller)) = store.past_sale(id).map_err(io::Error::other)? {
            sales.push(BrokerPastSale {
                Seller: seller,
                TradeId: sale.id,
                DbId: sale.instance,
                ItemId: sale.item,
                Amount: sale.amount as i32,
                Enchant: sale.enchant as i32,
                Masterwork: sale.masterwork,
                Unidentified: sale.unidentified as i32,
                SellerId: sale.seller,
                SoldAt: sale.at,
                Price: sale.price,
                ItemLevel: item_level,
                Rank: rank,
                ..Default::default()
            });
        }
    }
    Ok(sales)
}

/// Sorts by a column as the client numbers them. Of equal offers the older one comes first.
fn sort(hits: &mut [Hit], catalog: &RuntimeCatalog, (column, descending): (i32, bool)) {
    let unit = |hit: &Hit| hit.listing.price / i64::from(hit.listing.amount.max(1));
    let name = |hit: &Hit| {
        let item = catalog.broker.item(hit.listing.item);
        item.map_or("", |item| item.name.as_str())
    };
    let compare = |a: &Hit, b: &Hit| match column {
        0 => name(a).cmp(name(b)),
        1 => {
            let grade = |hit: &Hit| catalog.items.rare_grade(hit.listing.item);
            grade(a).cmp(&grade(b))
        }
        2 => a.listing.enchant.cmp(&b.listing.enchant),
        3 => a.listing.unidentified.cmp(&b.listing.unidentified),
        4 => rank(catalog, a.listing.item).cmp(&rank(catalog, b.listing.item)),
        5 => a.listing.amount.cmp(&b.listing.amount),
        6 => {
            let level = |hit: &Hit| catalog.items.item_level(hit.listing.item);
            level(a).cmp(&level(b))
        }
        7 | 14 => a.listing.price.cmp(&b.listing.price),
        8 | 15 => unit(a).cmp(&unit(b)),
        9 => a.item_level.total_cmp(&b.item_level),
        10 => a.listing.masterwork.cmp(&b.listing.masterwork),
        DATE => a.listing.at.cmp(&b.listing.at),
        // The rest are about the second currency and other things no item has here.
        _ => Ordering::Equal,
    };
    hits.sort_by(|a, b| {
        let order = compare(a, b);
        let order = if descending { order.reverse() } else { order };
        order.then(a.listing.id.cmp(&b.listing.id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_option_is_compared_as_asked() {
        let wanted = |kind, value, compare| OptionLine {
            kind,
            value,
            compare,
        };
        let line = (1001, 1.05_f32);
        assert!(wanted(1001, 1.05, 0).fits(line) && wanted(1001, 1.0, 0).fits(line));
        assert!(!wanted(1001, 1.06, 0).fits(line) && !wanted(1002, 1.0, 0).fits(line));
        assert!(wanted(1001, 1.05, 1).fits(line) && !wanted(1001, 1.0, 1).fits(line));
        assert!(wanted(1001, 1.05, 2).fits(line) && !wanted(1001, 1.0, 2).fits(line));
        // Without a kind any line will do.
        assert!(wanted(0, 1.0, 0).fits(line) && !wanted(0, 2.0, 0).fits(line));
    }
}
