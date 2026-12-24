// SPDX-License-Identifier: AGPL-3.0-only
//! The exchange that ends a trade between two players: one transaction over both characters.

use rusqlite::{OptionalExtension, Result, Row, Transaction, TransactionBehavior, params};

use super::{
    Container, ItemCondition, ItemState,
    changes::{change_balance, free_slot, move_copies, remove_from_container},
    lifetimes::{end_of, set_end},
    state::{self, STATEFUL},
};
use crate::Store;

/// Container of a row that has left one bag and not reached the other. It never outlives the
/// transaction.
const IN_TRANSIT: i32 = -1;

/// An offered stack, as its owner saw it when offering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TradeItem {
    pub db_id: i64,
    pub template: u32,
    pub amount: u32,
    /// Enchant level, failure bonus and damage.
    pub condition: ItemCondition,
    /// Crystals, options and flags.
    pub state: ItemState,
    /// Copies may join a stack; gear keeps its own row.
    pub stackable: bool,
}

/// What one side gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TradeOffer {
    pub owner: i32,
    pub money: i64,
    pub items: Vec<TradeItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TradeOutcome {
    Done,
    /// This character has no room for what the other side gives.
    BagFull(i32),
    /// An offered item left the bag, shrank, was bound, enchanted or damaged since.
    ItemChanged,
    /// A purse holds less than it offers, or cannot hold what it would receive.
    MoneyChanged,
}

/// How an offered stack travels.
enum Parcel {
    /// Counted copies without an identity.
    Copies,
    /// The row itself.
    Row,
    /// Part of a row that must not join a stack, and when it ends.
    Split(Option<i64>),
}

impl Store {
    /// Swaps both offers, or changes nothing. Every offered item is checked again: it must
    /// still be the owner's, in the bag, unbound and in the offered state. What a side gives
    /// frees its slots before it receives.
    pub fn settle_trade(&mut self, offers: &[TradeOffer; 2]) -> Result<TradeOutcome> {
        let [first, second] = offers;
        if first.owner == second.owner {
            return Ok(TradeOutcome::ItemChanged);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for offer in offers {
            if offer.money < 0 || change_balance(&tx, offer.owner, -offer.money)?.is_none() {
                return Ok(TradeOutcome::MoneyChanged);
            }
        }
        let mut taken = Vec::with_capacity(first.items.len() + second.items.len());
        for (offer, recipient) in [(first, second.owner), (second, first.owner)] {
            if change_balance(&tx, recipient, offer.money)?.is_none() {
                return Ok(TradeOutcome::MoneyChanged);
            }
            for item in &offer.items {
                let Some(parcel) = take(&tx, offer.owner, item)? else {
                    return Ok(TradeOutcome::ItemChanged);
                };
                taken.push((recipient, item, parcel));
            }
        }
        for (recipient, item, parcel) in taken {
            if !give(&tx, recipient, item, &parcel)? {
                return Ok(TradeOutcome::BagFull(recipient));
            }
        }
        note(&tx, offers)?;
        tx.commit()?;
        Ok(TradeOutcome::Done)
    }

    /// A page of the trades in which `owner` took part, the newest first, and how many pages
    /// there are, at least one. Pages count from 1.
    pub fn trade_log(&self, owner: i32, page: i32, rows: i32) -> Result<(Vec<PastTrade>, i32)> {
        let count: i32 = self
            .connection
            .prepare_cached("SELECT COUNT(*) FROM trades WHERE requester=?1 OR recipient=?1")?
            .query_row([owner], |row| row.get(0))?;
        let pages = (count - 1).max(0) / rows + 1;
        let first = (page.clamp(1, pages) - 1) * rows;
        let trades = self
            .connection
            .prepare_cached(&format!(
                "SELECT {PAST} FROM trades WHERE requester=?1 OR recipient=?1
                 ORDER BY id DESC LIMIT ?2 OFFSET ?3"
            ))?
            .query_map([owner, rows, first], read_past)?
            .collect::<Result<_>>()?;
        Ok((trades, pages))
    }

    /// One of the trades in which `owner` took part, and what changed hands.
    pub fn past_trade(&self, owner: i32, id: i32) -> Result<Option<(PastTrade, Vec<PastItem>)>> {
        let trade = self
            .connection
            .prepare_cached(&format!(
                "SELECT {PAST} FROM trades WHERE id=?2 AND (requester=?1 OR recipient=?1)"
            ))?
            .query_row([owner, id], read_past)
            .optional()?;
        let Some(trade) = trade else {
            return Ok(None);
        };
        let items = self
            .connection
            .prepare_cached(
                "SELECT from_requester,item_id,instance,amount,enchant,masterwork,unidentified
                 FROM trade_items WHERE trade=?1 ORDER BY place",
            )?
            .query_map([id], |row| {
                Ok(PastItem {
                    from_requester: row.get(0)?,
                    template: row.get(1)?,
                    instance: row.get(2)?,
                    amount: row.get(3)?,
                    enchant: row.get(4)?,
                    masterwork: row.get(5)?,
                    unidentified: row.get(6)?,
                })
            })?
            .collect::<Result<_>>()?;
        Ok(Some((trade, items)))
    }
}

/// How long a trade can be looked at (emulator choice), in seconds.
const KEPT: i64 = 90 * 86_400;
const PAST: &str = "id,requester_name,recipient_name,requester_money,recipient_money,traded_at";

/// A trade of the past.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastTrade {
    pub id: i32,
    /// Who asked for it, and who agreed.
    pub names: [String; 2],
    /// What each of them gave.
    pub money: [i64; 2],
    /// Unix seconds.
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastItem {
    pub from_requester: bool,
    pub template: u32,
    pub instance: i64,
    pub amount: u32,
    pub enchant: u32,
    pub masterwork: bool,
    pub unidentified: u32,
}

fn read_past(row: &Row<'_>) -> Result<PastTrade> {
    Ok(PastTrade {
        id: row.get(0)?,
        names: [row.get(1)?, row.get(2)?],
        money: [row.get(3)?, row.get(4)?],
        at: row.get(5)?,
    })
}

/// Writes a trade down and forgets the oldest.
fn note(tx: &Transaction<'_>, offers: &[TradeOffer; 2]) -> Result<()> {
    tx.prepare_cached("DELETE FROM trades WHERE traded_at<server_time()-?1")?
        .execute([KEPT])?;
    let [requester, recipient] = offers;
    tx.execute(
        "INSERT INTO trades(requester,requester_name,recipient,recipient_name,requester_money,
                            recipient_money,traded_at)
         VALUES (?1,(SELECT name FROM characters WHERE id=?1),
                 ?2,(SELECT name FROM characters WHERE id=?2),?3,?4,server_time())",
        params![
            requester.owner,
            recipient.owner,
            requester.money,
            recipient.money
        ],
    )?;
    let id = tx.last_insert_rowid();
    let given = offers.iter().zip([true, false]);
    let given = given.flat_map(|(offer, first)| offer.items.iter().map(move |item| (first, item)));
    for (place, (first, item)) in given.enumerate() {
        let traits = &item.state.traits;
        tx.execute(
            "INSERT INTO trade_items VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                id,
                place as i64,
                first,
                item.template,
                item.db_id,
                item.amount,
                item.condition.enchant,
                traits.masterwork.is_some(),
                traits.unidentified
            ],
        )?;
    }
    Ok(())
}

/// A deleted character looks at no trades any more; the other side still does.
pub(crate) fn forget_character(tx: &Transaction<'_>, character: i32) -> Result<()> {
    for side in ["requester", "recipient"] {
        tx.execute(
            &format!("UPDATE trades SET {side}=0 WHERE {side}=?1"),
            [character],
        )?;
    }
    tx.execute("DELETE FROM trades WHERE requester=0 AND recipient=0", [])?;
    Ok(())
}

/// Takes the offered amount out of the owner's bag; `None` when the stack is not what was
/// offered.
fn take(tx: &Transaction<'_>, owner: i32, item: &TradeItem) -> Result<Option<Parcel>> {
    let condition = item.condition;
    let row: Option<(u32, u32, bool)> = tx
        .query_row(
            &format!(
                "SELECT container, amount, {STATEFUL}
             FROM inventory_items
             WHERE db_id=?1 AND character_id=?2 AND item_id=?3 AND enchant=?4 AND soulbound=0
               AND container IN (?5, ?6)
               AND COALESCE((SELECT failure_bonus FROM item_upgrades WHERE instance=db_id),0)=?7
               AND COALESCE((SELECT damaged FROM item_upgrades WHERE instance=db_id),0)=?8"
            ),
            params![
                item.db_id,
                owner,
                item.template,
                condition.enchant,
                Container::Inventory as u32,
                Container::Pocket as u32,
                condition.failure_bonus,
                condition.damaged
            ],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((container, held, stateful)) = row else {
        return Ok(None);
    };
    if item.amount == 0 || item.amount > held {
        return Ok(None);
    }
    // An etching or a dye may have ended since the offer, which changes nothing about the trade.
    let mut states = [state::read(tx, item.db_id)?, item.state.clone()];
    let now: i64 = tx.query_row("SELECT server_time()", [], |row| row.get(0))?;
    for state in &mut states {
        let etching = state.etching.take();
        state.etching = etching.filter(|etching| etching.ends_at.is_none_or(|end| end > now));
        let dye = state.dye.take();
        state.dye = dye.filter(|dye| dye.ends_at.is_none_or(|end| end > now));
    }
    if states[0] != states[1] {
        return Ok(None);
    }
    let ends_at = end_of(tx, item.db_id)?;
    let plain = item.stackable && condition.enchant == 0 && !stateful && ends_at.is_none();
    if !plain && item.amount == held {
        tx.execute(
            "UPDATE inventory_items SET container=?2 WHERE db_id=?1",
            params![item.db_id, IN_TRANSIT],
        )?;
        return Ok(Some(Parcel::Row));
    }
    if stateful {
        return Ok(None);
    }
    let container = if container == Container::Pocket as u32 {
        Container::Pocket
    } else {
        Container::Inventory
    };
    if !remove_from_container(tx, owner, container, item.db_id, held, item.amount)? {
        return Ok(None);
    }
    Ok(Some(if plain {
        Parcel::Copies
    } else {
        Parcel::Split(ends_at)
    }))
}

/// Puts a taken stack into the recipient's bag; `false` when it is full.
fn give(tx: &Transaction<'_>, recipient: i32, item: &TradeItem, parcel: &Parcel) -> Result<bool> {
    if matches!(parcel, Parcel::Copies) {
        return move_copies(tx, recipient, item.template, item.amount, false);
    }
    let Some(slot) = free_slot(tx, recipient)? else {
        return Ok(false);
    };
    if matches!(parcel, Parcel::Row) {
        tx.execute(
            "UPDATE inventory_items SET character_id=?2, container=0, slot=?3,
                    soulbound=soulbound OR binds_on_pickup(item_id) WHERE db_id=?1",
            params![item.db_id, recipient, slot],
        )?;
    } else {
        tx.execute(
            "INSERT INTO inventory_items (character_id,item_id,container,slot,amount,enchant,soulbound)
             VALUES (?1,?2,0,?3,?4,?5,binds_on_pickup(?2))",
            params![
                recipient,
                item.template,
                slot,
                item.amount,
                item.condition.enchant
            ],
        )?;
        if let Parcel::Split(ends_at) = parcel {
            set_end(tx, tx.last_insert_rowid(), *ends_at)?;
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tera_protocol::packets::C_CREATE_USER;

    use super::*;

    const POTION: u32 = 6550;
    const SWORD: u32 = 10001;

    /// Two characters without starter items and 1000 money each.
    fn pair() -> (Store, i32, i32) {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let create = |name: &str| {
            let request = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            store.create_with_id("account", &request).unwrap().unwrap()
        };
        let (alice, boris) = (create("Alice"), create("Boris"));
        store
            .connection
            .execute("UPDATE characters SET money=1000", [])
            .unwrap();
        (store, alice, boris)
    }

    fn put(store: &Store, owner: i32, template: u32, slot: u32, amount: u32) -> TradeItem {
        store
            .connection
            .execute(
                "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                 VALUES (?1,?2,0,?3,?4)",
                params![owner, template, slot, amount],
            )
            .unwrap();
        TradeItem {
            db_id: store.connection.last_insert_rowid(),
            template,
            amount,
            condition: ItemCondition::default(),
            state: ItemState::default(),
            stackable: template != SWORD,
        }
    }

    fn offer(owner: i32, money: i64, items: &[&TradeItem]) -> TradeOffer {
        TradeOffer {
            owner,
            money,
            items: items.iter().map(|&item| item.clone()).collect(),
        }
    }

    /// Slot, template and amount of every bag row, and the money.
    fn state(store: &Store, owner: i32) -> (Vec<(u32, u32, u32)>, i64) {
        let items = store.items(owner, Container::Inventory).unwrap();
        (
            items
                .iter()
                .map(|item| (item.position.slot, item.template, item.amount))
                .collect(),
            store.money(owner).unwrap(),
        )
    }

    /// The exchange must fail this way and leave every row and both purses as they were.
    fn refuse(store: &mut Store, offers: [TradeOffer; 2], expected: TradeOutcome) {
        let dump = |store: &Store| -> Vec<String> {
            let rows = store
                .connection
                .prepare(
                    "SELECT db_id||':'||character_id||':'||item_id||':'||container||':'||slot
                            ||':'||amount||':'||enchant||':'||soulbound FROM inventory_items
                     UNION ALL SELECT 'money:'||id||':'||money FROM characters ORDER BY 1",
                )
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<_>>();
            rows.unwrap()
        };
        let before = dump(store);
        assert_eq!(store.settle_trade(&offers).unwrap(), expected);
        assert_eq!(dump(store), before);
    }

    #[test]
    fn both_sides_receive_what_the_other_gave() {
        let (mut store, alice, boris) = pair();
        let mut potions = put(&store, alice, POTION, 0, 10);
        potions.amount = 4;
        let mut sword = put(&store, boris, SWORD, 3, 1);
        put(&store, alice, SWORD, 1, 1);
        put(&store, boris, POTION, 0, 2);
        store
            .connection
            .execute(
                "INSERT INTO equipment_wear(instance,wear) VALUES (?1,7)",
                [sword.db_id],
            )
            .unwrap();
        store
            .connection
            .execute(
                "INSERT INTO item_upgrades(instance,failure_bonus,damaged) VALUES (?1,400,1)",
                [sword.db_id],
            )
            .unwrap();
        sword.condition = ItemCondition {
            enchant: 0,
            failure_bonus: 400,
            damaged: true,
        };
        let offers = [offer(alice, 300, &[&potions]), offer(boris, 50, &[&sword])];
        assert_eq!(store.settle_trade(&offers).unwrap(), TradeOutcome::Done);
        assert_eq!(
            state(&store, alice),
            (vec![(0, POTION, 6), (1, SWORD, 1), (2, SWORD, 1)], 750)
        );
        assert_eq!(state(&store, boris), (vec![(0, POTION, 6)], 1250));
        // Gear keeps its identity, wear and condition.
        let condition = sword.condition;
        let sword = store.item(alice, sword.db_id).unwrap().unwrap();
        assert_eq!((sword.position.slot, sword.wear), (2, 7));
        assert_eq!(sword.condition(), condition);
        // The same offers cannot be settled twice.
        refuse(&mut store, offers, TradeOutcome::ItemChanged);
    }

    #[test]
    fn an_etching_goes_with_its_gear_and_may_end_during_the_trade() {
        let (mut store, alice, boris) = pair();
        let etch = |store: &Store, sword: &TradeItem, ends_at: Option<i64>| {
            let row = params![sword.db_id, 500, ends_at];
            let sql =
                "INSERT OR REPLACE INTO item_etchings(instance,item_id,ends_at) VALUES (?1,?2,?3)";
            store.connection.execute(sql, row).unwrap();
            store.item(alice, sword.db_id).unwrap().unwrap().state
        };
        let mut swords = [0, 1, 2].map(|slot| put(&store, alice, SWORD, slot, 1));
        let now = store.clock().now();
        swords[0].state = etch(&store, &swords[0], None);
        swords[1].state = etch(&store, &swords[1], Some(now + 600));
        assert!(
            swords
                .iter()
                .take(2)
                .all(|sword| sword.state.etching.is_some())
        );
        // One that came after the offer is a change.
        etch(&store, &swords[2], None);
        let late = [offer(alice, 0, &[&swords[2]]), offer(boris, 0, &[])];
        refuse(&mut store, late, TradeOutcome::ItemChanged);

        // The second one ends before both have agreed.
        etch(&store, &swords[1], Some(now));
        swords[1].state.etching = Some(state::Etching {
            item: 500,
            ends_at: Some(now),
        });
        let offers = [
            offer(alice, 0, &[&swords[0], &swords[1]]),
            offer(boris, 0, &[]),
        ];
        assert_eq!(store.settle_trade(&offers).unwrap(), TradeOutcome::Done);
        let of = |sword: &TradeItem| store.item(boris, sword.db_id).unwrap().unwrap().state;
        assert_eq!(of(&swords[0]), swords[0].state);
        assert_eq!(of(&swords[1]), ItemState::default());
    }

    #[test]
    fn an_unbound_item_that_binds_on_pickup_is_bound_for_its_new_owner() {
        let (mut store, alice, boris) = pair();
        store.bind_on_pickup(|item| item == SWORD).unwrap();
        let sword = put(&store, alice, SWORD, 0, 1);
        let potions = put(&store, boris, POTION, 0, 5);
        let offers = [offer(alice, 0, &[&sword]), offer(boris, 0, &[&potions])];
        assert_eq!(store.settle_trade(&offers).unwrap(), TradeOutcome::Done);
        let bound = |owner, id| store.item(owner, id).unwrap().unwrap().soulbound;
        assert!(bound(boris, sword.db_id));
        let bag = store.items(alice, Container::Inventory).unwrap();
        assert!(!bag[0].soulbound && bag[0].template == POTION);
    }

    #[test]
    fn a_changed_item_leaves_everything_untouched() {
        for change in [
            "UPDATE inventory_items SET amount=4",
            "UPDATE inventory_items SET soulbound=1",
            "UPDATE inventory_items SET enchant=1",
            "UPDATE inventory_items SET container=14",
            "UPDATE inventory_items SET container=100",
            "UPDATE inventory_items SET item_id=1",
            "UPDATE inventory_items SET character_id=99",
            "DELETE FROM inventory_items",
            "INSERT INTO item_upgrades SELECT db_id,200,0 FROM inventory_items",
            "INSERT INTO item_upgrades SELECT db_id,0,1 FROM inventory_items",
            "INSERT INTO item_crystals SELECT db_id,0,20,0 FROM inventory_items",
        ] {
            let (mut store, alice, boris) = pair();
            let potions = put(&store, alice, POTION, 0, 5);
            store.connection.execute(change, []).unwrap();
            refuse(
                &mut store,
                [offer(alice, 10, &[&potions]), offer(boris, 20, &[])],
                TradeOutcome::ItemChanged,
            );
        }
    }

    #[test]
    fn money_must_still_be_there_and_fit() {
        let (mut store, alice, boris) = pair();
        let none = offer(boris, 0, &[]);
        for money in [1001, -1] {
            refuse(
                &mut store,
                [offer(alice, money, &[]), none.clone()],
                TradeOutcome::MoneyChanged,
            );
        }
        store
            .connection
            .execute(
                "UPDATE characters SET money=?1 WHERE id=?2",
                params![i64::MAX, boris],
            )
            .unwrap();
        refuse(
            &mut store,
            [offer(alice, 1, &[]), none],
            TradeOutcome::MoneyChanged,
        );
        // A character deleted in the meantime receives nothing.
        let potions = put(&store, alice, POTION, 0, 5);
        refuse(
            &mut store,
            [offer(alice, 0, &[&potions]), offer(999, 0, &[])],
            TradeOutcome::MoneyChanged,
        );
    }

    #[test]
    fn a_full_bag_refuses_unless_the_trade_frees_a_slot() {
        let (mut store, alice, boris) = pair();
        let sword = put(&store, alice, SWORD, 0, 1);
        let slots = store.container_slots(boris, Container::Inventory).unwrap();
        let filler: Vec<_> = (0..slots)
            .map(|slot| put(&store, boris, SWORD, slot, 1))
            .collect();
        refuse(
            &mut store,
            [offer(alice, 5, &[&sword]), offer(boris, 5, &[])],
            TradeOutcome::BagFull(boris),
        );
        let swap = [offer(alice, 5, &[&sword]), offer(boris, 0, &[&filler[7]])];
        assert_eq!(store.settle_trade(&swap).unwrap(), TradeOutcome::Done);
        assert_eq!(
            store
                .item(boris, sword.db_id)
                .unwrap()
                .unwrap()
                .position
                .slot,
            7
        );
        assert_eq!(state(&store, alice), (vec![(0, SWORD, 1)], 995));
    }
}
