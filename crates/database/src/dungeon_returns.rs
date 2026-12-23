// SPDX-License-Identifier: AGPL-3.0-only
//! Where characters that entered a dungeon through the matching window came from.

use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

use crate::Store;

/// Continent, position and heading.
pub type Place = (i32, [f32; 3], i16);

impl Store {
    /// Moves a character into the dungeon at `to` and remembers that it came from `from`.
    pub fn enter_dungeon(&mut self, owner: i32, to: Place, from: Place) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (zone, [x, y, z], heading) = from;
        tx.execute(
            "INSERT OR REPLACE INTO character_dungeon_returns
             (character_id,continent_id,zone_id,x,y,z,heading) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![owner, to.0, zone, x, y, z, heading],
        )?;
        let (zone, [x, y, z], heading) = to;
        tx.execute(
            "UPDATE characters SET zone_id=?2, x=?3, y=?4, z=?5, heading=?6 WHERE id=?1",
            params![owner, zone, x, y, z, heading],
        )?;
        tx.commit()
    }

    /// Moves a character out of the dungeon `continent`: back to where it entered from, otherwise
    /// to `exit`. Returns where it stands now, or `None` if neither is known; then it stays.
    /// Either way it knows no way back any more, also from other dungeons.
    pub fn leave_dungeon(
        &mut self,
        owner: i32,
        continent: i32,
        exit: Option<Place>,
    ) -> Result<Option<Place>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let back = tx
            .query_row(
                "SELECT zone_id,x,y,z,heading FROM character_dungeon_returns
                 WHERE character_id=?1 AND continent_id=?2",
                params![owner, continent],
                |row| {
                    let xyz = [row.get(1)?, row.get(2)?, row.get(3)?];
                    Ok((row.get(0)?, xyz, row.get(4)?))
                },
            )
            .optional()?;
        tx.execute(
            "DELETE FROM character_dungeon_returns WHERE character_id=?1",
            [owner],
        )?;
        let place = back.or(exit);
        if let Some((zone, [x, y, z], heading)) = place {
            tx.execute(
                "UPDATE characters SET zone_id=?2, x=?3, y=?4, z=?5, heading=?6 WHERE id=?1",
                params![owner, zone, x, y, z, heading],
            )?;
        }
        tx.commit()?;
        Ok(place)
    }
}
