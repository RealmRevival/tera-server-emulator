// SPDX-License-Identifier: AGPL-3.0-only
//! Enhancement points (EP) of a character: its experience, points from items and pages of perks.
//! The levels, the points they give and the rules of the perks are with the catalog.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Result, TransactionBehavior, params};

use crate::{
    Store,
    inventory::changes::{change_balance, consume_inventory_item},
};

/// The EP of a character as they lie in the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpState {
    /// Total experience; 0 before the character has begun.
    pub exp: i64,
    /// Points beyond those of its level.
    pub extra_points: i32,
    /// The perks of every page it owns, each with its level.
    pub pages: Vec<BTreeMap<i32, i32>>,
    /// The page in use, from 0 on.
    pub page: usize,
    /// EP level and points when the player last opened the window.
    pub seen: (i32, i32),
    pub today: EpDay,
}

/// The experience of a day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EpDay {
    pub day: i64,
    pub gained: i64,
    /// What the days before have left of their limits.
    pub saved: i64,
}

impl Default for EpState {
    fn default() -> Self {
        Self {
            exp: 0,
            extra_points: 0,
            pages: vec![BTreeMap::new()],
            page: 0,
            seen: (0, 0),
            today: EpDay::default(),
        }
    }
}

impl EpState {
    /// The perks of the page in use.
    pub fn perks(&self) -> &BTreeMap<i32, i32> {
        &self.pages[self.page]
    }
}

/// What a change of the EP costs.
#[derive(Clone, Copy, Debug, Default)]
pub struct EpCost {
    pub money: i64,
    /// An item to use up, as template and instance.
    pub item: Option<(u32, Option<i64>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EpChange {
    Done(EpState),
    /// The state of that moment does not allow it.
    Refused,
    NoItem,
    NoMoney,
}

fn read(db: &Connection, owner: i32) -> Result<EpState> {
    let found = db
        .prepare_cached(
            "SELECT exp,extra_points,pages,page,seen_level,seen_points,day,gained,saved
             FROM character_ep WHERE character_id=?1",
        )?
        .query_row([owner], |row| {
            let pages: usize = row.get(2)?;
            Ok(EpState {
                exp: row.get(0)?,
                extra_points: row.get(1)?,
                pages: vec![BTreeMap::new(); pages],
                page: row.get(3)?,
                seen: (row.get(4)?, row.get(5)?),
                today: EpDay {
                    day: row.get(6)?,
                    gained: row.get(7)?,
                    saved: row.get(8)?,
                },
            })
        })
        .optional()?;
    let Some(mut state) = found else {
        return Ok(EpState::default());
    };
    let mut perks = db.prepare_cached(
        "SELECT page,perk_id,level FROM character_ep_perks WHERE character_id=?1",
    )?;
    let mut rows = perks.query([owner])?;
    while let Some(row) = rows.next()? {
        if let Some(page) = state.pages.get_mut(row.get::<_, usize>(0)?) {
            page.insert(row.get(1)?, row.get(2)?);
        }
    }
    Ok(state)
}

fn save(db: &Connection, owner: i32, before: &EpState, state: &EpState) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO character_ep
         (character_id,exp,extra_points,pages,page,seen_level,seen_points,day,gained,saved)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
         ON CONFLICT(character_id) DO UPDATE SET exp=excluded.exp,
            extra_points=excluded.extra_points, pages=excluded.pages, page=excluded.page,
            seen_level=excluded.seen_level, seen_points=excluded.seen_points, day=excluded.day,
            gained=excluded.gained, saved=excluded.saved",
    )?
    .execute(params![
        owner,
        state.exp,
        state.extra_points,
        state.pages.len(),
        state.page,
        state.seen.0,
        state.seen.1,
        state.today.day,
        state.today.gained,
        state.today.saved,
    ])?;
    if before.pages == state.pages {
        return Ok(());
    }
    db.prepare_cached("DELETE FROM character_ep_perks WHERE character_id=?1")?
        .execute([owner])?;
    let mut insert = db.prepare_cached(
        "INSERT INTO character_ep_perks (character_id,page,perk_id,level) VALUES (?1,?2,?3,?4)",
    )?;
    for (number, page) in state.pages.iter().enumerate() {
        for (perk, level) in page {
            insert.execute(params![owner, number, perk, level])?;
        }
    }
    Ok(())
}

/// Makes `state` the EP of `owner`.
pub(crate) fn replace(db: &Connection, owner: i32, state: &EpState) -> Result<()> {
    save(db, owner, &read(db, owner)?, state)
}

impl Store {
    pub fn ep(&self, owner: i32) -> Result<EpState> {
        read(&self.connection, owner)
    }

    /// Changes the EP of `owner` and takes `cost` for it, both or nothing. `change` gets what the
    /// character has at that moment and returns `false` when that does not allow it.
    pub fn change_ep(
        &mut self,
        owner: i32,
        cost: EpCost,
        change: impl FnOnce(&mut EpState) -> bool,
    ) -> Result<EpChange> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let before = read(&tx, owner)?;
        let mut state = before.clone();
        if cost.money < 0 || !change(&mut state) {
            return Ok(EpChange::Refused);
        }
        if let Some((item, instance)) = cost.item
            && !consume_inventory_item(&tx, owner, item, instance)?
        {
            return Ok(EpChange::NoItem);
        }
        if cost.money > 0 && change_balance(&tx, owner, -cost.money)?.is_none() {
            return Ok(EpChange::NoMoney);
        }
        save(&tx, owner, &before, &state)?;
        tx.commit()?;
        Ok(EpChange::Done(state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let hero = tera_protocol::packets::C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        store.create("first", &hero).unwrap();
        store
            .connection
            .execute_batch(
                "UPDATE characters SET money=100;
                 INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
                 VALUES (900,1,201106,0,30,1);",
            )
            .unwrap();
        store
    }

    #[test]
    fn points_and_pages_come_back_as_they_were_saved() {
        let mut store = store();
        assert_eq!(store.ep(1).unwrap(), EpState::default());
        let filled = EpState {
            exp: 301,
            extra_points: 2,
            pages: vec![BTreeMap::from([(7, 1), (8, 3)]), BTreeMap::from([(7, 2)])],
            page: 1,
            seen: (4, 6),
            today: EpDay {
                day: 20_000,
                gained: 40,
                saved: 9,
            },
        };
        let changed = store.change_ep(1, EpCost::default(), |state| {
            *state = filled.clone();
            true
        });
        assert_eq!(changed.unwrap(), EpChange::Done(filled.clone()));
        assert_eq!(store.ep(1).unwrap(), filled);
        assert_eq!(store.ep(1).unwrap().perks(), &BTreeMap::from([(7, 2)]));
        // Experience alone leaves the pages where they are.
        let gained = |state: &mut EpState| {
            state.exp += 10;
            true
        };
        store.change_ep(1, EpCost::default(), gained).unwrap();
        assert_eq!(store.ep(1).unwrap().pages, filled.pages);
        store
            .connection
            .execute("DELETE FROM characters", [])
            .unwrap();
        assert_eq!(store.ep(1).unwrap(), EpState::default());
    }

    #[test]
    fn a_change_and_its_price_come_together() {
        let mut store = store();
        let begin = |state: &mut EpState| {
            state.exp += 1;
            true
        };
        let price = |money| EpCost { money, item: None };
        assert_eq!(store.change_ep(1, price(101), begin), Ok(EpChange::NoMoney));
        assert_eq!(store.change_ep(1, price(-1), begin), Ok(EpChange::Refused));
        let refuse = |state: &mut EpState| {
            state.exp += 1;
            false
        };
        assert_eq!(store.change_ep(1, price(1), refuse), Ok(EpChange::Refused));
        assert_eq!(store.ep(1).unwrap(), EpState::default());
        assert_eq!(store.money(1).unwrap(), 100);
        let item = EpCost {
            money: 60,
            item: Some((201_106, Some(900))),
        };
        assert!(matches!(
            store.change_ep(1, item, begin),
            Ok(EpChange::Done(_))
        ));
        assert_eq!(store.money(1).unwrap(), 40);
        // The item is gone, so nothing happens and nothing is paid.
        assert_eq!(store.change_ep(1, item, begin), Ok(EpChange::NoItem));
        assert_eq!((store.ep(1).unwrap().exp, store.money(1).unwrap()), (1, 40));
    }
}
