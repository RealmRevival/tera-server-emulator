// SPDX-License-Identifier: AGPL-3.0-only
//! Offers of the trade broker. An offered item keeps its inventory row, with all that is on it: it
//! waits in [`Container::Broker`] without an owner until the offer ends, and is handed over in the
//! transaction that ends it.

use crate::{
    Store,
    inventory::{
        Container,
        changes::{Arrival, change_balance, put_in_bag, remove_from_container, take_out},
        lifetimes::ENDS_AT,
    },
    parcels::{NewParcel, mail_items},
};
use std::collections::{BTreeSet, HashMap};

use rusqlite::{
    OptionalExtension, Result, Row, Savepoint, Transaction, TransactionBehavior, params,
};

/// Where the items of all offers are.
const WAREHOUSE: (i32, Container) = (0, Container::Broker);

/// What a character wants to sell.
#[derive(Clone, Copy, Debug)]
pub struct NewOffer {
    pub instance: i64,
    pub item: u32,
    pub amount: u32,
    /// For all of it.
    pub price: i64,
    /// What registering costs. It is never given back.
    pub fee: i64,
}

#[derive(Clone, Copy)]
pub struct OfferLimits {
    /// Offers of one character that run.
    pub running: u32,
    /// Sold ones whose money it has not collected.
    pub unsettled: u32,
}

/// What became of a new offer. Everything but [`OfferOutcome::Offered`] changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfferOutcome {
    Offered(i32),
    TooMany,
    TooManyUnsettled,
    /// The bags do not hold that much of it in one stack.
    Missing,
    Bound,
    /// The item ends some day, which must not happen while it is on offer.
    Timed,
    NoMoney,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Withdrawal {
    Done,
    BagFull,
    /// No running offer of this character.
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub id: i32,
    pub seller: i32,
    pub instance: i64,
    pub item: u32,
    pub amount: u32,
    pub enchant: u32,
    pub masterwork: bool,
    /// The grade of an item that is unidentified now; 0 for all others.
    pub unidentified: u32,
    /// For all of it.
    pub price: i64,
    /// Unix seconds.
    pub registered_at: i64,
}

/// What became of a purchase. Everything but [`Purchase::Bought`] changed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purchase {
    Bought {
        offer: Offer,
        paid: i64,
    },
    /// It is sold, was taken back, or never was.
    Gone,
    Own,
    /// Too many purchases of the buyer wait to be collected.
    TooMany,
    NoMoney,
}

/// A sold offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sale {
    pub offer: Offer,
    /// The name of the seller.
    pub seller: String,
    /// With the broker's part.
    pub paid: i64,
    /// Unix seconds.
    pub sold_at: i64,
}

/// What a character collected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collected<T> {
    pub got: Vec<T>,
    /// The next one had no room; it waits on, like those after it.
    pub full: bool,
}

/// What a search looks at.
#[derive(Clone, Copy, Debug)]
pub struct Listing {
    pub id: i32,
    pub seller: i32,
    pub instance: i64,
    pub item: u32,
    pub amount: u32,
    pub enchant: u32,
    pub masterwork: bool,
    /// The grade of an unidentified item, now or when it was sold; 0 for all others.
    pub unidentified: u32,
    pub price: i64,
    /// When the offer was made, or sold, in Unix seconds.
    pub at: i64,
}

/// A kind of item whose prices compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PricedKind {
    pub item: u32,
    pub enchant: u32,
    pub masterwork: bool,
    pub unidentified: bool,
}

/// The unidentified grade of an offered item. It is read where the item is, since all gear can be
/// identified at once while it is on offer ([`Store::identify_items`]).
macro_rules! grade {
    () => {
        "COALESCE((SELECT unidentified FROM item_traits
                   WHERE item_traits.instance=broker_offers.instance),0)"
    };
}

/// Reads the columns of [`RUNNING`] and [`PAST`].
fn read_listing(row: &Row<'_>) -> Result<Listing> {
    Ok(Listing {
        id: row.get(0)?,
        seller: row.get(1)?,
        instance: row.get(2)?,
        item: row.get(3)?,
        amount: row.get(4)?,
        enchant: row.get(5)?,
        masterwork: row.get(6)?,
        unidentified: row.get(7)?,
        price: row.get(8)?,
        at: row.get(9)?,
    })
}

/// The name of the seller now, or when a deleted one made the offer.
const SELLER: &str = "COALESCE((SELECT name FROM characters WHERE id=seller),seller_name)";
const RUNNING: &str = concat!(
    "SELECT id,seller,instance,item_id,amount,enchant,masterwork,",
    grade!(),
    ",price,registered_at FROM broker_offers
     WHERE sold_at IS NULL AND item_id IN (SELECT value FROM json_each(?1))"
);
/// The last ones are found in the index alone, before any sale is read.
const PAST: &str =
    "SELECT id,seller,instance,item_id,amount,enchant,masterwork,unidentified,price,sold_at
     FROM broker_history WHERE id IN (
         SELECT id FROM broker_history WHERE item_id IN (SELECT value FROM json_each(?1))
         ORDER BY sold_at DESC,id DESC LIMIT ?2)";
const OFFER: &str = concat!(
    "id,seller,instance,item_id,amount,enchant,masterwork,",
    grade!(),
    ",price,registered_at"
);
/// The lines of the option set that works, of the identified ones among some items.
const LINES: &str = "SELECT value,passivity FROM json_each(?1)
     LEFT JOIN item_traits ON item_traits.instance=value
     CROSS JOIN item_options ON item_options.instance=value AND set_index=COALESCE(active_set,0)
     WHERE COALESCE(unidentified,0)=0 ORDER BY value,line";

fn read_offer(row: &Row<'_>) -> Result<Offer> {
    Ok(Offer {
        id: row.get(0)?,
        seller: row.get(1)?,
        instance: row.get(2)?,
        item: row.get(3)?,
        amount: row.get(4)?,
        enchant: row.get(5)?,
        masterwork: row.get(6)?,
        unidentified: row.get(7)?,
        price: row.get(8)?,
        registered_at: row.get(9)?,
    })
}

/// Numbers as `json_each` takes them.
fn json<T: ToString>(numbers: &[T]) -> String {
    let numbers: Vec<String> = numbers.iter().map(T::to_string).collect();
    format!("[{}]", numbers.join(","))
}

impl Store {
    /// Takes an item, or a part of a stack, out of the bags of `seller` and offers it. The fee
    /// goes in the same transaction.
    pub fn offer_item(
        &mut self,
        seller: i32,
        offer: &NewOffer,
        limits: OfferLimits,
    ) -> Result<OfferOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (running, unsettled): (u32, u32) = tx.query_row(
            "SELECT COALESCE(SUM(sold_at IS NULL),0),
                    COALESCE(SUM(sold_at IS NOT NULL AND NOT seller_settled),0)
             FROM broker_offers WHERE seller=?1",
            [seller],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if running >= limits.running {
            return Ok(OfferOutcome::TooMany);
        }
        if unsettled >= limits.unsettled {
            return Ok(OfferOutcome::TooManyUnsettled);
        }
        let found: Option<(Container, u32, bool, bool)> = tx
            .query_row(
                &format!(
                    "SELECT container,amount,soulbound,{ENDS_AT} IS NOT NULL FROM inventory_items
                     WHERE db_id=?1 AND character_id=?2 AND item_id=?3 AND container IN (0,101)"
                ),
                params![offer.instance, seller, offer.item],
                |row| {
                    let bag = match row.get(0)? {
                        0_u32 => Container::Inventory,
                        _ => Container::Pocket,
                    };
                    Ok((bag, row.get(1)?, row.get(2)?, row.get(3)?))
                },
            )
            .optional()?;
        let Some((bag, held, bound, timed)) = found else {
            return Ok(OfferOutcome::Missing);
        };
        if bound {
            return Ok(OfferOutcome::Bound);
        }
        if timed {
            return Ok(OfferOutcome::Timed);
        }
        if !(1..=held).contains(&offer.amount) || offer.price <= 0 || offer.fee < 0 {
            return Ok(OfferOutcome::Missing);
        }
        if change_balance(&tx, seller, -offer.fee)?.is_none() {
            return Ok(OfferOutcome::NoMoney);
        }
        let instance = if offer.amount == held {
            take_out(&tx, offer.instance, Container::Broker)?;
            offer.instance
        } else {
            // Only copies without a state of their own share a row.
            if !remove_from_container(&tx, seller, bag, offer.instance, held, offer.amount)? {
                return Ok(OfferOutcome::Missing);
            }
            tx.execute(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                 VALUES (0,?1,?2,0,?3)",
                params![offer.item, Container::Broker as u32, offer.amount],
            )?;
            tx.last_insert_rowid()
        };
        tx.execute(
            "INSERT INTO broker_offers
             (seller,seller_name,instance,item_id,amount,enchant,masterwork,price,registered_at)
             SELECT ?1,(SELECT name FROM characters WHERE id=?1),db_id,item_id,amount,enchant,
                    COALESCE((SELECT masterwork IS NOT NULL FROM item_traits
                              WHERE item_traits.instance=db_id),0),
                    ?3,server_time()
             FROM inventory_items WHERE db_id=?2",
            params![seller, instance, offer.price],
        )?;
        let id = tx.last_insert_rowid() as i32;
        tx.commit()?;
        Ok(OfferOutcome::Offered(id))
    }

    /// The running offers of `seller`, the oldest first.
    pub fn own_offers(&self, seller: i32) -> Result<Vec<Offer>> {
        self.connection
            .prepare_cached(&format!(
                "SELECT {OFFER} FROM broker_offers WHERE seller=?1 AND sold_at IS NULL ORDER BY id"
            ))?
            .query_map([seller], read_offer)?
            .collect()
    }

    /// The running offers of these kinds of items, in no order.
    pub fn running_offers(&self, items: &[u32]) -> Result<Vec<Listing>> {
        self.connection
            .prepare_cached(RUNNING)?
            .query_map([json(items)], read_listing)?
            .collect()
    }

    /// A running offer and the name of its seller.
    pub fn running_offer(&self, id: i32) -> Result<Option<(Offer, String)>> {
        self.connection
            .prepare_cached(&format!(
                "SELECT {OFFER},{SELLER} FROM broker_offers WHERE id=?1 AND sold_at IS NULL"
            ))?
            .query_row([id], |row| Ok((read_offer(row)?, row.get(10)?)))
            .optional()
    }

    /// The lines of the option set that works on each of these items. Items without any and
    /// unidentified ones, whose lines nobody knows, are left out.
    pub fn option_lines(&self, instances: &[i64]) -> Result<HashMap<i64, Vec<i32>>> {
        let mut query = self.connection.prepare_cached(LINES)?;
        let mut rows = query.query([json(instances)])?;
        let mut lines: HashMap<i64, Vec<i32>> = HashMap::new();
        while let Some(row) = rows.next()? {
            lines.entry(row.get(0)?).or_default().push(row.get(1)?);
        }
        Ok(lines)
    }

    /// Sells a running offer to `buyer`, who pays the price and `fee` of it. The item waits here
    /// until the buyer collects it, and the money until the seller does.
    pub fn buy_offer(
        &mut self,
        buyer: i32,
        id: i32,
        fee: impl Fn(i64) -> i64,
        most_waiting: u32,
    ) -> Result<Purchase> {
        self.sell_offer(buyer, id, None, fee, most_waiting)
    }

    /// The same for the price that seller and buyer have agreed on.
    pub fn buy_offer_for(
        &mut self,
        buyer: i32,
        id: i32,
        price: i64,
        fee: impl Fn(i64) -> i64,
        most_waiting: u32,
    ) -> Result<Purchase> {
        if price <= 0 {
            return Ok(Purchase::Gone);
        }
        self.sell_offer(buyer, id, Some(price), fee, most_waiting)
    }

    fn sell_offer(
        &mut self,
        buyer: i32,
        id: i32,
        agreed: Option<i64>,
        fee: impl Fn(i64) -> i64,
        most_waiting: u32,
    ) -> Result<Purchase> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let offer = tx
            .query_row(
                &format!("SELECT {OFFER} FROM broker_offers WHERE id=?1 AND sold_at IS NULL"),
                [id],
                read_offer,
            )
            .optional()?;
        let Some(mut offer) = offer else {
            return Ok(Purchase::Gone);
        };
        offer.price = agreed.unwrap_or(offer.price);
        if offer.seller == buyer {
            return Ok(Purchase::Own);
        }
        let waiting: u32 = tx.query_row(
            "SELECT COUNT(*) FROM broker_offers WHERE buyer=?1 AND NOT buyer_settled",
            [buyer],
            |row| row.get(0),
        )?;
        if waiting >= most_waiting {
            return Ok(Purchase::TooMany);
        }
        let paid = offer.price.checked_add(fee(offer.price));
        let Some(paid) = paid.filter(|&paid| paid >= offer.price) else {
            return Ok(Purchase::NoMoney);
        };
        if change_balance(&tx, buyer, -paid)?.is_none() {
            return Ok(Purchase::NoMoney);
        }
        tx.execute(
            "UPDATE broker_offers SET buyer=?2,paid=?3,price=?4,sold_at=server_time() WHERE id=?1",
            params![id, buyer, paid, offer.price],
        )?;
        tx.execute(
            concat!(
                "INSERT INTO broker_history(id,seller,instance,item_id,amount,enchant,masterwork,
                     unidentified,price,seller_name,sold_at)
                 SELECT id,seller,instance,item_id,amount,enchant,masterwork,",
                grade!(),
                ",price,seller_name,sold_at FROM broker_offers WHERE id=?1"
            ),
            [id],
        )?;
        tx.commit()?;
        Ok(Purchase::Bought { offer, paid })
    }

    /// What `seller` sold and has no money for yet, the oldest sale first.
    pub fn sold_offers(&self, seller: i32) -> Result<Vec<Sale>> {
        self.sales(
            "seller=?1 AND sold_at IS NOT NULL AND NOT seller_settled",
            seller,
        )
    }

    /// What `buyer` bought and has not collected yet, the oldest purchase first.
    pub fn bought_offers(&self, buyer: i32) -> Result<Vec<Sale>> {
        self.sales("buyer=?1 AND NOT buyer_settled", buyer)
    }

    fn sales(&self, which: &str, owner: i32) -> Result<Vec<Sale>> {
        self.connection
            .prepare_cached(&format!(
                "SELECT {OFFER},{SELLER},paid,sold_at FROM broker_offers
                 WHERE {which} ORDER BY sold_at,id"
            ))?
            .query_map([owner], |row| {
                Ok(Sale {
                    offer: read_offer(row)?,
                    seller: row.get(10)?,
                    paid: row.get(11)?,
                    sold_at: row.get(12)?,
                })
            })?
            .collect()
    }

    /// How many sales and purchases wait for `owner`.
    pub fn waiting_sales(&self, owner: i32) -> Result<(i32, i32)> {
        self.connection.query_row(
            "SELECT (SELECT COUNT(*) FROM broker_offers
                     WHERE seller=?1 AND sold_at IS NOT NULL AND NOT seller_settled),
                    (SELECT COUNT(*) FROM broker_offers WHERE buyer=?1 AND NOT buyer_settled)",
            [owner],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    }

    /// Pays `seller` for sold offers, one after the other, up to the first whose money the purse
    /// does not hold. Offers that are not waiting for this seller are passed over.
    pub fn collect_money(&mut self, seller: i32, ids: &[i32]) -> Result<Collected<i64>> {
        self.collect(
            ids,
            "UPDATE broker_offers SET seller_settled=1
             WHERE id=?1 AND seller=?2 AND sold_at IS NOT NULL AND NOT seller_settled",
            seller,
            |step, offer| Ok(change_balance(step, seller, offer.price)?.map(|_| offer.price)),
        )
    }

    /// Puts bought items into the bag of `buyer`, one after the other, up to the first that has
    /// no room. Offers that are not waiting for this buyer are passed over.
    pub fn collect_items(&mut self, buyer: i32, ids: &[i32]) -> Result<Collected<Offer>> {
        self.collect(
            ids,
            "UPDATE broker_offers SET buyer_settled=1
             WHERE id=?1 AND buyer=?2 AND NOT buyer_settled",
            buyer,
            |step, offer| {
                let put = put_in_bag(step, buyer, offer.instance, WAREHOUSE, Arrival::Passed)?;
                Ok((put == Some(true)).then(|| offer.clone()))
            },
        )
    }

    /// Settles offers for one side. Each is settled as a whole or not at all, and all of them are
    /// one commit. An offer that both sides have settled is forgotten.
    fn collect<T>(
        &mut self,
        ids: &[i32],
        settle: &str,
        owner: i32,
        hand_over: impl Fn(&Savepoint<'_>, &Offer) -> Result<Option<T>>,
    ) -> Result<Collected<T>> {
        let mut tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut collected = Collected {
            got: Vec::new(),
            full: false,
        };
        for &id in ids {
            // Rolls back unless it is committed.
            let step = tx.savepoint()?;
            let offer = step
                .query_row(
                    &format!("{settle} RETURNING {OFFER}"),
                    [id, owner],
                    read_offer,
                )
                .optional()?;
            let Some(offer) = offer else {
                continue;
            };
            let Some(got) = hand_over(&step, &offer)? else {
                collected.full = true;
                break;
            };
            step.execute(
                "DELETE FROM broker_offers WHERE id=?1 AND seller_settled AND buyer_settled",
                [id],
            )?;
            step.commit()?;
            collected.got.push(got);
        }
        tx.commit()?;
        Ok(collected)
    }

    /// Ends offers that have run for `seconds`, the oldest first and at most `most` at once. Each
    /// item goes back to its seller by mail, whose sender, title and text `letter` writes for the
    /// kind of the item. Returns the sellers.
    pub fn expire_offers(
        &mut self,
        seconds: i64,
        most: u32,
        letter: impl Fn(u32) -> [String; 3],
    ) -> Result<BTreeSet<i32>> {
        let old: Vec<Offer> = self
            .connection
            .prepare_cached(&format!(
                "SELECT {OFFER} FROM broker_offers
                 WHERE sold_at IS NULL AND registered_at<=server_time()-?1
                 ORDER BY registered_at LIMIT ?2"
            ))?
            .query_map(params![seconds, most], read_offer)?
            .collect::<Result<_>>()?;
        let mut sellers = BTreeSet::new();
        if old.is_empty() {
            return Ok(sellers);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for offer in old {
            tx.execute("DELETE FROM broker_offers WHERE id=?1", [offer.id])?;
            let [sender, title, body] = letter(offer.item);
            let letter = NewParcel {
                sender: &sender,
                title: &title,
                body: &body,
                money: 0,
                item_id: 0,
                item_amount: 0,
            };
            mail_items(&tx, offer.seller, &[offer.instance], &letter, offer.seller)?;
            sellers.insert(offer.seller);
        }
        tx.commit()?;
        Ok(sellers)
    }

    /// Forgets sales that are `seconds` old, at most `most` at once.
    pub fn forget_sales(&self, seconds: i64, most: u32) -> Result<()> {
        self.connection
            .prepare_cached(
                "DELETE FROM broker_history WHERE id IN (
                     SELECT id FROM broker_history WHERE sold_at<=server_time()-?1
                     ORDER BY sold_at LIMIT ?2)",
            )?
            .execute(params![seconds, most])?;
        Ok(())
    }

    /// The last sales of these kinds of items, at most `most` and in no order.
    pub fn past_sales(&self, items: &[u32], most: u32) -> Result<Vec<Listing>> {
        self.connection
            .prepare_cached(PAST)?
            .query_map(params![json(items), most], read_listing)?
            .collect()
    }

    /// A past sale and the name of its seller.
    pub fn past_sale(&self, id: i32) -> Result<Option<(Listing, String)>> {
        self.connection
            .prepare_cached(&format!(
                "SELECT id,seller,instance,item_id,amount,enchant,masterwork,unidentified,price,
                        sold_at,{SELLER} FROM broker_history WHERE id=?1"
            ))?
            .query_row([id], |row| Ok((read_listing(row)?, row.get(10)?)))
            .optional()
    }

    /// What one copy of the same kind sold for on average in the last `seconds`.
    pub fn average_unit_price(&self, kind: PricedKind, seconds: i64) -> Result<Option<i64>> {
        let PricedKind {
            item,
            enchant,
            masterwork,
            unidentified,
        } = kind;
        self.connection
            .prepare_cached(
                "SELECT CAST(AVG(1.0*price/amount) AS INTEGER) FROM broker_history
                 WHERE item_id=?1 AND enchant=?2 AND masterwork=?3 AND (unidentified<>0)=?4
                   AND sold_at>server_time()-?5",
            )?
            .query_row(
                params![item, enchant, masterwork, unidentified, seconds],
                |row| row.get(0),
            )
    }

    /// Ends a running offer of `seller`: the item goes back into its bag.
    pub fn withdraw_offer(&mut self, seller: i32, id: i32) -> Result<Withdrawal> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let instance: Option<i64> = tx
            .query_row(
                "DELETE FROM broker_offers WHERE id=?1 AND seller=?2 AND sold_at IS NULL
                 RETURNING instance",
                [id, seller],
                |row| row.get(0),
            )
            .optional()?;
        let Some(instance) = instance else {
            return Ok(Withdrawal::Refused);
        };
        match put_in_bag(&tx, seller, instance, WAREHOUSE, Arrival::Back)? {
            Some(true) => {}
            Some(false) => return Ok(Withdrawal::BagFull),
            None => return Ok(Withdrawal::Refused),
        }
        tx.commit()?;
        Ok(Withdrawal::Done)
    }

    /// The lowest price of one copy among the running offers of the same kind.
    pub fn lowest_unit_price(&self, kind: PricedKind) -> Result<Option<i64>> {
        self.connection
            .prepare_cached(concat!(
                "SELECT MIN(price/amount) FROM broker_offers
                 WHERE item_id=?1 AND sold_at IS NULL AND enchant=?2 AND masterwork=?3 AND (",
                grade!(),
                "<>0)=?4"
            ))?
            .query_row(
                params![kind.item, kind.enchant, kind.masterwork, kind.unidentified],
                |row| row.get(0),
            )
    }

    /// The item of an offer, when `viewer` may see it: anybody while the offer runs, afterwards
    /// the two who traded it.
    pub fn offered_item(&self, viewer: i32, instance: i64) -> Result<Option<crate::Item>> {
        let visible: bool = self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM broker_offers WHERE instance=?1
                 AND (sold_at IS NULL OR seller=?2 OR buyer=?2))",
            params![instance, viewer],
            |row| row.get(0),
        )?;
        if !visible {
            return Ok(None);
        }
        let item = self.item(WAREHOUSE.0, instance)?;
        Ok(item.filter(|item| item.position.container == Container::Broker))
    }
}

/// Takes a deleted character out of the broker. Its running offers and what it bought go with it,
/// and so does the money that waits for it. What others bought from it stays.
pub(crate) fn forget_character(tx: &Transaction<'_>, character: i32) -> Result<()> {
    tx.execute(
        "DELETE FROM inventory_items WHERE db_id IN (
             SELECT instance FROM broker_offers
             WHERE (seller=?1 AND sold_at IS NULL) OR (buyer=?1 AND NOT buyer_settled))",
        [character],
    )?;
    tx.execute(
        "UPDATE broker_offers SET seller_settled=seller_settled OR seller=?1,
                buyer_settled=buyer_settled OR buyer=?1
         WHERE (seller=?1 OR buyer=?1) AND sold_at IS NOT NULL",
        [character],
    )?;
    tx.execute(
        "DELETE FROM broker_offers WHERE (seller=?1 OR buyer=?1)
             AND (sold_at IS NULL OR (seller_settled AND buyer_settled))",
        [character],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
