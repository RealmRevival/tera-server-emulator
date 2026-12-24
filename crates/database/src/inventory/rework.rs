// SPDX-License-Identifier: AGPL-3.0-only
//! Making something else of a piece of gear: another kind, other options, lines from a second
//! piece. What it costs goes and the item changes, all or nothing.
use rusqlite::{Result, TransactionBehavior, params};

use super::{
    Container, Item, changes, read_item,
    state::{ItemState, roll, write},
};
use crate::Store;

/// What becomes of `item`, and for what.
pub struct ItemRework<'a> {
    /// The item as the work was agreed on.
    pub item: &'a Item,
    pub template: u32,
    pub soulbound: bool,
    pub state: ItemState,
    /// Draws the options like those of a new item instead of taking the ones of `state`.
    pub redraw: bool,
    pub price: i64,
    /// Items to use up, with their amounts.
    pub takes: &'a [(u32, u32)],
    /// A second piece of gear that is used up, as it was read.
    pub material: Option<&'a Item>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReworkOutcome {
    Done,
    /// The item or the second piece is gone, was moved or is not what it was.
    BadItem,
    NoMoney,
    NoMaterial,
}

impl Store {
    pub fn rework_item(&mut self, owner: i32, work: &ItemRework<'_>) -> Result<ReworkOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = work.item;
        let same = |item: &Item| -> Result<bool> {
            Ok(read_item(&tx, owner, item.db_id)?.as_ref() == Some(item))
        };
        if item.amount != 1 || !item.position.container.is_carried() || !same(item)? {
            return Ok(ReworkOutcome::BadItem);
        }
        if let Some(material) = work.material {
            let fits = material.db_id != item.db_id
                && material.amount == 1
                && material.position.container == Container::Inventory
                && material.state.crystals.is_empty();
            if !fits
                || !same(material)?
                || !changes::remove_stack(&tx, owner, material.db_id, 1, 1)?
            {
                return Ok(ReworkOutcome::BadItem);
            }
        }
        if work.price < 0 || changes::change_balance(&tx, owner, -work.price)?.is_none() {
            return Ok(ReworkOutcome::NoMoney);
        }
        for &(kind, amount) in work.takes {
            // The item itself never pays for its work.
            if kind == item.template
                || amount == 0
                || !changes::remove_items(&tx, owner, kind, amount)?
            {
                return Ok(ReworkOutcome::NoMaterial);
            }
        }
        tx.execute(
            "UPDATE inventory_items SET item_id=?2,soulbound=?3 WHERE db_id=?1",
            params![item.db_id, work.template, work.soulbound],
        )?;
        if work.redraw {
            let mut state = work.state.clone();
            state.options = Default::default();
            state.traits = Default::default();
            write(&tx, item.db_id, &state)?;
            roll(&tx, item.db_id, work.template, false)?;
        } else {
            write(&tx, item.db_id, &work.state)?;
        }
        tx.commit()?;
        Ok(ReworkOutcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::state::Etching;

    const BELT: u32 = 10;
    const BETTER_BELT: u32 = 11;
    const TOKEN: u32 = 20;

    /// Alice has a bound belt +3 with an option (100), a second belt (101), two tokens and 50
    /// money.
    fn store() -> (Store, Item, Item) {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let user = tera_protocol::packets::C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("alice", &user).unwrap());
        db.connection
            .execute_batch(
                "DELETE FROM inventory_items; UPDATE characters SET money=50;
                 INSERT INTO inventory_items
                 (db_id,character_id,item_id,container,slot,amount,enchant,soulbound)
                 VALUES (100,1,10,0,0,1,3,1),(101,1,10,0,1,1,0,0),(102,1,20,0,2,2,0,0);",
            )
            .unwrap();
        let state = ItemState {
            options: [vec![7], vec![8]],
            etching: Some(Etching {
                item: 30,
                ends_at: None,
            }),
            ..Default::default()
        };
        assert!(db.set_item_state(1, 100, &state).unwrap());
        let [belt, spare] = [100, 101].map(|id| db.item(1, id).unwrap().unwrap());
        (db, belt, spare)
    }

    fn work<'a>(item: &'a Item, takes: &'a [(u32, u32)]) -> ItemRework<'a> {
        ItemRework {
            item,
            template: BETTER_BELT,
            soulbound: item.soulbound,
            state: item.state.clone(),
            redraw: false,
            price: 30,
            takes,
            material: None,
        }
    }

    fn tokens(db: &Store) -> u64 {
        db.amount_in_bag(1, TOKEN).unwrap()
    }

    #[test]
    fn the_item_stays_what_it_was_but_for_its_kind() {
        let (mut db, belt, _) = store();
        let done = db.rework_item(1, &work(&belt, &[(TOKEN, 1)]));
        assert_eq!(done, Ok(ReworkOutcome::Done));
        let after = db.item(1, 100).unwrap().unwrap();
        let expected = Item {
            template: BETTER_BELT,
            ..belt.clone()
        };
        assert_eq!(after, expected);
        assert_eq!((tokens(&db), db.money(1).unwrap()), (1, 20));
        // The same request once more names an item that is not there any more.
        let again = db.rework_item(1, &work(&belt, &[(TOKEN, 1)]));
        assert_eq!(again, Ok(ReworkOutcome::BadItem));
        assert_eq!((tokens(&db), db.money(1).unwrap()), (1, 20));
    }

    #[test]
    fn whatever_is_missing_leaves_everything_as_it_was() {
        let (mut db, belt, spare) = store();
        let dear = ItemRework {
            price: 51,
            ..work(&belt, &[(TOKEN, 1)])
        };
        assert_eq!(db.rework_item(1, &dear), Ok(ReworkOutcome::NoMoney));
        let owed = ItemRework {
            price: -1,
            ..work(&belt, &[])
        };
        assert_eq!(db.rework_item(1, &owed), Ok(ReworkOutcome::NoMoney));
        for takes in [[(TOKEN, 3)], [(TOKEN, 0)], [(BELT, 1)]] {
            let poor = ItemRework {
                material: Some(&spare),
                ..work(&belt, &takes)
            };
            assert_eq!(db.rework_item(1, &poor), Ok(ReworkOutcome::NoMaterial));
        }
        let itself = ItemRework {
            material: Some(&belt),
            ..work(&belt, &[])
        };
        assert_eq!(db.rework_item(1, &itself), Ok(ReworkOutcome::BadItem));
        // Somebody else has no such item.
        assert_eq!(
            db.rework_item(2, &work(&belt, &[])),
            Ok(ReworkOutcome::BadItem)
        );
        assert_eq!(db.item(1, 100).unwrap(), Some(belt));
        assert_eq!(db.item(1, 101).unwrap(), Some(spare));
        assert_eq!((tokens(&db), db.money(1).unwrap()), (2, 50));
    }

    #[test]
    fn a_second_piece_is_used_up_only_as_it_was_shown() {
        let (mut db, belt, spare) = store();
        let merge = |material| ItemRework {
            template: BELT,
            material: Some(material),
            ..work(&belt, &[])
        };
        let other = Item {
            enchant: 1,
            ..spare.clone()
        };
        assert_eq!(
            db.rework_item(1, &merge(&other)),
            Ok(ReworkOutcome::BadItem)
        );
        assert_eq!(db.rework_item(1, &merge(&spare)), Ok(ReworkOutcome::Done));
        assert_eq!(db.item(1, 101).unwrap(), None);
    }

    #[test]
    fn a_new_draw_takes_the_place_of_the_old_options() {
        let (mut db, belt, _) = store();
        db.roll_options(|_, _| Ok(Some(crate::NewOptions::Unidentified(2))))
            .unwrap();
        let anew = ItemRework {
            redraw: true,
            ..work(&belt, &[])
        };
        assert_eq!(db.rework_item(1, &anew), Ok(ReworkOutcome::Done));
        let state = db.item(1, 100).unwrap().unwrap().state;
        assert_eq!(state.options, [Vec::new(), Vec::new()]);
        assert_eq!(state.traits.unidentified, 2);
        assert_eq!(state.etching, belt.state.etching);
    }
}
