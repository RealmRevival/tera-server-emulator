// SPDX-License-Identifier: AGPL-3.0-only
//! Dyes: one item goes, and its colour stays on a piece of gear or a costume.
use super::{
    IN_BAG,
    changes::consume_inventory_item,
    state::{Dye, set_dye},
};
use crate::{Store, looks::Voucher};
use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DyeOutcome {
    Dyed,
    /// The bag does not hold the dye, or the character neither wears the piece nor has it there.
    Missing,
    SameColour,
    /// The piece is dyed for good, and this dye would not last.
    Lasting,
}

impl Store {
    /// Gives the piece `piece` of kind `template`, worn or in the bag, the colour `colour` for
    /// `seconds`, or for good, and uses up the dye. Anything but [`DyeOutcome::Dyed`] changes
    /// nothing.
    pub fn dye(
        &mut self,
        owner: i32,
        dye: Voucher,
        (template, piece): (u32, i64),
        colour: u32,
        seconds: Option<u32>,
    ) -> Result<DyeOutcome> {
        let began = self.clock.now();
        let ends_at = seconds.map(|seconds| began + i64::from(seconds));
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let worn: Option<(Option<u32>, Option<i64>)> = tx
            .query_row(
                &format!(
                    "SELECT d.colour,d.ends_at FROM inventory_items LEFT JOIN item_dyes d
                        ON d.instance=db_id AND (d.ends_at IS NULL OR d.ends_at>server_time())
                     WHERE character_id=?1 AND db_id=?2 AND item_id=?3 AND amount=1
                       AND ({IN_BAG} OR container=14)"
                ),
                params![owner, piece, template],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((before, before_ends)) = worn else {
            return Ok(DyeOutcome::Missing);
        };
        if before == Some(colour) {
            return Ok(DyeOutcome::SameColour);
        }
        if before.is_some() && before_ends.is_none() && ends_at.is_some() {
            return Ok(DyeOutcome::Lasting);
        }
        if !consume_inventory_item(&tx, owner, dye.item, dye.instance)? {
            return Ok(DyeOutcome::Missing);
        }
        let dye = Dye {
            colour,
            began,
            ends_at,
        };
        set_dye(&tx, piece, dye)?;
        tx.commit()?;
        Ok(DyeOutcome::Dyed)
    }

    /// Takes the dyes that have ended off everything `owner` has. Returns the kinds of the
    /// pieces, and whether the character wears them.
    pub fn end_dyes(&mut self, owner: i32) -> Result<Vec<(u32, bool)>> {
        const ENDED: &str = "FROM item_dyes JOIN inventory_items ON db_id=instance
             WHERE character_id=?1 AND ends_at<=server_time()";
        let ended: Vec<(u32, bool)> = self
            .connection
            .prepare_cached(&format!(
                "SELECT item_id,container=14 {ENDED} ORDER BY db_id"
            ))?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        if !ended.is_empty() {
            self.connection.execute(
                &format!("DELETE FROM item_dyes WHERE instance IN (SELECT instance {ENDED})"),
                [owner],
            )?;
        }
        Ok(ended)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_protocol::packets::C_CREATE_USER;

    const RED: Voucher = Voucher {
        item: 201,
        instance: None,
    };
    const COSTUME: u32 = 500;

    /// Alice with three dyes and a costume; returns its instance.
    fn store() -> (Store, i64) {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        for name in ["Alice", "Boris"] {
            let character = C_CREATE_USER {
                Name: name.into(),
                ..Default::default()
            };
            db.create(name, &character).unwrap();
        }
        db.exchange(1, &[(RED.item, 3), (COSTUME, 1)], 0)
            .unwrap()
            .unwrap();
        let bag = db.items(1, crate::Container::Inventory).unwrap();
        let costume = bag.iter().find(|item| item.template == COSTUME).unwrap();
        (db, costume.db_id)
    }

    fn colour(db: &Store, id: i64) -> Option<u32> {
        let item = db.item(1, id).unwrap().unwrap();
        item.state.dye.map(|dye| dye.colour)
    }

    #[test]
    fn a_dye_ends_and_one_for_good_gives_way_only_to_another() {
        let (mut db, id) = store();
        let hour = Some(3_600);
        let dye = |db: &mut Store, owner, colour, time| {
            db.dye(owner, RED, (COSTUME, id), colour, time).unwrap()
        };
        assert_eq!(dye(&mut db, 2, 7, hour), DyeOutcome::Missing);
        assert_eq!(dye(&mut db, 1, 7, hour), DyeOutcome::Dyed);
        assert_eq!(dye(&mut db, 1, 7, hour), DyeOutcome::SameColour);
        assert_eq!(colour(&db, id), Some(7));
        assert!(db.end_dyes(1).unwrap().is_empty());
        let later = db.clock().now() + 3_600;
        db.clock().set(later);
        assert_eq!(colour(&db, id), None);
        assert_eq!(db.end_dyes(2).unwrap(), []);
        assert_eq!(db.end_dyes(1).unwrap(), [(COSTUME, false)]);
        assert!(db.end_dyes(1).unwrap().is_empty());

        assert_eq!(dye(&mut db, 1, 8, None), DyeOutcome::Dyed);
        assert_eq!(dye(&mut db, 1, 9, hour), DyeOutcome::Lasting);
        assert_eq!(dye(&mut db, 1, 9, None), DyeOutcome::Dyed);
        assert_eq!(
            dye(&mut db, 1, 10, None),
            DyeOutcome::Missing,
            "no dye left"
        );
        assert_eq!(colour(&db, id), Some(9));
    }
}
