// SPDX-License-Identifier: AGPL-3.0-only
//! Changing the options of an item in the bag, for what it costs.

use rusqlite::{Connection, Error, OptionalExtension, Result, TransactionBehavior, params};

use super::{
    IN_BAG, Item,
    changes::remove_up_to,
    read_item,
    state::{ItemState, NewOptions, read, write},
};
use crate::Store;

/// The new options of an item, and its new kind when it changes that too.
pub struct OptionChange<'a> {
    /// The item as the change was worked out for.
    pub item: &'a Item,
    pub template: u32,
    /// Both sets. The item is identified afterwards.
    pub options: [Vec<i32>; 2],
    /// Each an amount to take from the bag, of any of the kinds.
    pub costs: &'a [(&'a [u32], u32)],
    /// The change can be taken back once.
    pub returnable: bool,
}

/// What a piece of gear is: its kind and both sets of options.
pub type Drawn = (u32, [Vec<i32>; 2]);

fn listed(options: &[Vec<i32>; 2]) -> String {
    let list = |set: &Vec<i32>| set.iter().map(i32::to_string).collect::<Vec<_>>().join(",");
    options.each_ref().map(list).join(";")
}

fn read_list(text: &str) -> [Vec<i32>; 2] {
    let mut sets = text.split(';');
    [(); 2].map(|()| {
        let set = sets.next().unwrap_or_default().split(',');
        set.filter_map(|id| id.parse().ok()).collect()
    })
}

/// What `item` was before its last draw, if it still is what that made of it.
fn before_draw(connection: &Connection, item: &Item) -> Result<Option<Drawn>> {
    let now = (item.template, listed(&item.state.options));
    let row = connection.query_row(
        "SELECT old_item,old_options FROM item_last_draws
         WHERE instance=?1 AND new_item=?2 AND new_options=?3",
        params![item.db_id, now.0, now.1],
        |row| Ok((row.get(0)?, read_list(&row.get::<_, String>(1)?))),
    );
    row.optional()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionOutcome {
    Changed,
    /// The item is gone, was moved or is not what it was.
    BadItem,
    MissingCost,
}

impl Store {
    /// Takes the costs and changes the item, all or nothing.
    pub fn change_options(
        &mut self,
        owner: i32,
        change: &OptionChange<'_>,
    ) -> Result<OptionOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = change.item;
        let now = read_item(&tx, owner, item.db_id)?;
        if now.as_ref() != Some(item) || !item.position.container.is_bag() || item.amount != 1 {
            return Ok(OptionOutcome::BadItem);
        }
        for &(kinds, amount) in change.costs {
            let mut left = amount;
            for &kind in kinds.iter().filter(|&&kind| kind != item.template) {
                left = remove_up_to(&tx, owner, kind, left)?;
            }
            if left > 0 {
                return Ok(OptionOutcome::MissingCost);
            }
        }
        tx.execute(
            "UPDATE inventory_items SET item_id=?2 WHERE db_id=?1",
            params![item.db_id, change.template],
        )?;
        let mut state = ItemState {
            options: change.options.clone(),
            ..item.state.clone()
        };
        state.traits.unidentified = 0;
        write(&tx, item.db_id, &state)?;
        // A draw takes the place of the one before it, and any other change settles that.
        tx.execute(
            "DELETE FROM item_last_draws WHERE instance=?1",
            [item.db_id],
        )?;
        if change.returnable {
            tx.execute(
                "INSERT INTO item_last_draws(instance,old_item,old_options,new_item,new_options)
                 VALUES (?1,?2,?3,?4,?5)",
                params![
                    item.db_id,
                    item.template,
                    listed(&item.state.options),
                    change.template,
                    listed(&change.options)
                ],
            )?;
        }
        tx.commit()?;
        Ok(OptionOutcome::Changed)
    }

    /// What the item `id` of `owner` becomes when its last draw is taken back; `None` when there
    /// is none, or something else has changed it since.
    pub fn draw_to_take_back(&self, owner: i32, id: i64) -> Result<Option<Drawn>> {
        match read_item(&self.connection, owner, id)? {
            Some(item) => before_draw(&self.connection, &item),
            None => Ok(None),
        }
    }

    /// Takes the last draw of the item `id` in the bag back, once. Tokens and locks stay spent.
    pub fn take_back_draw(&mut self, owner: i32, id: i64) -> Result<Option<Drawn>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = read_item(&tx, owner, id)?;
        let in_bag = |item: &Item| item.position.container.is_bag();
        let Some(item) = item.filter(in_bag) else {
            return Ok(None);
        };
        let Some((old, options)) = before_draw(&tx, &item)? else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE inventory_items SET item_id=?2 WHERE db_id=?1",
            params![id, old],
        )?;
        let state = ItemState {
            options: options.clone(),
            ..item.state
        };
        write(&tx, id, &state)?;
        tx.execute("DELETE FROM item_last_draws WHERE instance=?1", [id])?;
        tx.commit()?;
        Ok(Some((old, options)))
    }
}

impl Store {
    /// Identifies items that are stored as unidentified: those in the bag and its extra pockets of
    /// character `owner`, or every one there is, also in mails. `make` tells what such an item
    /// starts with now; it stays unidentified where that is still the answer. All in one
    /// transaction; returns how many were identified.
    pub fn identify_items(
        &mut self,
        owner: Option<i32>,
        mut make: impl FnMut(u32) -> std::io::Result<Option<NewOptions>>,
    ) -> Result<usize> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let stored: Vec<(i64, u32)> = tx
            .prepare(&format!(
                "SELECT db_id,item_id FROM inventory_items JOIN item_traits ON instance=db_id
                     WHERE unidentified<>0 AND (?1 IS NULL OR character_id=?1 AND {IN_BAG})"
            ))?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        let mut identified = 0;
        for (id, item) in stored {
            let made = make(item).map_err(|error| Error::UserFunctionError(error.into()))?;
            if matches!(made, Some(NewOptions::Unidentified(_))) {
                continue;
            }
            let mut state = read(&tx, id)?;
            state.traits.unidentified = 0;
            if let Some(NewOptions::Drawn(options)) = made {
                state.options = options;
            }
            write(&tx, id, &state)?;
            identified += 1;
        }
        tx.commit()?;
        Ok(identified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Container;
    use tera_protocol::packets::C_CREATE_USER;

    const SWORD: u32 = 10;

    /// A bound +3 sword in slot 0 and scrolls: 2 of kind 20 in slot 1, 3 of 21 in slot 2.
    fn store() -> (Store, Item) {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("Alice", &user).unwrap());
        db.connection
            .execute_batch(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount,enchant,soulbound)
                 VALUES (1,10,0,0,1,3,1),(1,20,0,1,2,0,0),(1,21,0,2,3,0,0);",
            )
            .unwrap();
        let mut state = ItemState::default();
        state.traits.unidentified = 1;
        let id = db.items(1, Container::Inventory).unwrap()[0].db_id;
        assert!(db.set_item_state(1, id, &state).unwrap());
        let sword = db.item(1, id).unwrap().unwrap();
        (db, sword)
    }

    fn bag(db: &Store) -> Vec<(u32, u32)> {
        let items = db.items(1, Container::Inventory).unwrap();
        items
            .iter()
            .map(|item| (item.template, item.amount))
            .collect()
    }

    #[test]
    fn a_change_and_its_costs_are_one_step() {
        let (mut db, sword) = store();
        let change = |item, costs| OptionChange {
            item,
            template: 11,
            options: [vec![1, 2], vec![3, 4]],
            costs,
            returnable: false,
        };
        // Four scrolls of either kind, and then one that is missing: nothing is taken.
        let short: &[(&[u32], u32)] = &[(&[20, 21], 4), (&[22], 1)];
        let outcome = db.change_options(1, &change(&sword, short)).unwrap();
        assert_eq!(outcome, OptionOutcome::MissingCost);
        assert_eq!(bag(&db), [(SWORD, 1), (20, 2), (21, 3)]);
        assert_eq!(db.item(1, sword.db_id).unwrap().unwrap(), sword);

        let paid: &[(&[u32], u32)] = &[(&[20, 21], 4)];
        let outcome = db.change_options(1, &change(&sword, paid)).unwrap();
        assert_eq!(outcome, OptionOutcome::Changed);
        assert_eq!(bag(&db), [(11, 1), (21, 1)]);
        let changed = db.item(1, sword.db_id).unwrap().unwrap();
        assert_eq!((changed.enchant, changed.soulbound), (3, true));
        assert_eq!(changed.state.options, [[1, 2], [3, 4]]);
        assert_eq!(changed.state.traits.unidentified, 0);
        // The same request again was worked out for an item that is no more.
        let outcome = db.change_options(1, &change(&sword, &[])).unwrap();
        assert_eq!(outcome, OptionOutcome::BadItem);
    }

    #[test]
    fn a_draw_is_taken_back_once_unless_something_else_happened() {
        let (mut db, sword) = store();
        let old = [vec![5, 6], vec![7]];
        let known = ItemState {
            options: old.clone(),
            ..Default::default()
        };
        assert!(db.set_item_state(1, sword.db_id, &known).unwrap());
        let id = sword.db_id;
        let draw = |db: &mut Store, returnable| {
            let item = db.item(1, id).unwrap().unwrap();
            let change = OptionChange {
                item: &item,
                template: 11,
                options: [vec![1, 2], vec![]],
                costs: &[(&[20, 21], 1)],
                returnable,
            };
            assert_eq!(db.change_options(1, &change), Ok(OptionOutcome::Changed));
        };
        let of = |db: &Store| {
            let item = db.item(1, id).unwrap().unwrap();
            (item.template, item.state.options, item.enchant)
        };
        draw(&mut db, true);
        assert_eq!(db.draw_to_take_back(1, id), Ok(Some((SWORD, old.clone()))));
        // Nobody else, and only once; the scroll stays spent.
        assert_eq!(db.take_back_draw(2, id), Ok(None));
        assert_eq!(db.take_back_draw(1, id), Ok(Some((SWORD, old.clone()))));
        assert_eq!(of(&db), (SWORD, old.clone(), 3));
        assert_eq!(db.take_back_draw(1, id), Ok(None));
        assert_eq!(bag(&db), [(SWORD, 1), (20, 1), (21, 3)]);

        // Worn and taken off it stays, but the bank, a trade and any other change settle it.
        let settled = [
            (
                "UPDATE inventory_items SET container=14,slot=1 WHERE db_id=?1",
                true,
            ),
            (
                "UPDATE inventory_items SET container=101,slot=3 WHERE db_id=?1",
                true,
            ),
            (
                "UPDATE inventory_items SET container=108,slot=3 WHERE db_id=?1",
                true,
            ),
            (
                "UPDATE inventory_items SET container=100,slot=0 WHERE db_id=?1",
                false,
            ),
            (
                "UPDATE inventory_items SET character_id=0 WHERE db_id=?1",
                false,
            ),
            (
                "UPDATE item_options SET passivity=9 WHERE instance=?1 AND line=0",
                false,
            ),
            (
                "UPDATE inventory_items SET item_id=12 WHERE db_id=?1",
                false,
            ),
        ];
        for (sql, stays) in settled {
            db.connection
                .execute("UPDATE inventory_items SET item_id=10 WHERE db_id=?1", [id])
                .unwrap();
            assert!(db.set_item_state(1, id, &known).unwrap());
            draw(&mut db, true);
            db.connection.execute(sql, [id]).unwrap();
            db.connection
                .execute(
                    "UPDATE inventory_items SET character_id=1,container=0,slot=0 WHERE db_id=?1",
                    [id],
                )
                .unwrap();
            assert_eq!(db.take_back_draw(1, id).unwrap().is_some(), stays, "{sql}");
            db.grant_loot(1, 20, 1, 0).unwrap().unwrap();
        }
        // It is taken back in an extra pocket as well.
        draw(&mut db, true);
        let moved = "UPDATE inventory_items SET container=107,slot=5 WHERE db_id=?1";
        db.connection.execute(moved, [id]).unwrap();
        assert!(db.take_back_draw(1, id).unwrap().is_some());
        db.grant_loot(1, 20, 1, 0).unwrap().unwrap();
        // A choice of the player is no draw, and settles the one before it.
        draw(&mut db, true);
        draw(&mut db, false);
        assert_eq!(db.take_back_draw(1, id), Ok(None));
    }

    #[test]
    fn stored_items_are_identified_where_their_kind_is() {
        // Swords 10 in bag, pocket, equipment, bank and a mail, one of kind 11 and one of 12.
        let (mut db, _) = store();
        db.connection
            .execute_batch(
                "DELETE FROM inventory_items;
                 INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
                 VALUES (1,1,10,0,0,1),(2,1,10,101,0,1),(3,1,10,14,1,1),(4,1,10,100,0,1),
                        (5,1,10,102,0,1),(6,1,11,0,1,1),(7,1,12,0,2,1),(8,1,10,0,3,1);
                 INSERT INTO item_traits(instance,unidentified,extra_sets)
                 VALUES (1,1,0),(2,1,0),(3,1,0),(4,1,1),(5,1,0),(6,2,0),(7,1,0);",
            )
            .unwrap();
        let state = |db: &Store, id| db.item(1, id).unwrap().unwrap().state;
        let grades = |db: &Store| -> Vec<u32> {
            (1..=8)
                .map(|id| state(db, id).traits.unidentified)
                .collect()
        };
        let made = |item| {
            Ok(match item {
                10 => Some(NewOptions::Drawn([vec![1, 2], vec![3, 4]])),
                11 => Some(NewOptions::Unidentified(1)),
                _ => None,
            })
        };
        // A failure changes nothing, also not what came before it.
        let mut left = 2;
        let broken = db.identify_items(None, |item| {
            left -= 1;
            if left == 0 {
                return Err(std::io::Error::other("no randomness"));
            }
            made(item)
        });
        assert!(broken.is_err());
        assert_eq!(grades(&db), [1, 1, 1, 1, 1, 2, 1, 0]);

        // One character's bag and pocket; nobody else's.
        assert_eq!(db.identify_items(Some(2), made).unwrap(), 0);
        assert_eq!(db.identify_items(Some(1), made).unwrap(), 3);
        assert_eq!(grades(&db), [0, 0, 1, 1, 1, 2, 0, 0]);
        // Then everywhere. Other flags stay, and what was identified is not drawn again.
        assert_eq!(db.identify_items(None, made).unwrap(), 3);
        assert_eq!(grades(&db), [0, 0, 0, 0, 0, 2, 0, 0]);
        assert_eq!(state(&db, 5).options, [[1, 2], [3, 4]]);
        assert_eq!(state(&db, 4).traits.extra_sets, 1);
        for id in [7, 8] {
            assert!(state(&db, id).options.iter().all(Vec::is_empty), "{id}");
        }
        assert_eq!(db.identify_items(None, made).unwrap(), 0);
    }

    #[test]
    fn an_item_out_of_the_bag_does_not_change() {
        let (mut db, sword) = store();
        for sql in [
            "UPDATE inventory_items SET container=14, slot=1 WHERE slot=0",
            "UPDATE inventory_items SET container=100 WHERE container=14",
            "UPDATE inventory_items SET container=0, slot=9 WHERE container=100",
            "DELETE FROM inventory_items WHERE slot=9",
        ] {
            db.connection.execute(sql, []).unwrap();
            let change = OptionChange {
                item: &sword,
                template: SWORD,
                options: [vec![1], vec![2]],
                costs: &[(&[20], 1)],
                returnable: false,
            };
            let outcome = db.change_options(1, &change).unwrap();
            assert_eq!(outcome, OptionOutcome::BadItem, "{sql}");
            // The worn or stored item itself is refused too.
            if let Some(moved) = db.item(1, sword.db_id).unwrap()
                && moved.position.container != Container::Inventory
            {
                let change = OptionChange {
                    item: &moved,
                    ..change
                };
                let outcome = db.change_options(1, &change).unwrap();
                assert_eq!(outcome, OptionOutcome::BadItem, "{sql}");
            }
        }
        assert_eq!(bag(&db), [(20, 2), (21, 3)]);
    }
}
