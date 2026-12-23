// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{Crystal, Item, ItemState, NewOptions, TakeParcel};
use tera_protocol::packets::C_CREATE_USER;

const ORE: u32 = 20;
const SWORD: u32 = 30;
const RUNE: u32 = 40;
const LIMITS: OfferLimits = OfferLimits {
    running: 3,
    unsettled: 2,
};
const NOW: i64 = 1_800_000_000;

fn kind(item: u32) -> PricedKind {
    PricedKind {
        item,
        enchant: 0,
        masterwork: false,
        unidentified: false,
    }
}

struct Market(Store);

impl Market {
    /// Three characters with 1,000 copper each; ore stacks to 100.
    fn new() -> Self {
        Self::with(Store::open(std::path::Path::new(":memory:")).unwrap())
    }

    fn with(mut db: Store) -> Self {
        for name in ["Alice", "Boris", "Clara"] {
            let user = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(db.create(name, &user).unwrap());
        }
        db.clock().stop(NOW);
        db.limit_stacks(|item| if item == ORE { 100 } else { 1 })
            .unwrap();
        for owner in 1..=3 {
            db.connection
                .execute("UPDATE characters SET money=1000 WHERE id=?1", [owner])
                .unwrap();
        }
        db.exchange(1, &[(ORE, 100), (SWORD, 1)], 0)
            .unwrap()
            .unwrap();
        Self(db)
    }

    fn bag(&self, owner: i32) -> Vec<Item> {
        self.0.items(owner, Container::Inventory).unwrap()
    }

    fn amounts(&self, owner: i32) -> Vec<(u32, u32)> {
        let bag = self.bag(owner);
        bag.iter()
            .map(|item| (item.template, item.amount))
            .collect()
    }

    fn money(&self, owner: i32) -> i64 {
        self.0.money(owner).unwrap()
    }

    /// Alice offers a part of an item she has in her bag, for a fee of 5.
    fn offer(&mut self, item: u32, amount: u32, price: i64) -> OfferOutcome {
        let bag = self.bag(1);
        let instance = bag.iter().find(|held| held.template == item);
        let offer = NewOffer {
            instance: instance.map_or(0, |held| held.db_id),
            item,
            amount,
            price,
            fee: 5,
        };
        self.0.offer_item(1, &offer, LIMITS).unwrap()
    }

    fn offered(&mut self, item: u32, amount: u32, price: i64) -> i32 {
        match self.offer(item, amount, price) {
            OfferOutcome::Offered(id) => id,
            refused => panic!("{refused:?}"),
        }
    }

    fn sql(&self, sql: &str) {
        self.0.connection.execute(sql, []).unwrap();
    }

    fn count(&self, sql: &str) -> i64 {
        let row = |row: &Row<'_>| row.get(0);
        self.0.connection.query_row(sql, [], row).unwrap()
    }
}

#[test]
fn an_offered_item_leaves_the_bag_with_its_state_and_comes_back() {
    let mut market = Market::new();
    let sword = market.bag(1)[1].db_id;
    market.sql("UPDATE inventory_items SET enchant=7 WHERE item_id=30");
    let state = ItemState {
        crystals: vec![Crystal {
            socket: 1,
            item: RUNE,
            bound: false,
        }],
        ..Default::default()
    };
    assert!(market.0.set_item_state(1, sword, &state).unwrap());
    let whole = market.offered(SWORD, 1, 900);
    let part = market.offered(ORE, 30, 60);
    assert_eq!(market.amounts(1), [(ORE, 70)]);
    assert_eq!(market.money(1), 990);
    let offers = market.0.own_offers(1).unwrap();
    assert_eq!(offers.len(), 2);
    let seen = &offers[0];
    assert_eq!((seen.id, seen.instance, seen.enchant), (whole, sword, 7));
    assert_eq!((seen.price, seen.registered_at), (900, NOW));
    assert_eq!((offers[1].item, offers[1].amount), (ORE, 30));
    // Nobody has it, but everybody may look at it.
    assert!(market.0.item(1, sword).unwrap().is_none());
    let shown = market.0.offered_item(3, sword).unwrap().unwrap();
    assert_eq!((shown.enchant, &shown.state), (7, &state));
    assert_eq!(market.0.lowest_unit_price(kind(ORE)).unwrap(), Some(2));
    assert_eq!(market.0.lowest_unit_price(kind(SWORD)).unwrap(), None);

    // Only its seller takes it back, once, and the fee is gone.
    assert_eq!(
        market.0.withdraw_offer(2, whole).unwrap(),
        Withdrawal::Refused
    );
    assert_eq!(market.0.withdraw_offer(1, whole).unwrap(), Withdrawal::Done);
    assert_eq!(
        market.0.withdraw_offer(1, whole).unwrap(),
        Withdrawal::Refused
    );
    let back = market.0.item(1, sword).unwrap().unwrap();
    assert_eq!((back.enchant, &back.state), (7, &state));
    assert_eq!(market.0.withdraw_offer(1, part).unwrap(), Withdrawal::Done);
    assert_eq!(market.amounts(1), [(ORE, 100), (SWORD, 1)]);
    assert_eq!(market.money(1), 990);
    assert_eq!(market.count("SELECT COUNT(*) FROM inventory_items"), 2);
}

#[test]
fn a_refused_offer_changes_nothing() {
    let mut market = Market::new();
    let before = market.amounts(1);
    for amount in [0, 101, u32::MAX] {
        assert_eq!(market.offer(ORE, amount, 10), OfferOutcome::Missing);
    }
    assert_eq!(market.offer(ORE, 1, 0), OfferOutcome::Missing);
    assert_eq!(market.offer(RUNE, 1, 10), OfferOutcome::Missing);
    // Somebody else's item, or the right instance under another name.
    let ore = market.bag(1)[0].db_id;
    for (seller, item) in [(2, ORE), (1, SWORD)] {
        let offer = NewOffer {
            instance: ore,
            item,
            amount: 1,
            price: 10,
            fee: 0,
        };
        let outcome = market.0.offer_item(seller, &offer, LIMITS).unwrap();
        assert_eq!(outcome, OfferOutcome::Missing);
    }
    market.sql("UPDATE inventory_items SET soulbound=1 WHERE item_id=30");
    assert_eq!(market.offer(SWORD, 1, 10), OfferOutcome::Bound);
    market.sql("UPDATE inventory_items SET soulbound=0");
    market.sql("INSERT INTO item_ends SELECT db_id,1 FROM inventory_items WHERE item_id=30");
    assert_eq!(market.offer(SWORD, 1, 10), OfferOutcome::Timed);
    market.sql("UPDATE characters SET money=4");
    assert_eq!(market.offer(ORE, 1, 10), OfferOutcome::NoMoney);
    assert_eq!(market.amounts(1), before);
    assert_eq!(market.money(1), 4);
    assert_eq!(market.count("SELECT COUNT(*) FROM broker_offers"), 0);

    market.sql("UPDATE characters SET money=1000");
    for _ in 0..3 {
        market.offered(ORE, 1, 10);
    }
    assert_eq!(market.offer(ORE, 1, 10), OfferOutcome::TooMany);
    assert_eq!(market.amounts(1), [(ORE, 97), (SWORD, 1)]);
}

#[test]
fn a_full_bag_keeps_the_offer_running() {
    let mut market = Market::new();
    let id = market.offered(SWORD, 1, 10);
    let mut full = false;
    while !full {
        full = market.0.exchange(1, &[(RUNE, 1)], 0).unwrap().is_none();
    }
    assert_eq!(market.0.withdraw_offer(1, id).unwrap(), Withdrawal::BagFull);
    assert_eq!(market.0.own_offers(1).unwrap().len(), 1);
    // Copies of a stack still join it.
    let ore = market.offered(ORE, 10, 10);
    assert_eq!(market.0.withdraw_offer(1, ore).unwrap(), Withdrawal::Done);
}

#[test]
fn a_deleted_seller_takes_the_running_offers_along() {
    let mut market = Market::new();
    market.offered(SWORD, 1, 10);
    market.offered(ORE, 10, 10);
    assert!(market.0.delete("Alice", 1).unwrap());
    assert_eq!(market.count("SELECT COUNT(*) FROM broker_offers"), 0);
    assert_eq!(market.count("SELECT COUNT(*) FROM inventory_items"), 0);
}

#[test]
fn running_offers_are_found_by_kind_and_through_an_index() {
    let mut market = Market::new();
    let sword = market.offered(SWORD, 1, 10);
    let ore = market.offered(ORE, 40, 90);
    let ids = |market: &Market, items: &[u32]| {
        let found = market.0.running_offers(items).unwrap();
        found.iter().map(|offer| offer.id).collect::<Vec<_>>()
    };
    assert_eq!(ids(&market, &[ORE, RUNE]), [ore]);
    assert_eq!(ids(&market, &[]).len(), 0);
    let mut both = ids(&market, &[ORE, SWORD]);
    both.sort_unstable();
    assert_eq!(both, [sword, ore]);
    let (offer, seller) = market.0.running_offer(ore).unwrap().unwrap();
    assert_eq!(
        (offer.amount, offer.price, seller.as_str()),
        (40, 90, "Alice")
    );
    market.0.withdraw_offer(1, ore).unwrap();
    assert!(market.0.running_offer(ore).unwrap().is_none());

    let plan = market.plan(RUNNING);
    assert!(plan.contains("idx_broker_offers_running"), "{plan}");
    assert!(!plan.contains("SCAN broker_offers"), "{plan}");
    // Past sales are chosen without reading them.
    let plan = market.plan(PAST);
    let covering = "USING COVERING INDEX idx_broker_history_item";
    assert!(plan.contains(covering), "{plan}");
    assert!(!plan.contains("SCAN broker_history"), "{plan}");
}

/// The broker's part of a price in these tests.
fn tenth(price: i64) -> i64 {
    price / 10
}

impl Market {
    fn buy(&mut self, buyer: i32, id: i32) -> Purchase {
        self.0.buy_offer(buyer, id, tenth, 2).unwrap()
    }

    fn plan(&self, sql: &str) -> String {
        let sql = sql.replace("?1", "'[1]'").replace("?2", "5");
        let mut plan = self
            .0
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let steps = plan.query_map([], |row| row.get(3)).unwrap();
        steps.collect::<Result<Vec<String>>>().unwrap().join("; ")
    }

    /// All money there is, with what waits at the broker for a seller.
    fn wealth(&self) -> i64 {
        self.count(
            "SELECT (SELECT SUM(money) FROM characters)
                 +COALESCE((SELECT SUM(price) FROM broker_offers
                            WHERE sold_at IS NOT NULL AND NOT seller_settled),0)",
        )
    }
}

#[test]
fn a_sale_moves_money_and_item_once_and_both_sides_collect() {
    let mut market = Market::new();
    let sword = market.bag(1)[1].db_id;
    market.sql("UPDATE inventory_items SET enchant=7 WHERE item_id=30");
    let id = market.offered(SWORD, 1, 500);
    let wealth = market.wealth();
    assert_eq!(market.buy(1, id), Purchase::Own);
    let bought = market.buy(2, id);
    assert!(matches!(bought, Purchase::Bought { paid: 550, .. }));
    assert_eq!((market.money(1), market.money(2)), (995, 450));
    assert_eq!(market.wealth(), wealth - 50, "only the fee is gone");
    // Nobody else gets it, not even the buyer again, and it cannot be taken back.
    assert_eq!(market.buy(3, id), Purchase::Gone);
    assert_eq!(market.buy(2, id), Purchase::Gone);
    assert_eq!(market.0.withdraw_offer(1, id).unwrap(), Withdrawal::Refused);
    assert!(market.0.own_offers(1).unwrap().is_empty());
    assert_eq!(market.0.waiting_sales(1).unwrap(), (1, 0));
    assert_eq!(market.0.waiting_sales(2).unwrap(), (0, 1));
    let sale = market.0.sold_offers(1).unwrap().remove(0);
    assert_eq!((sale.offer.id, sale.paid, sale.sold_at), (id, 550, NOW));
    assert_eq!(market.0.bought_offers(2).unwrap(), [sale]);
    // The two may still look at it, a stranger may not.
    for (viewer, sees) in [(1, true), (2, true), (3, false)] {
        assert_eq!(
            market.0.offered_item(viewer, sword).unwrap().is_some(),
            sees
        );
    }

    // Each side collects its own part, once.
    assert!(market.0.collect_money(2, &[id]).unwrap().got.is_empty());
    assert!(market.0.collect_items(1, &[id]).unwrap().got.is_empty());
    assert_eq!(market.0.collect_items(2, &[id, id]).unwrap().got.len(), 1);
    assert!(market.0.collect_items(2, &[id]).unwrap().got.is_empty());
    let mine = market.0.item(2, sword).unwrap().unwrap();
    assert_eq!((mine.enchant, mine.soulbound), (7, false));
    assert_eq!(market.0.collect_money(1, &[id, id]).unwrap().got, [500]);
    assert!(market.0.collect_money(1, &[id]).unwrap().got.is_empty());
    assert_eq!(market.money(1), 1_495);
    assert_eq!(market.count("SELECT COUNT(*) FROM broker_offers"), 0);
    assert_eq!(market.wealth(), wealth - 50);
}

#[test]
fn a_purchase_that_cannot_be_changes_nothing() {
    let mut market = Market::new();
    let dear = market.offered(ORE, 10, 910);
    assert_eq!(market.buy(2, dear), Purchase::NoMoney, "1,001 with the fee");
    assert_eq!(market.buy(2, 999), Purchase::Gone);
    let overflow = market.0.buy_offer(2, dear, |_| i64::MAX, 2).unwrap();
    assert_eq!(overflow, Purchase::NoMoney);
    let free = market.0.buy_offer(2, dear, |price| -price, 2).unwrap();
    assert_eq!(free, Purchase::NoMoney);
    assert_eq!(market.money(2), 1_000);
    assert_eq!(market.0.own_offers(1).unwrap().len(), 1);
    // Two purchases may wait; collecting one makes room.
    let cheap: Vec<i32> = (0..2).map(|_| market.offered(ORE, 1, 10)).collect();
    for &id in &cheap {
        assert!(matches!(market.buy(2, id), Purchase::Bought { .. }));
    }
    let third = {
        // Two sales wait for Alice, so she cannot offer more.
        assert_eq!(market.offer(ORE, 1, 10), OfferOutcome::TooManyUnsettled);
        market.0.collect_money(1, &cheap).unwrap();
        market.offered(ORE, 1, 10)
    };
    assert_eq!(market.buy(2, third), Purchase::TooMany);
    market.0.collect_items(2, &cheap[..1]).unwrap();
    assert!(matches!(market.buy(2, third), Purchase::Bought { .. }));
}

#[test]
fn collecting_stops_where_no_room_is_and_loses_nothing() {
    let mut market = Market::new();
    let ore = market.offered(ORE, 10, 100);
    let sword = market.offered(SWORD, 1, 200);
    market.buy(2, sword);
    market.buy(2, ore);
    while market.0.exchange(2, &[(RUNE, 1)], 0).unwrap().is_some() {}
    let collected = market.0.collect_items(2, &[sword, ore]).unwrap();
    assert!(collected.full && collected.got.is_empty());
    assert_eq!(market.0.bought_offers(2).unwrap().len(), 2);
    market.0.exchange(2, &[(RUNE, -1)], 0).unwrap().unwrap();
    let collected = market.0.collect_items(2, &[sword, ore]).unwrap();
    assert!(collected.full);
    assert_eq!(collected.got[0].item, SWORD);

    // A purse at the limit takes the smaller sum that still fits.
    market.sql("UPDATE characters SET money=9223372036854775807-150 WHERE id=1");
    let collected = market.0.collect_money(1, &[ore, sword]).unwrap();
    assert_eq!((collected.got, collected.full), (vec![100], true));
    assert_eq!(market.0.sold_offers(1).unwrap().len(), 1);
}

#[test]
fn a_sale_survives_a_restart_and_the_deletion_of_either_side() {
    let path = std::env::temp_dir().join(format!("tera-broker-{}.db", std::process::id()));
    let forget = || {
        for end in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{end}", path.display()));
        }
    };
    forget();
    let mut market = Market::with(Store::open(&path).unwrap());
    let lots: Vec<i32> = [ORE, SWORD]
        .into_iter()
        .map(|item| market.offered(item, 1, 100))
        .collect();
    for (buyer, &id) in [2, 3].into_iter().zip(&lots) {
        assert!(matches!(market.buy(buyer, id), Purchase::Bought { .. }));
    }
    drop(market);

    let mut market = Market(Store::open(&path).unwrap());
    assert_eq!((market.money(2), market.money(3)), (890, 890));
    // The seller goes: the money is lost, the goods are not.
    assert!(market.0.delete("Alice", 1).unwrap());
    let bought = market.0.bought_offers(2).unwrap().remove(0);
    assert_eq!(bought.seller, "Alice");
    assert_eq!(market.0.collect_items(2, &lots[..1]).unwrap().got.len(), 1);
    // A buyer goes: what waited for it goes along.
    assert!(market.0.delete("Clara", 3).unwrap());
    assert_eq!(market.count("SELECT COUNT(*) FROM broker_offers"), 0);
    assert_eq!(market.amounts(2), [(ORE, 1)]);
    assert_eq!(market.count("SELECT COUNT(*) FROM inventory_items"), 1);
    drop(market);
    forget();
}

#[test]
fn a_deleted_buyer_leaves_the_seller_the_money() {
    let mut market = Market::new();
    let id = market.offered(SWORD, 1, 100);
    market.buy(2, id);
    assert!(market.0.delete("Boris", 2).unwrap());
    assert_eq!(market.0.collect_money(1, &[id]).unwrap().got, [100]);
    assert_eq!(market.count("SELECT COUNT(*) FROM broker_offers"), 0);
    assert_eq!(market.count("SELECT COUNT(*) FROM inventory_items"), 1);
}

#[test]
fn an_old_offer_goes_back_by_mail() {
    let mut market = Market::new();
    let sword = market.bag(1)[1].db_id;
    market.sql("UPDATE inventory_items SET enchant=7 WHERE item_id=30");
    market.offered(SWORD, 1, 100);
    market.0.clock().stop(NOW + 50);
    let ore = market.offered(ORE, 10, 100);
    let sold = market.offered(ORE, 1, 100);
    market.buy(2, sold);
    let letter = |item| ["Broker".into(), "Expired".into(), format!("item {item}")];
    let expire = |market: &mut Market, now| {
        market.0.clock().stop(now);
        let sellers = market.0.expire_offers(100, 5, letter).unwrap();
        Vec::from_iter(sellers)
    };
    assert!(expire(&mut market, NOW + 99).is_empty());
    assert_eq!(expire(&mut market, NOW + 100), [1]);
    assert_eq!(market.0.own_offers(1).unwrap()[0].id, ore);
    let parcel = market.0.list_parcels(1).unwrap().remove(0);
    assert_eq!(
        (parcel.sender.as_str(), parcel.body.as_str()),
        ("Broker", "item 30")
    );
    assert_eq!(parcel.items[0].instance, sword);
    let taken = market.0.claim_parcel(1, parcel.id).unwrap();
    assert!(matches!(taken, TakeParcel::Taken { .. }));
    assert_eq!(market.0.item(1, sword).unwrap().unwrap().enchant, 7);
    assert_eq!(expire(&mut market, NOW + 500), [1]);
    // A sale does not expire.
    assert!(expire(&mut market, NOW + 1_000_000).is_empty());
    assert_eq!(market.0.bought_offers(2).unwrap().len(), 1);
    assert_eq!(market.count("SELECT COUNT(*) FROM broker_offers"), 1);
}

#[test]
fn past_sales_are_kept_for_a_time_and_give_an_average() {
    let mut market = Market::new();
    assert_eq!(market.0.average_unit_price(kind(ORE), 100).unwrap(), None);
    // One copy for 10, and ten for 200.
    for (time, amount, price) in [(0, 1, 10), (60, 10, 200)] {
        market.0.clock().stop(NOW + time);
        let id = market.offered(ORE, amount, price);
        market.buy(2, id);
        market.0.collect_items(2, &[id]).unwrap();
        market.0.collect_money(1, &[id]).unwrap();
    }
    assert_eq!(market.count("SELECT COUNT(*) FROM broker_offers"), 0);
    let average =
        |market: &Market, seconds| market.0.average_unit_price(kind(ORE), seconds).unwrap();
    assert_eq!(average(&market, 100), Some(15));
    assert_eq!(average(&market, 60), Some(20), "only the last sale");
    let enchanted = PricedKind {
        enchant: 1,
        ..kind(ORE)
    };
    assert_eq!(market.0.average_unit_price(enchanted, 100).unwrap(), None);
    let last = market.0.past_sales(&[ORE], 1).unwrap();
    assert_eq!((last.len(), last[0].price), (1, 200));
    let mut sales = market.0.past_sales(&[ORE], 10).unwrap();
    sales.sort_by_key(|sale| sale.id);
    assert_eq!(
        (sales[1].price, sales[1].amount, sales[1].at),
        (200, 10, NOW + 60)
    );
    // The name stays when the seller goes.
    assert!(market.0.delete("Alice", 1).unwrap());
    let (_, seller) = market.0.past_sale(sales[0].id).unwrap().unwrap();
    assert_eq!(seller, "Alice");
    market.0.clock().stop(NOW + 130);
    market.0.forget_sales(100, 10).unwrap();
    assert!(market.0.past_sale(sales[0].id).unwrap().is_none());
    assert!(market.0.past_sale(sales[1].id).unwrap().is_some());
}

#[test]
fn a_seller_gets_an_item_back_as_it_was_and_only_a_buyer_binds_it() {
    let mut market = Market::new();
    // The sword and the ore are older than the rule that binds them, and than their lifetime.
    market.0.bind_on_pickup(|item| item != RUNE).unwrap();
    market.0.limit_lifetimes(|_| Some(100)).unwrap();
    let state = |market: &Market, owner: i32| {
        let bag = market.bag(owner);
        let state = |item: &Item| (item.template, item.amount, item.soulbound, item.ends_at);
        bag.iter().map(state).collect::<Vec<_>>()
    };
    let before = state(&market, 1);
    assert_eq!(before, [(ORE, 100, false, None), (SWORD, 1, false, None)]);

    let lots = [(SWORD, 1), (ORE, 40)].map(|(item, amount)| market.offered(item, amount, 100));
    for id in lots {
        assert_eq!(market.0.withdraw_offer(1, id).unwrap(), Withdrawal::Done);
    }
    let sorted = |market: &Market| {
        let mut items = state(market, 1);
        items.sort_unstable();
        items
    };
    assert_eq!(sorted(&market), before);

    // The same by mail, when the offer ends.
    for (item, amount) in [(SWORD, 1), (ORE, 40)] {
        market.offered(item, amount, 100);
    }
    market.0.clock().stop(NOW + 1_000);
    let letter = |_| ["", "", ""].map(str::to_owned);
    market.0.expire_offers(100, 5, letter).unwrap();
    for parcel in market.0.list_parcels(1).unwrap() {
        let taken = market.0.claim_parcel(1, parcel.id).unwrap();
        assert!(matches!(taken, TakeParcel::Taken { .. }));
    }
    assert_eq!(sorted(&market), before);
    // It is no mail that the seller sent.
    let sent = market.0.mail_page(1, crate::Mailbox::Sent, 0, false);
    assert_eq!(sent.unwrap().total, 0);

    for (item, amount) in [(SWORD, 1), (ORE, 40)] {
        let id = market.offered(item, amount, 100);
        market.buy(2, id);
        assert_eq!(market.0.collect_items(2, &[id]).unwrap().got.len(), 1);
    }
    // Its time does not start for the buyer either: it had an owner before.
    let bought = [(SWORD, 1, true, None), (ORE, 40, true, None)];
    assert_eq!(state(&market, 2), bought);
}

#[test]
fn unidentified_gear_has_prices_of_its_own_until_it_is_identified() {
    let mut market = Market::new();
    market.0.exchange(1, &[(SWORD, 1)], 0).unwrap().unwrap();
    let grade = "INSERT INTO item_traits(instance,unidentified)
                 SELECT MAX(db_id),2 FROM inventory_items";
    market.sql(grade);
    let swords: Vec<i64> = market.bag(1)[1..].iter().map(|item| item.db_id).collect();
    market.sql(&format!(
        "INSERT INTO item_options VALUES ({0},0,0,7),({0},0,1,8),({0},1,0,9),({1},0,0,7)",
        swords[0], swords[1]
    ));
    for (instance, price) in swords.iter().zip([500, 300]) {
        let offer = NewOffer {
            instance: *instance,
            item: SWORD,
            amount: 1,
            price,
            fee: 0,
        };
        market.0.offer_item(1, &offer, LIMITS).unwrap();
    }
    let hidden = PricedKind {
        unidentified: true,
        ..kind(SWORD)
    };
    let lowest = |market: &Market, kind| market.0.lowest_unit_price(kind).unwrap();
    assert_eq!(lowest(&market, kind(SWORD)), Some(500));
    assert_eq!(lowest(&market, hidden), Some(300));
    let grades = |market: &Market| {
        let own = market.0.own_offers(1).unwrap();
        own.iter()
            .map(|offer| offer.unidentified)
            .collect::<Vec<_>>()
    };
    assert_eq!(grades(&market), [0, 2]);
    // Only the set that works counts, and nobody knows the lines of the other sword.
    let lines = |market: &Market| market.0.option_lines(&swords).unwrap();
    assert_eq!(lines(&market), HashMap::from([(swords[0], vec![7, 8])]));
    market.sql(
        "INSERT INTO item_traits(instance,active_set) SELECT MIN(instance),1 FROM item_options",
    );
    assert_eq!(lines(&market)[&swords[0]], [9]);

    // A sale keeps what the item was.
    let hidden_offer = market.0.own_offers(1).unwrap()[1].id;
    assert!(matches!(
        market.buy(2, hidden_offer),
        Purchase::Bought { .. }
    ));
    assert_eq!(market.0.average_unit_price(hidden, 100).unwrap(), Some(300));
    assert_eq!(market.0.average_unit_price(kind(SWORD), 100).unwrap(), None);
    // The server may identify all gear when it starts, also what lies here.
    market
        .0
        .identify_items(None, |_| Ok(Some(NewOptions::Drawn([vec![1], vec![2]]))))
        .unwrap();
    assert_eq!(market.0.bought_offers(2).unwrap()[0].offer.unidentified, 0);
    let past = market.0.past_sales(&[SWORD], 5).unwrap();
    assert_eq!(past[0].unidentified, 2);
}

#[test]
fn an_offer_is_seen_as_identified_once_it_is() {
    let mut market = Market::new();
    market.sql("INSERT INTO item_traits(instance,unidentified) SELECT db_id,3 FROM inventory_items WHERE item_id=30");
    let id = market.offered(SWORD, 1, 100);
    let grade = |market: &Market| {
        let found = market.0.running_offers(&[SWORD]).unwrap();
        let (offer, _) = market.0.running_offer(id).unwrap().unwrap();
        assert_eq!(offer.unidentified, found[0].unidentified);
        found[0].unidentified
    };
    assert_eq!(grade(&market), 3);
    market
        .0
        .identify_items(None, |_| Ok(Some(NewOptions::Drawn([vec![1], vec![2]]))))
        .unwrap();
    assert_eq!(grade(&market), 0);
    assert_eq!(market.0.lowest_unit_price(kind(SWORD)).unwrap(), Some(100));
}
