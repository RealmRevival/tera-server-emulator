// SPDX-License-Identifier: AGPL-3.0-only
//! Glyphs of a character: the active ones, those that items have taught it, and extra points.
//! What it knows by its level is not stored. The rules are with the catalog.

use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};

use crate::{Store, inventory::changes::consume_inventory_item};

/// The glyphs of a character as they lie in the store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Crests {
    pub active: Vec<i32>,
    /// Those that items have taught it.
    pub learned: Vec<i32>,
    /// Points beyond those of its level.
    pub extra_points: i32,
}

fn save_active(tx: &Transaction<'_>, owner: i32, active: &[i32]) -> Result<()> {
    tx.prepare_cached("DELETE FROM character_active_crests WHERE character_id=?1")?
        .execute([owner])?;
    let mut insert = tx.prepare_cached(
        "INSERT OR IGNORE INTO character_active_crests (character_id,crest_id) VALUES (?1,?2)",
    )?;
    for crest in active {
        insert.execute(params![owner, crest])?;
    }
    Ok(())
}

impl Store {
    pub fn crests(&self, owner: i32) -> Result<Crests> {
        let list = |query: &str| -> Result<Vec<i32>> {
            let mut query = self.connection.prepare_cached(query)?;
            query.query_map([owner], |row| row.get(0))?.collect()
        };
        let points = self
            .connection
            .prepare_cached("SELECT points FROM character_crest_points WHERE character_id=?1")?
            .query_row([owner], |row| row.get(0))
            .optional()?;
        Ok(Crests {
            active: list(
                "SELECT crest_id FROM character_active_crests WHERE character_id=?1
                 ORDER BY crest_id",
            )?,
            learned: list(
                "SELECT crest_id FROM character_learned_crests WHERE character_id=?1
                 ORDER BY crest_id",
            )?,
            extra_points: points.unwrap_or(0),
        })
    }

    /// Makes `active` the active glyphs of `owner`.
    pub fn activate_crests(&mut self, owner: i32, active: &[i32]) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        save_active(&tx, owner, active)?;
        tx.commit()
    }

    /// Makes `crests` the glyphs of `owner`. With `item`, as template and instance, it uses one
    /// up for them; `false`, with nothing changed, when there is none.
    pub fn learn_crests(
        &mut self,
        owner: i32,
        item: Option<(u32, Option<i64>)>,
        crests: &Crests,
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some((item, instance)) = item
            && !consume_inventory_item(&tx, owner, item, instance)?
        {
            return Ok(false);
        }
        save_active(&tx, owner, &crests.active)?;
        tx.execute(
            "DELETE FROM character_learned_crests WHERE character_id=?1",
            [owner],
        )?;
        for crest in &crests.learned {
            tx.execute(
                "INSERT OR IGNORE INTO character_learned_crests (character_id,crest_id)
                 VALUES (?1,?2)",
                params![owner, crest],
            )?;
        }
        tx.execute(
            "INSERT INTO character_crest_points (character_id,points) VALUES (?1,?2)
             ON CONFLICT(character_id) DO UPDATE SET points=excluded.points",
            params![owner, crests.extra_points],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_glyph_and_the_item_that_teaches_it_change_hands_together() {
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        let hero = tera_protocol::packets::C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        store.create("first", &hero).unwrap();
        store
            .connection
            .execute(
                "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount)
                 VALUES (900,1,90110,0,30,1)",
                [],
            )
            .unwrap();
        assert_eq!(store.crests(1).unwrap(), Crests::default());
        let taught = Crests {
            active: vec![100, 110],
            learned: vec![110],
            extra_points: 5,
        };
        let item = Some((90_110, Some(900)));
        assert!(store.learn_crests(1, item, &taught).unwrap());
        assert_eq!(store.crests(1).unwrap(), taught);
        // The item is gone, so the second time changes nothing.
        let more = Crests {
            learned: vec![110, 120],
            ..Default::default()
        };
        assert!(!store.learn_crests(1, item, &more).unwrap());
        assert_eq!(store.crests(1).unwrap(), taught);
        store.activate_crests(1, &[]).unwrap();
        assert_eq!(store.crests(1).unwrap().learned, [110]);
        assert!(store.learn_crests(1, None, &Crests::default()).unwrap());
        assert_eq!(store.crests(1).unwrap(), Crests::default());
    }
}
