// SPDX-License-Identifier: AGPL-3.0-only
//! Etchings: one item goes, and its effect stays on a piece of gear.
use super::{
    IN_BAG,
    changes::consume_inventory_item,
    state::{Etching, set_etching},
};
use crate::Store;
use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EtchOutcome {
    /// The bag does not hold the etching.
    Missing,
    /// The character neither wears the gear nor has it in the bag, or it is unidentified.
    BadGear,
    Etched,
}

impl Store {
    /// Uses up the etching `etching`, as item and instance, on the gear `gear` of kind `template`,
    /// worn or in the bag. It replaces an older one and lasts for `seconds`, or for good. Anything
    /// but [`EtchOutcome::Etched`] changes nothing.
    pub fn etch(
        &mut self,
        owner: i32,
        (item, instance): (u32, Option<i64>),
        (template, gear): (u32, i64),
        seconds: Option<u32>,
    ) -> Result<EtchOutcome> {
        let ends_at = seconds.map(|seconds| self.clock.now() + i64::from(seconds));
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !consume_inventory_item(&tx, owner, item, instance)? {
            return Ok(EtchOutcome::Missing);
        }
        let fits: bool = tx.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM inventory_items
                 WHERE character_id=?1 AND db_id=?2 AND item_id=?3 AND amount=1
                   AND ({IN_BAG} OR container=14)
                   AND NOT EXISTS (SELECT 1 FROM item_traits
                                   WHERE instance=db_id AND unidentified<>0))"
            ),
            params![owner, gear, template],
            |row| row.get(0),
        )?;
        if !fits {
            return Ok(EtchOutcome::BadGear);
        }
        set_etching(&tx, gear, Etching { item, ends_at })?;
        tx.commit()?;
        Ok(EtchOutcome::Etched)
    }

    /// Takes the etchings that have ended off everything `owner` has. `None` when there was
    /// none, otherwise whether one of the items is worn.
    pub fn end_etchings(&mut self, owner: i32) -> Result<Option<bool>> {
        const ENDED: &str = "FROM item_etchings JOIN inventory_items ON db_id=instance
             WHERE character_id=?1 AND ends_at<=server_time()";
        let worn: Option<bool> = self
            .connection
            .prepare_cached(&format!(
                "SELECT MAX(container=14) {ENDED} HAVING COUNT(*)>0"
            ))?
            .query_row([owner], |row| row.get(0))
            .optional()?;
        if worn.is_some() {
            self.connection.execute(
                &format!("DELETE FROM item_etchings WHERE instance IN (SELECT instance {ENDED})"),
                [owner],
            )?;
        }
        Ok(worn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Container, inventory::state::ItemState};
    use tera_protocol::packets::C_CREATE_USER;

    const SEAL: u32 = 500;
    const SWORD: u32 = 700;

    /// Alice with three etchings, and a sword in the bag; returns its instance.
    fn store() -> (Store, i64) {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.limit_stacks(|item| if item == SWORD { 1 } else { 10 })
            .unwrap();
        for name in ["Alice", "Boris"] {
            let user = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            assert!(db.create(name, &user).unwrap());
        }
        db.grant_loot(1, SEAL, 3, 0).unwrap().unwrap();
        db.grant_loot(1, SWORD, 1, 0).unwrap().unwrap();
        let bag = db.items(1, Container::Inventory).unwrap();
        let sword = bag.iter().find(|item| item.template == SWORD).unwrap();
        let id = sword.db_id;
        (db, id)
    }

    fn etching(db: &Store, id: i64) -> Option<Etching> {
        db.item(1, id).unwrap().unwrap().state.etching
    }

    #[test]
    fn an_etching_is_used_up_and_replaces_the_older_one() {
        let (mut db, sword) = store();
        let gear = (SWORD, sword);
        let seals = |db: &Store| db.amount_in_bag(1, SEAL).unwrap();
        let mut etch = |owner, seal, gear, time| db.etch(owner, seal, gear, time).unwrap();
        // Nothing is lost when it cannot be done.
        assert_eq!(etch(1, (SEAL + 1, None), gear, None), EtchOutcome::Missing);
        assert_eq!(
            etch(1, (SEAL, Some(9_999)), gear, None),
            EtchOutcome::Missing
        );
        assert_eq!(etch(2, (SEAL, None), gear, None), EtchOutcome::Missing);
        for bad in [(SWORD + 1, sword), (SWORD, 9_999)] {
            assert_eq!(etch(1, (SEAL, None), bad, None), EtchOutcome::BadGear);
        }
        assert_eq!((seals(&db), etching(&db, sword)), (3, None));

        let now = db.clock().now();
        assert_eq!(
            db.etch(1, (SEAL, None), gear, Some(60)).unwrap(),
            EtchOutcome::Etched
        );
        let first = etching(&db, sword).unwrap();
        assert_eq!(first.item, SEAL);
        assert!((now + 60..=now + 62).contains(&first.ends_at.unwrap()));
        assert_eq!(
            db.etch(1, (SEAL, None), gear, None).unwrap(),
            EtchOutcome::Etched
        );
        let lasting = Etching {
            item: SEAL,
            ends_at: None,
        };
        assert_eq!((seals(&db), etching(&db, sword)), (1, Some(lasting)));
        // It counts for the item, so such gear is never treated as any other of its kind.
        assert!(!db.item(1, sword).unwrap().unwrap().is_plain());
    }

    #[test]
    fn an_etching_ends_and_an_unidentified_item_takes_none() {
        let (mut db, sword) = store();
        db.etch(1, (SEAL, None), (SWORD, sword), Some(60)).unwrap();
        assert_eq!(db.end_etchings(1).unwrap(), None);
        db.connection
            .execute("UPDATE item_etchings SET ends_at=server_time()", [])
            .unwrap();
        // It does nothing from that moment on, also before it is taken off.
        assert_eq!(etching(&db, sword), None);
        assert_eq!(db.end_etchings(2).unwrap(), None);
        assert_eq!(db.end_etchings(1).unwrap(), Some(false));
        assert_eq!(db.end_etchings(1).unwrap(), None);

        let mut state = ItemState::default();
        state.traits.unidentified = 1;
        assert!(db.set_item_state(1, sword, &state).unwrap());
        let refused = db.etch(1, (SEAL, None), (SWORD, sword), None).unwrap();
        assert_eq!(refused, EtchOutcome::BadGear);
        assert_eq!(db.amount_in_bag(1, SEAL).unwrap(), 2);
    }
}
