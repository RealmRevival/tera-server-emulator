// SPDX-License-Identifier: AGPL-3.0-only
//! Transactional SQLite persistence for gameplay services: merchant settlements, item
//! evolution, gathering, crests, parcels, and item recovery.

use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

use crate::{
    Container, Store,
    inventory::{
        changes::{
            add_drop, add_item, apply_delta, change_balance, consume_inventory_item, remove_from,
            remove_items, remove_sale,
        },
        state::{MERGED, NO_CRYSTALS},
    },
    quest_progress::CharacterProgression,
};

pub struct SaleStack {
    pub db_id: i64,
    pub slot: u32,
    pub item: u32,
    pub amount: u32,
}

/// How a purchase in a token shop ended. Only `Bought` changes the bag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenPurchase {
    Bought,
    TooFewTokens,
    BagFull,
}

/// An item changing into another: the exact item and enchant it must have, and the cost.
pub struct ItemEvolution<'a> {
    pub item: u32,
    pub enchant: u32,
    pub result: u32,
    pub result_enchant: u32,
    pub price: i64,
    pub materials: &'a [(u32, u32)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvolveOutcome {
    Evolved,
    BadItem,
    NoMoney,
    NoMaterial,
}

/// One way to pay for a journey.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fare {
    Gold(i64),
    /// One piece of an item, or a certain stack of it.
    Item {
        item: u32,
        db_id: Option<i64>,
    },
    /// An item that must be in the bag and stays there.
    Pass(u32),
}

impl Store {
    pub fn progression(&self, owner: i32) -> Result<Option<CharacterProgression>> {
        self.connection
            .query_row(
                "SELECT level,exp,hp,mp,money FROM characters WHERE id=?1",
                [owner],
                |row| {
                    Ok(CharacterProgression {
                        level: row.get(0)?,
                        exp: row.get(1)?,
                        hp: row.get(2)?,
                        mp: row.get(3)?,
                        money: row.get(4)?,
                    })
                },
            )
            .optional()
    }

    pub fn save_progression(
        &mut self,
        owner: i32,
        progression: CharacterProgression,
    ) -> Result<bool> {
        let updated = self.connection.execute(
            "UPDATE characters SET level=?1,exp=?2,hp=?3,mp=?4,money=?5 WHERE id=?6",
            params![
                progression.level,
                progression.exp,
                progression.hp,
                progression.mp,
                progression.money,
                owner
            ],
        )?;
        Ok(updated > 0)
    }

    pub fn save_vitals(&self, owner: i32, hp: i64, mp: i32) -> Result<()> {
        self.connection.execute(
            "UPDATE characters SET hp=?1,mp=?2 WHERE id=?3",
            params![hp, mp, owner],
        )?;
        Ok(())
    }

    pub fn grant_loot(
        &mut self,
        owner: i32,
        item_id: u32,
        amount: u32,
        gold_item_id: u32,
    ) -> Result<Option<i64>> {
        self.grant(owner, (item_id, amount), gold_item_id, false)
    }

    /// [`Self::grant_loot`] for what a monster dropped.
    pub fn grant_drop(
        &mut self,
        owner: i32,
        item_id: u32,
        amount: u32,
        gold_item_id: u32,
    ) -> Result<Option<i64>> {
        self.grant(owner, (item_id, amount), gold_item_id, true)
    }

    fn grant(
        &mut self,
        owner: i32,
        (item_id, amount): (u32, u32),
        gold_item_id: u32,
        dropped: bool,
    ) -> Result<Option<i64>> {
        if amount == 0 {
            return Ok(None);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let balance = if item_id == gold_item_id {
            let Some(balance) = change_balance(&tx, owner, i64::from(amount))? else {
                return Ok(None);
            };
            balance
        } else {
            let added = if dropped {
                add_drop(&tx, owner, item_id, amount)?
            } else {
                add_item(&tx, owner, item_id, amount)?
            };
            if !added {
                return Ok(None);
            }
            tx.query_row("SELECT money FROM characters WHERE id=?1", [owner], |row| {
                row.get(0)
            })?
        };
        tx.commit()?;
        Ok(Some(balance))
    }

    pub fn active_crests(&self, owner: i32) -> Result<Vec<i32>> {
        let mut query = self.connection.prepare_cached(
            "SELECT crest_id FROM character_active_crests WHERE character_id=?1 ORDER BY crest_id",
        )?;
        query.query_map([owner], |row| row.get(0))?.collect()
    }

    pub fn set_crest(&self, owner: i32, crest_id: i32, enable: bool) -> Result<()> {
        if enable {
            self.connection.execute(
                "INSERT OR IGNORE INTO character_active_crests (character_id, crest_id) VALUES (?1, ?2)",
                params![owner, crest_id],
            )?;
        } else {
            self.connection.execute(
                "DELETE FROM character_active_crests WHERE character_id=?1 AND crest_id=?2",
                params![owner, crest_id],
            )?;
        }
        Ok(())
    }

    pub fn replace_crests(&mut self, owner: i32, crests: &[i32]) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM character_active_crests WHERE character_id=?1",
            [owner],
        )?;
        for &crest_id in crests {
            if crest_id > 0 {
                tx.execute(
                    "INSERT OR IGNORE INTO character_active_crests (character_id, crest_id) VALUES (?1, ?2)",
                    params![owner, crest_id],
                )?;
            }
        }
        tx.commit()
    }

    pub fn commit_storefront(
        &mut self,
        owner: i32,
        purchases: &[(u32, u32)],
        sales: &[SaleStack],
        money_delta: i64,
    ) -> Result<bool> {
        if purchases.is_empty() && sales.is_empty() {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if change_balance(&tx, owner, money_delta)?.is_none() {
            return Ok(false);
        }
        for sale in sales {
            if !remove_sale(
                &tx,
                owner,
                sale.db_id,
                sale.item,
                sale.amount,
                Some(sale.slot),
            )? {
                return Ok(false);
            }
        }
        for &(item, amount) in purchases {
            if !add_item(&tx, owner, item, amount)? {
                return Ok(false);
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// Pays `cost` copies of `token` from the bag and then the extra pocket, over as many stacks
    /// as it takes, for `goods` (items with their amounts). All or nothing; bag slots the tokens
    /// leave free count as free.
    pub fn buy_with_tokens(
        &mut self,
        owner: i32,
        token: u32,
        cost: u32,
        goods: &[(u32, u32)],
    ) -> Result<TokenPurchase> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let unpaid = remove_from(&tx, owner, Container::Inventory, token, cost)?;
        if cost == 0 || remove_from(&tx, owner, Container::Pocket, token, unpaid)? > 0 {
            return Ok(TokenPurchase::TooFewTokens);
        }
        for &(item, amount) in goods {
            if !add_item(&tx, owner, item, amount)? {
                return Ok(TokenPurchase::BagFull);
            }
        }
        tx.commit()?;
        Ok(TokenPurchase::Bought)
    }

    /// Apply inventory deltas and currency together, or roll back the entire exchange.
    pub fn exchange(
        &mut self,
        owner: i32,
        changes: &[(u32, i32)],
        money_delta: i64,
    ) -> Result<Option<i64>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(balance) = change_balance(&tx, owner, money_delta)? else {
            return Ok(None);
        };
        for &(item, amount) in changes {
            if !apply_delta(&tx, owner, item, amount)? {
                return Ok(None);
            }
        }
        tx.commit()?;
        Ok(Some(balance))
    }

    /// Sell an exact, unenchanted inventory stack, bound or not.
    pub fn sell_inventory(
        &mut self,
        owner: i32,
        db_id: i64,
        item: u32,
        amount: u32,
        proceeds: i64,
    ) -> Result<Option<i64>> {
        if amount == 0 || proceeds <= 0 {
            return Ok(None);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !remove_sale(&tx, owner, db_id, item, amount, None)? {
            return Ok(None);
        }
        let Some(balance) = change_balance(&tx, owner, proceeds)? else {
            return Ok(None);
        };
        tx.commit()?;
        Ok(Some(balance))
    }

    /// Turns the item `db_id` into the result of `change` for its price and materials, all in
    /// one transaction. The item keeps its slot, binding, wear and both option sets; merged
    /// options are lost. An item that is damaged or holds a crystal cannot change.
    pub fn evolve_item(
        &mut self,
        owner: i32,
        db_id: i64,
        change: &ItemEvolution<'_>,
    ) -> Result<EvolveOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // The item changes first, so a material of the same kind never consumes it.
        let changed = tx.execute(
            &format!(
                "UPDATE inventory_items SET item_id=?5, enchant=?6
                 WHERE character_id=?1 AND db_id=?2 AND item_id=?3 AND enchant=?4
                   AND container IN (0,14) AND amount=1 AND {NO_CRYSTALS}
                   AND NOT EXISTS (SELECT 1 FROM item_upgrades
                                   WHERE instance=db_id AND damaged<>0)"
            ),
            params![
                owner,
                db_id,
                change.item,
                change.enchant,
                change.result,
                change.result_enchant
            ],
        )?;
        if changed == 0 {
            return Ok(EvolveOutcome::BadItem);
        }
        // The result is a new item: what failed attempts gathered is gone.
        tx.execute("DELETE FROM item_upgrades WHERE instance=?1", [db_id])?;
        tx.execute(
            "DELETE FROM item_options WHERE instance=?1 AND set_index=?2",
            params![db_id, MERGED as u32],
        )?;
        if change.price < 0 || change_balance(&tx, owner, -change.price)?.is_none() {
            return Ok(EvolveOutcome::NoMoney);
        }
        for &(material, amount) in change.materials {
            if amount == 0 || !remove_items(&tx, owner, material, amount)? {
                return Ok(EvolveOutcome::NoMaterial);
            }
        }
        tx.commit()?;
        Ok(EvolveOutcome::Evolved)
    }

    /// Consume an exact potion stack and persist both pools atomically.
    pub fn consume_healing_item(
        &mut self,
        owner: i32,
        item: u32,
        db_id: Option<i64>,
        hp: i64,
        mp: i32,
    ) -> Result<bool> {
        if hp <= 0 || mp < 0 {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !consume_inventory_item(&tx, owner, item, db_id)?
            || tx.execute(
                "UPDATE characters SET hp=?2,mp=?3 WHERE id=?1",
                params![owner, hp, mp],
            )? != 1
        {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// `(continent, entries)` a character used on `day` (days since 1970), per dungeon.
    pub fn dungeon_entries(&self, owner: i32, day: i64) -> Result<Vec<(i32, u32)>> {
        let mut query = self.connection.prepare_cached(
            "SELECT continent_id,entries FROM character_dungeon_entries
             WHERE character_id=?1 AND day=?2",
        )?;
        query
            .query_map(params![owner, day], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Counts an entry into `continent` on `day`, starting over on a new day; returns the
    /// day's entries, or `None` when `limit` (non-zero) is already used up.
    pub fn record_dungeon_entry(
        &mut self,
        owner: i32,
        continent: i32,
        day: i64,
        limit: u32,
    ) -> Result<Option<u32>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let used: u32 = tx
            .query_row(
                "SELECT entries FROM character_dungeon_entries
                 WHERE character_id=?1 AND continent_id=?2 AND day=?3",
                params![owner, continent, day],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0);
        if limit > 0 && used >= limit {
            return Ok(None);
        }
        tx.execute(
            "INSERT INTO character_dungeon_entries (character_id,continent_id,day,entries)
             VALUES (?1,?2,?3,?4)
             ON CONFLICT(character_id,continent_id) DO UPDATE SET day=?3, entries=?4",
            params![owner, continent, day, used + 1],
        )?;
        tx.commit()?;
        Ok(Some(used + 1))
    }

    /// Forgets every dungeon entry of a character (`C_RESET_ALL_DUNGEON`).
    pub fn reset_dungeon_entries(&self, owner: i32) -> Result<()> {
        self.connection.execute(
            "DELETE FROM character_dungeon_entries WHERE character_id=?1",
            [owner],
        )?;
        Ok(())
    }

    /// How often a character cleared each dungeon, by continent.
    pub fn dungeon_clears(&self, owner: i32) -> Result<Vec<(i32, u32)>> {
        let mut query = self.connection.prepare_cached(
            "SELECT continent_id,clears FROM character_dungeon_clears WHERE character_id=?1",
        )?;
        query
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Counts a clear of `continent`; returns the character's clears of it.
    pub fn record_dungeon_clear(&self, owner: i32, continent: i32) -> Result<u32> {
        self.connection.query_row(
            "INSERT INTO character_dungeon_clears (character_id,continent_id,clears)
             VALUES (?1,?2,1)
             ON CONFLICT(character_id,continent_id) DO UPDATE SET clears=clears+1
             RETURNING clears",
            params![owner, continent],
            |row| row.get(0),
        )
    }

    /// Saves where a journey ends and takes the first of `fares` the character can pay, both or
    /// neither; no fares at all make it free. Returns whether the character may leave.
    pub fn depart(
        &mut self,
        owner: i32,
        (zone, xyz): (i32, [f32; 3]),
        heading: i16,
        fares: &[Fare],
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut paid = fares.is_empty();
        for fare in fares {
            paid = match *fare {
                Fare::Gold(price) => price >= 0 && change_balance(&tx, owner, -price)?.is_some(),
                Fare::Item { item, db_id } => consume_inventory_item(&tx, owner, item, db_id)?,
                Fare::Pass(item) => tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM inventory_items
                     WHERE character_id=?1 AND container=0 AND item_id=?2)",
                    params![owner, item],
                    |row| row.get(0),
                )?,
            };
            if paid {
                break;
            }
        }
        if !paid
            || tx.execute(
                "UPDATE characters SET zone_id=?2,x=?3,y=?4,z=?5,heading=?6 WHERE id=?1",
                params![owner, zone, xyz[0], xyz[1], xyz[2], heading],
            )? != 1
        {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    /// The positions a character saved for `C_TELEPORT_TO_POS`, in list order.
    pub fn teleport_positions(&self, owner: i32) -> Result<Vec<SavedPosition>> {
        let mut query = self.connection.prepare_cached(
            "SELECT zone_id,x,y,z,name FROM character_teleport_positions
             WHERE character_id=?1 ORDER BY slot",
        )?;
        query
            .query_map([owner], |row| {
                Ok(SavedPosition {
                    zone: row.get(0)?,
                    xyz: [row.get(1)?, row.get(2)?, row.get(3)?],
                    name: row.get(4)?,
                })
            })?
            .collect()
    }

    /// Appends a saved position; `false` when the list already holds `limit` entries.
    pub fn add_teleport_position(
        &mut self,
        owner: i32,
        position: &SavedPosition,
        limit: usize,
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row(
            "SELECT COUNT(*) FROM character_teleport_positions WHERE character_id=?1",
            [owner],
            |row| row.get(0),
        )?;
        if count as usize >= limit {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO character_teleport_positions (character_id,slot,zone_id,x,y,z,name)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                owner,
                count,
                position.zone,
                position.xyz[0],
                position.xyz[1],
                position.xyz[2],
                position.name
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// Removes the saved position at `index` and closes the gap.
    pub fn delete_teleport_position(&mut self, owner: i32, index: i32) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "DELETE FROM character_teleport_positions WHERE character_id=?1 AND slot=?2",
            params![owner, index],
        )? != 1
        {
            return Ok(false);
        }
        tx.execute(
            "UPDATE character_teleport_positions SET slot=slot-1
             WHERE character_id=?1 AND slot>?2",
            params![owner, index],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn gathering_cooldowns(&self, owner: i32) -> Result<Vec<(i32, i64)>> {
        let mut query = self.connection.prepare_cached(
            "SELECT node_id,ready_at FROM character_gathering WHERE character_id=?1 ORDER BY node_id",
        )?;
        query
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Claim a gathering node and grant its reward in the same transaction.
    /// The caller supplies authoritative server time and a catalog-defined delay.
    pub fn harvest(
        &mut self,
        owner: i32,
        node: i32,
        item: u32,
        quantity: u32,
        now_ms: i64,
        respawn_ms: i64,
    ) -> Result<bool> {
        let Some(ready) = now_ms.checked_add(respawn_ms).filter(|_| respawn_ms > 0) else {
            return Ok(false);
        };
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "INSERT INTO character_gathering (character_id,node_id,ready_at) VALUES (?1,?2,?3)
             ON CONFLICT(character_id,node_id) DO UPDATE SET ready_at=?3 WHERE ready_at<=?4",
            params![owner, node, ready, now_ms],
        )? != 1
            || !add_item(&tx, owner, item, quantity)?
        {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests;

/// A position saved in the teleport list.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedPosition {
    pub zone: i32,
    pub xyz: [f32; 3],
    pub name: String,
}
