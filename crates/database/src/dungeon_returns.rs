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

    pub fn forget_dungeon_return(&self, owner: i32) -> Result<()> {
        self.connection.execute(
            "DELETE FROM character_dungeon_returns WHERE character_id=?1",
            [owner],
        )?;
        Ok(())
    }

    /// Where a character entered the dungeon `continent` from. It is asked once: whoever
    /// leaves is out.
    pub fn take_dungeon_return(&self, owner: i32, continent: i32) -> Result<Option<Place>> {
        self.connection
            .query_row(
                "DELETE FROM character_dungeon_returns WHERE character_id=?1 AND continent_id=?2
                 RETURNING zone_id,x,y,z,heading",
                params![owner, continent],
                |row| {
                    let xyz = [row.get(1)?, row.get(2)?, row.get(3)?];
                    Ok((row.get(0)?, xyz, row.get(4)?))
                },
            )
            .optional()
    }
}
