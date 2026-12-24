// SPDX-License-Identifier: AGPL-3.0-only
//! Cards. An account shares its collection, the chosen sets, the number of presets, the rewards
//! it took and the points of failed fusions; what the presets hold is up to each character. The
//! rules of the cards are with the catalog.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use crate::{
    Store,
    inventory::{
        boxes::put,
        changes::{change_balance, free_slots, remove_items},
    },
    parcels::{NewParcel, mail_copies},
};

/// The cards of a character as they lie in the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardState {
    /// Registered fragments of each card.
    pub copies: BTreeMap<i32, i32>,
    /// The cards in each preset, in the order they were put there.
    pub presets: Vec<Vec<i32>>,
    /// The preset in use, from 0 on.
    pub preset: usize,
    /// The sets whose bonus was chosen.
    pub sets: Vec<i32>,
    /// Rewards of the book that were taken.
    pub rewards: Vec<i32>,
    pub mileage: i32,
}

impl Default for CardState {
    fn default() -> Self {
        Self {
            copies: BTreeMap::new(),
            presets: vec![Vec::new()],
            preset: 0,
            sets: Vec::new(),
            rewards: Vec::new(),
            mileage: 0,
        }
    }
}

impl CardState {
    /// The cards of the preset in use.
    pub fn worn(&self) -> &[i32] {
        &self.presets[self.preset]
    }
}

/// What a change of the cards takes and gives, all of it with the change or nothing.
#[derive(Clone, Copy, Default)]
pub struct CardDeal<'a> {
    pub money: i64,
    /// Items to use up, with their amounts.
    pub takes: &'a [(u32, u32)],
    pub gives: &'a [(u32, u32)],
    /// Slots that have to be free whatever `gives` is: a refusal must not tell what was drawn.
    pub room: usize,
    /// The mail for what finds no room. Without one it is refused.
    pub letter: Option<&'a NewParcel<'a>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardChange {
    Done {
        state: CardState,
        /// Something went by mail.
        mailed: bool,
    },
    /// The state of that moment does not allow it.
    Refused,
    NoItem,
    NoMoney,
    /// The bag is full.
    Full,
}

fn numbers(db: &Connection, query: &str, key: &str) -> Result<Vec<i32>> {
    db.prepare_cached(query)?
        .query_map([key], |row| row.get(0))?
        .collect()
}

fn account(db: &Connection, owner: i32) -> Result<String> {
    db.prepare_cached("SELECT account_name FROM characters WHERE id=?1")?
        .query_row([owner], |row| row.get(0))
}

fn read(db: &Connection, account: &str, owner: i32) -> Result<CardState> {
    let copies = db
        .prepare_cached("SELECT card_id,copies FROM account_cards WHERE account_name=?1")?
        .query_map([account], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_>>()?;
    let book: Option<(usize, i32)> = db
        .prepare_cached("SELECT presets,mileage FROM account_card_book WHERE account_name=?1")?
        .query_row([account], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    let (count, mileage) = book.unwrap_or((1, 0));
    let mut presets = vec![Vec::new(); count.max(1)];
    let mut worn = db.prepare_cached(
        "SELECT preset,card_id FROM character_card_presets WHERE character_id=?1 ORDER BY place",
    )?;
    let mut rows = worn.query([owner])?;
    while let Some(row) = rows.next()? {
        if let Some(preset) = presets.get_mut(row.get::<_, usize>(0)?) {
            preset.push(row.get(1)?);
        }
    }
    let used: Option<usize> = db
        .prepare_cached("SELECT preset FROM character_card_book WHERE character_id=?1")?
        .query_row([owner], |row| row.get(0))
        .optional()?;
    Ok(CardState {
        copies,
        preset: used.filter(|&used| used < presets.len()).unwrap_or(0),
        presets,
        sets: numbers(
            db,
            "SELECT set_id FROM account_card_sets WHERE account_name=?1 ORDER BY set_id",
            account,
        )?,
        rewards: numbers(
            db,
            "SELECT reward_id FROM account_card_rewards WHERE account_name=?1 ORDER BY reward_id",
            account,
        )?,
        mileage,
    })
}

/// Writes what is not as it was `before`.
fn save(
    db: &Connection,
    (account, owner): (&str, i32),
    before: &CardState,
    state: &CardState,
) -> Result<()> {
    for (card, copies) in &state.copies {
        if before.copies.get(card) != Some(copies) {
            db.prepare_cached(
                "INSERT INTO account_cards (account_name,card_id,copies) VALUES (?1,?2,?3)
                 ON CONFLICT(account_name,card_id) DO UPDATE SET copies=excluded.copies",
            )?
            .execute(params![account, card, copies])?;
        }
    }
    if (before.presets.len(), before.mileage) != (state.presets.len(), state.mileage) {
        db.prepare_cached(
            "INSERT INTO account_card_book (account_name,presets,mileage) VALUES (?1,?2,?3)
             ON CONFLICT(account_name) DO UPDATE SET presets=excluded.presets,
                mileage=excluded.mileage",
        )?
        .execute(params![account, state.presets.len(), state.mileage])?;
    }
    if before.sets != state.sets {
        db.prepare_cached("DELETE FROM account_card_sets WHERE account_name=?1")?
            .execute([account])?;
        for set in &state.sets {
            db.prepare_cached(
                "INSERT INTO account_card_sets (account_name,set_id) VALUES (?1,?2)",
            )?
            .execute(params![account, set])?;
        }
    }
    for reward in &state.rewards {
        if !before.rewards.contains(reward) {
            db.prepare_cached(
                "INSERT INTO account_card_rewards (account_name,reward_id) VALUES (?1,?2)",
            )?
            .execute(params![account, reward])?;
        }
    }
    if before.preset != state.preset {
        db.prepare_cached(
            "INSERT INTO character_card_book (character_id,preset) VALUES (?1,?2)
             ON CONFLICT(character_id) DO UPDATE SET preset=excluded.preset",
        )?
        .execute(params![owner, state.preset])?;
    }
    if before.presets != state.presets {
        db.prepare_cached("DELETE FROM character_card_presets WHERE character_id=?1")?
            .execute([owner])?;
        for (number, preset) in state.presets.iter().enumerate() {
            for (place, card) in preset.iter().enumerate() {
                db.prepare_cached(
                    "INSERT INTO character_card_presets (character_id,preset,place,card_id)
                     VALUES (?1,?2,?3,?4)",
                )?
                .execute(params![owner, number, place, card])?;
            }
        }
    }
    Ok(())
}

impl Store {
    pub fn cards(&self, owner: i32) -> Result<CardState> {
        read(&self.connection, &account(&self.connection, owner)?, owner)
    }

    /// Changes the cards of `owner` and carries out the `deal`, both or nothing. `change` gets
    /// what the account has at that moment and returns `false` when that does not allow it.
    pub fn change_cards(
        &mut self,
        owner: i32,
        deal: CardDeal<'_>,
        change: impl FnOnce(&mut CardState) -> bool,
    ) -> Result<CardChange> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let account = account(&tx, owner)?;
        let before = read(&tx, &account, owner)?;
        let mut state = before.clone();
        if deal.money < 0 || !change(&mut state) {
            return Ok(CardChange::Refused);
        }
        if free_slots(&tx, owner, deal.room)?.len() < deal.room {
            return Ok(CardChange::Full);
        }
        for &(item, amount) in deal.takes {
            if amount == 0 || !remove_items(&tx, owner, item, amount)? {
                return Ok(CardChange::NoItem);
            }
        }
        if deal.money > 0 && change_balance(&tx, owner, -deal.money)?.is_none() {
            return Ok(CardChange::NoMoney);
        }
        let (over, _) = put(&tx, owner, deal.gives)?;
        if !over.is_empty() {
            let Some(letter) = deal.letter else {
                return Ok(CardChange::Full);
            };
            if !mail_copies(&tx, owner, letter, &over)? {
                return Ok(CardChange::Full);
            }
        }
        save(&tx, (&account, owner), &before, &state)?;
        tx.commit()?;
        Ok(CardChange::Done {
            state,
            mailed: !over.is_empty(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Container;

    const FRAGMENT: u32 = 300_000;
    const GIFT: u32 = 69_006;

    /// Alice (1) and Anna (2) belong to one account, Boris (3) to another. Alice has 25 fragments
    /// and 100 money.
    fn store() -> Store {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        for (account, name) in [("first", "Alice"), ("first", "Anna"), ("second", "Boris")] {
            let hero = tera_protocol::packets::C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(store.create(account, &hero).unwrap());
        }
        store
            .connection
            .execute_batch(
                "UPDATE characters SET money=100;
                 DELETE FROM inventory_items;
                 INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
                 VALUES (900,1,300000,0,0,25);",
            )
            .unwrap();
        store
    }

    fn held(store: &Store, owner: i32, item: u32) -> u32 {
        let bag = store.items(owner, Container::Inventory).unwrap();
        let held = bag.iter().filter(|held| held.template == item);
        held.map(|held| held.amount).sum()
    }

    fn register(copies: i32) -> impl FnOnce(&mut CardState) -> bool {
        move |state| {
            *state.copies.entry(7).or_default() += copies;
            true
        }
    }

    #[test]
    fn an_account_shares_its_collection_and_every_character_has_its_own_presets() {
        let mut store = store();
        let fill = |state: &mut CardState| {
            state.copies.extend([(7, 20), (8, 3)]);
            state.presets = vec![vec![8, 7], Vec::new(), vec![7]];
            state.preset = 2;
            state.sets = vec![1, 4];
            state.rewards = vec![1];
            state.mileage = 40;
            true
        };
        let done = store.change_cards(1, CardDeal::default(), fill).unwrap();
        let CardChange::Done { state, mailed } = done else {
            panic!("{done:?}");
        };
        assert!(!mailed);
        assert_eq!(store.cards(1).unwrap(), state);
        assert_eq!(state.worn(), [7]);
        let shared = CardState {
            presets: vec![Vec::new(); 3],
            preset: 0,
            ..state.clone()
        };
        assert_eq!(store.cards(2).unwrap(), shared);
        assert_eq!(store.cards(3).unwrap(), CardState::default());
        // Taking a card out and a set off is kept too.
        let less = |state: &mut CardState| {
            state.presets[2].clear();
            state.sets.remove(0);
            true
        };
        store.change_cards(1, CardDeal::default(), less).unwrap();
        let state = store.cards(1).unwrap();
        assert_eq!((state.worn(), &state.sets), (&[][..], &vec![4]));
        assert_eq!(state.presets[0], [8, 7]);
        // The collection outlives the character.
        store
            .connection
            .execute("DELETE FROM characters WHERE id=1", [])
            .unwrap();
        assert_eq!(store.cards(2).unwrap().copies, state.copies);
    }

    #[test]
    fn a_change_and_its_deal_come_together() {
        let mut store = store();
        let takes = [(FRAGMENT, 20)];
        let deal = CardDeal {
            money: 60,
            takes: &takes,
            gives: &[(GIFT, 1)],
            room: 1,
            letter: None,
        };
        let refused = store.change_cards(1, deal, |state| {
            state.mileage = 9;
            false
        });
        assert_eq!(refused, Ok(CardChange::Refused));
        let dear = CardDeal { money: 101, ..deal };
        assert_eq!(
            store.change_cards(1, dear, register(20)),
            Ok(CardChange::NoMoney)
        );
        let many = CardDeal {
            takes: &[(FRAGMENT, 26)],
            ..deal
        };
        assert_eq!(
            store.change_cards(1, many, register(20)),
            Ok(CardChange::NoItem)
        );
        let owed = CardDeal { money: -1, ..deal };
        assert_eq!(
            store.change_cards(1, owed, register(20)),
            Ok(CardChange::Refused)
        );
        assert_eq!(store.cards(1).unwrap(), CardState::default());
        assert_eq!((held(&store, 1, FRAGMENT), held(&store, 1, GIFT)), (25, 0));
        assert_eq!(store.money(1).unwrap(), 100);
        let done = store.change_cards(1, deal, register(20)).unwrap();
        assert!(matches!(done, CardChange::Done { .. }));
        assert_eq!((held(&store, 1, FRAGMENT), held(&store, 1, GIFT)), (5, 1));
        assert_eq!(store.money(1).unwrap(), 40);
        // The same once more finds too few fragments.
        assert_eq!(
            store.change_cards(1, deal, register(20)),
            Ok(CardChange::NoItem)
        );
        assert_eq!(store.cards(1).unwrap().copies[&7], 20);
    }

    #[test]
    fn a_full_bag_refuses_or_sends_mail() {
        let mut store = store();
        for slot in 1..40 {
            store
                .connection
                .execute(
                    "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                     VALUES (1,5,0,?1,1)",
                    [slot],
                )
                .unwrap();
        }
        let deal = CardDeal {
            gives: &[(GIFT, 1)],
            ..Default::default()
        };
        let took = |state: &mut CardState| {
            let new = !state.rewards.contains(&1);
            state.rewards.push(1);
            new
        };
        assert_eq!(store.change_cards(1, deal, took), Ok(CardChange::Full));
        // Room is asked for whatever is given, also when the materials would make some.
        let fused = CardDeal {
            takes: &[(FRAGMENT, 25)],
            room: 1,
            ..deal
        };
        assert_eq!(store.change_cards(1, fused, took), Ok(CardChange::Full));
        assert!(store.cards(1).unwrap().rewards.is_empty());
        let letter = NewParcel {
            sender: "Sender",
            title: "Title",
            body: "Body",
            money: 0,
            item_id: 0,
            item_amount: 0,
        };
        let mailed = CardDeal {
            letter: Some(&letter),
            ..deal
        };
        let done = store.change_cards(1, mailed, took).unwrap();
        assert!(matches!(done, CardChange::Done { mailed: true, .. }));
        assert_eq!(held(&store, 1, GIFT), 0);
        // Taken is taken, for every character of the account.
        assert_eq!(store.change_cards(2, mailed, took), Ok(CardChange::Refused));
    }
}
