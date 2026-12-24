// SPDX-License-Identifier: AGPL-3.0-only
//! Character-local inventory services. A rejected operation rolls back its fee.
use super::{Container, Item, Store, changes, expansion, state::plain};
use rusqlite::{Result, Transaction, TransactionBehavior, params};
use std::collections::{BTreeMap, HashSet};

/// What came of buying an extra pocket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PocketOutcome {
    /// The slots of the new pocket.
    Opened(u32),
    /// There are no more to buy.
    Limit,
    CannotPay,
}

/// Gives `owner` the next extra pocket; `None` when it has them all.
fn add_pocket(tx: &Transaction<'_>, owner: i32, earned: bool) -> Result<Option<Container>> {
    let next: i32 = tx.query_row(
        "SELECT COALESCE(MAX(pocket),0)+1 FROM bag_pockets WHERE owner=?1",
        [owner],
        |row| row.get(0),
    )?;
    let Some(pocket) = Container::bag(next) else {
        return Ok(None);
    };
    tx.execute(
        "INSERT INTO bag_pockets(owner,pocket,earned) VALUES (?1,?2,?3)",
        params![owner, next, earned],
    )?;
    Ok(Some(pocket))
}

/// Opens the pocket that a character earns once. `false` when it has it already.
pub(crate) fn earn_pocket(tx: &Transaction<'_>, owner: i32) -> Result<bool> {
    let earned: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM bag_pockets WHERE owner=?1 AND earned)",
        [owner],
        |row| row.get(0),
    )?;
    Ok(!earned && add_pocket(tx, owner, true)?.is_some())
}

impl Store {
    fn paid_change(
        &mut self,
        owner: i32,
        cost: i64,
        change: impl FnOnce(&Transaction<'_>) -> Result<bool>,
    ) -> Result<bool> {
        if cost < 0 {
            return Ok(false);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if changes::change_balance(&tx, owner, -cost)?.is_none() || !change(&tx)? {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn convert_stack(
        &mut self,
        owner: i32,
        item: &Item,
        required: u32,
        output: u32,
        amount: u32,
        cost: i64,
    ) -> Result<bool> {
        if !item.position.container.is_bag() || item.template == output || !item.is_plain() {
            return Ok(false);
        }
        self.paid_change(owner, cost, |tx| {
            let valid: bool = tx.query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM inventory_items WHERE character_id=?1 AND db_id=?2
                AND item_id=?3 AND slot=?4 AND {})",
                    plain()
                ),
                params![owner, item.db_id, item.template, item.position.slot],
                |row| row.get(0),
            )?;
            Ok(valid
                && changes::remove_stack(tx, owner, item.db_id, item.amount, required)?
                && changes::add_item(tx, owner, output, amount)?)
        })
    }

    /// The extra pockets of a character: the number of each and its filter.
    pub fn pockets(&self, owner: i32) -> Result<Vec<(i32, u32)>> {
        self.connection
            .prepare_cached("SELECT pocket,filter FROM bag_pockets WHERE owner=?1 ORDER BY pocket")?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    pub(crate) fn has_pocket(&self, owner: i32, pocket: Container) -> Result<bool> {
        self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM bag_pockets WHERE owner=?1 AND pocket=?2)",
            params![owner, pocket.bag_number()],
            |row| row.get(0),
        )
    }

    /// Calls an extra pocket of `owner` by `name`, for `cost`. `None` when there is no such pocket,
    /// `false` without the money.
    pub fn name_pocket(
        &mut self,
        owner: i32,
        pocket: i32,
        name: &str,
        cost: i64,
    ) -> Result<Option<bool>> {
        let bag = Container::bag(pocket).filter(|bag| bag.is_pocket());
        let Some(bag) = bag else {
            return Ok(None);
        };
        if !self.has_pocket(owner, bag)? {
            return Ok(None);
        }
        let paid = self.paid_change(owner, cost, |tx| {
            tx.execute(
                "INSERT INTO pocket_names VALUES (?1,?2,?3)
                 ON CONFLICT(owner,pocket) DO UPDATE SET name=excluded.name",
                params![owner, pocket, name],
            )?;
            Ok(true)
        })?;
        Ok(Some(paid))
    }

    /// The pockets that `owner` has named.
    pub fn pocket_names(&self, owner: i32) -> Result<Vec<(i32, String)>> {
        self.connection
            .prepare_cached("SELECT pocket,name FROM pocket_names WHERE owner=?1 ORDER BY pocket")?
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Opens one more extra pocket for any one of the `tickets`; `prices` says how many the first,
    /// the second and so on cost. The earned one does not count.
    pub fn buy_pocket(
        &mut self,
        owner: i32,
        tickets: &[u32],
        prices: &[u32],
    ) -> Result<PocketOutcome> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let bought: usize = tx.query_row(
            "SELECT COUNT(*) FROM bag_pockets WHERE owner=?1 AND NOT earned",
            [owner],
            |row| row.get(0),
        )?;
        let Some(&price) = prices.get(bought) else {
            return Ok(PocketOutcome::Limit);
        };
        let mut paid = false;
        for &ticket in tickets {
            // A kind that does not reach is not touched.
            if !paid && changes::copies(&tx, owner, ticket)? >= u64::from(price) {
                paid = changes::remove_items(&tx, owner, ticket, price)?;
            }
        }
        if !paid {
            return Ok(PocketOutcome::CannotPay);
        }
        let Some(pocket) = add_pocket(&tx, owner, false)? else {
            return Ok(PocketOutcome::Limit);
        };
        let slots = expansion::slots(&tx, owner, pocket)?;
        tx.commit()?;
        Ok(PocketOutcome::Opened(slots))
    }

    /// [`earn_pocket`] for a character that accomplished `achievement` before it opened one.
    pub fn settle_pocket(&mut self, owner: i32, achievement: i32) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let accomplished: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM character_achievements
                           WHERE character_id=?1 AND achievement_id=?2)",
            params![owner, achievement],
            |row| row.get(0),
        )?;
        let opened = accomplished && earn_pocket(&tx, owner)?;
        tx.commit()?;
        Ok(opened)
    }

    /// Says which items `pocket` asks for from now on. `false` when there is no such pocket.
    pub fn set_pocket_filter(&self, owner: i32, pocket: i32, filter: u32) -> Result<bool> {
        Ok(self.connection.execute(
            "UPDATE bag_pockets SET filter=?3 WHERE owner=?1 AND pocket=?2",
            params![owner, pocket, filter],
        )? == 1)
    }

    pub fn set_binding(&mut self, owner: i32, item: &Item, bound: bool, cost: i64) -> Result<bool> {
        self.paid_change(owner,cost,|tx|Ok(tx.execute(
            "UPDATE inventory_items SET soulbound=?4 WHERE character_id=?1 AND db_id=?2 AND item_id=?3
             AND amount=1 AND container=?6 AND soulbound<>?4 AND slot=?5",
            params![owner,item.db_id,item.template,bound,item.position.slot,item.position.container as u32])?==1))
    }

    /// Gets a character up with `hp` and `mp`, while what it wears loses `points`, for a `price`:
    /// all of it or nothing. False when it has too little money.
    pub fn revive(
        &mut self,
        owner: i32,
        (hp, mp): (i64, i32),
        points: u32,
        price: i64,
    ) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if price > 0 && changes::change_balance(&tx, owner, -price)?.is_none() {
            return Ok(false);
        }
        tx.execute(
            "UPDATE characters SET hp=?2,mp=?3 WHERE id=?1",
            params![owner, hp, mp],
        )?;
        if points > 0 {
            tx.execute(
                "INSERT INTO equipment_wear(instance,wear) SELECT db_id,?2 FROM inventory_items
                WHERE character_id=?1 AND container=14 AND amount=1
                ON CONFLICT(instance) DO UPDATE SET wear=min(100,wear+excluded.wear)",
                params![owner, points.min(100)],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn repair_item(&mut self, owner: i32, item: &Item, rate: i64) -> Result<bool> {
        let Some(cost) = rate.checked_mul(item.wear.into()) else {
            return Ok(false);
        };
        self.paid_change(owner,cost,|tx|Ok(tx.execute("DELETE FROM equipment_wear WHERE instance=?2 AND wear=?3
            AND EXISTS(SELECT 1 FROM inventory_items WHERE character_id=?1 AND db_id=?2 AND container=?5 AND slot=?4 AND amount=1)",
            params![owner,item.db_id,item.wear,item.position.slot,item.position.container as u32])?==1))
    }

    /// Moves belts and brooches that were stored in each other's slot, worn or in a preset, to
    /// the slot `slot_of` gives their template. An item whose slot is taken by one that belongs
    /// there stays where it is. A preset forgets a belt or brooch that no longer exists, which
    /// would hold the slot of another.
    pub fn correct_worn_slots(
        &mut self,
        owner: i32,
        slot_of: impl Fn(u32) -> Option<u32>,
    ) -> Result<()> {
        const BELT: u32 = 19;
        const BROOCH: u32 = 20;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "DELETE FROM equipment_presets WHERE owner=?1 AND slot IN (?2,?3)
             AND instance NOT IN (SELECT db_id FROM inventory_items)",
            params![owner, BELT, BROOCH],
        )?;
        // Worn items count as preset 0, which no saved preset uses.
        let stored = tx
            .prepare(
                "SELECT 0,db_id,item_id,slot FROM inventory_items
                 WHERE character_id=?1 AND container=14 AND slot IN (?2,?3)
                 UNION ALL
                 SELECT preset,instance,item_id,equipment_presets.slot FROM equipment_presets
                 JOIN inventory_items ON db_id=instance
                 WHERE owner=?1 AND equipment_presets.slot IN (?2,?3)",
            )?
            .query_map(params![owner, BELT, BROOCH], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<Vec<(u32, i64, u32, u32)>>>()?;
        let mut moves = Vec::new();
        for &(preset, instance, template, slot) in &stored {
            let Some(target) = slot_of(template).filter(|&target| {
                matches!(target, BELT | BROOCH)
                    && target != slot
                    && !stored.iter().any(|&(other, _, template, taken)| {
                        other == preset && taken == target && slot_of(template) != Some(slot)
                    })
            }) else {
                continue;
            };
            moves.push((preset, instance, target));
        }
        for &(preset, instance, _) in moves.iter().filter(|(preset, ..)| *preset > 0) {
            tx.execute(
                "DELETE FROM equipment_presets WHERE owner=?1 AND preset=?2 AND instance=?3",
                params![owner, preset, instance],
            )?;
        }
        for (preset, instance, slot) in moves {
            if preset == 0 {
                tx.execute(
                    "UPDATE inventory_items SET slot=?3 WHERE character_id=?1 AND db_id=?2",
                    params![owner, instance, slot],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO equipment_presets(owner,preset,slot,instance) VALUES (?1,?2,?3,?4)",
                    params![owner, preset, slot, instance],
                )?;
            }
        }
        tx.commit()
    }

    pub fn save_preset(&mut self, owner: i32, preset: u32) -> Result<bool> {
        if !(1..=5).contains(&preset) {
            return Ok(false);
        }
        self.paid_change(owner,0,|tx|{
            tx.execute("DELETE FROM equipment_presets WHERE owner=?1 AND preset=?2",params![owner,preset])?;
            Ok(tx.execute("INSERT INTO equipment_presets(owner,preset,slot,instance)
                SELECT character_id,?2,slot,db_id FROM inventory_items WHERE character_id=?1 AND container=14",params![owner,preset])?>0)
        })
    }

    /// Build the complete assignment before moving any row. Slots freed by
    /// incoming gear can hold outgoing pieces even when the bag starts full. Nothing changes
    /// when `fits` refuses an item template for its slot.
    pub fn apply_preset(
        &mut self,
        owner: i32,
        preset: u32,
        fits: impl Fn(u32, u32) -> bool,
    ) -> Result<bool> {
        self.paid_change(owner,0,|tx|{
            let desired=tx.prepare("SELECT instance,slot FROM equipment_presets WHERE owner=?1 AND preset=?2")?
                .query_map(params![owner,preset],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,u32>(1)?)))?.collect::<Result<BTreeMap<_,_>>>()?;
            if desired.is_empty(){return Ok(false);}
            let items=tx.prepare("SELECT db_id,container,slot,amount,item_id FROM inventory_items
                WHERE character_id=?1 AND container IN (0,14) ORDER BY slot,db_id")?
                .query_map([owner],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,u32>(1)?,r.get::<_,u32>(2)?,r.get::<_,u32>(3)?,r.get::<_,u32>(4)?)))?.collect::<Result<Vec<_>>>()?;
            let mut occupied=HashSet::new();
            let mut outgoing=Vec::new();
            let mut found=0;
            for (id,container,slot,amount,template) in items {
                if let Some(&target)=desired.get(&id){
                    if amount!=1 || target>=Container::Equipment.capacity() || !fits(template,target){return Ok(false);}
                    found+=1;
                }else if container==0 {occupied.insert(slot);}else{outgoing.push(id);}
            }
            if found!=desired.len(){return Ok(false);}
            let mut free=(0..expansion::slots(tx,owner,Container::Inventory)?).filter(|slot|!occupied.contains(slot));
            for id in outgoing {
                let Some(slot)=free.next() else {return Ok(false);};
                tx.execute("UPDATE inventory_items SET container=0,slot=?2 WHERE db_id=?1 AND character_id=?3",params![id,slot,owner])?;
            }
            for (id,slot) in desired {
                tx.execute("UPDATE inventory_items SET container=14,slot=?2 WHERE db_id=?1 AND character_id=?3",params![id,slot,owner])?;
            }
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_belts_and_brooches_in_the_wrong_slot_move() {
        // Templates 1 are belts, 2 brooches and 3 rings.
        let slot_of = |template| Some([19, 20, 8][template as usize - 1]);
        let corrected = |worn: &[(u32, u32)]| {
            let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
            for (index, &(template, slot)) in worn.iter().enumerate() {
                store
                    .connection
                    .execute(
                        "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot)
                         VALUES (?1,1,?2,14,?3)",
                        params![index as i64, template, slot],
                    )
                    .unwrap();
            }
            store.correct_worn_slots(1, slot_of).unwrap();
            let mut items: Vec<_> = store
                .items(1, Container::Equipment)
                .unwrap()
                .iter()
                .map(|item| (item.template, item.position.slot))
                .collect();
            items.sort_unstable();
            items
        };
        assert_eq!(corrected(&[(1, 20), (2, 19)]), [(1, 19), (2, 20)]);
        assert_eq!(corrected(&[(1, 20), (3, 9)]), [(1, 19), (3, 9)]);
        assert_eq!(corrected(&[(1, 19), (2, 20)]), [(1, 19), (2, 20)]);
        // The right slot already holds a belt: nothing is lost.
        assert_eq!(corrected(&[(1, 19), (1, 20)]), [(1, 19), (1, 20)]);
    }

    #[test]
    fn a_preset_forgets_a_sold_brooch_whose_slot_the_belt_takes() {
        // Template 1 is a belt, 2 a brooch.
        let slot_of = |template| Some([19, 20][template as usize - 1]);
        let mut store = Store::open(std::path::Path::new(":memory:")).unwrap();
        store
            .create("first", &tera_protocol::packets::C_CREATE_USER::default())
            .unwrap();
        store
            .connection
            .execute_batch(
                "INSERT INTO inventory_items (db_id,character_id,item_id,container,slot)
                 VALUES (11,1,1,14,20),(12,1,2,14,19);",
            )
            .unwrap();
        assert!(store.save_preset(1, 1).unwrap());
        store
            .connection
            .execute("DELETE FROM inventory_items WHERE db_id=12", [])
            .unwrap();
        let preset = |store: &Store| -> Vec<(u32, i64)> {
            store
                .connection
                .prepare("SELECT slot,instance FROM equipment_presets WHERE owner=1")
                .unwrap()
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .unwrap()
                .collect::<Result<_>>()
                .unwrap()
        };
        assert_eq!(preset(&store).len(), 2);
        // Every login corrects, not only the first.
        for _ in 0..2 {
            store.correct_worn_slots(1, slot_of).unwrap();
            assert_eq!(preset(&store), [(19, 11)]);
        }
        assert_eq!(
            store.items(1, Container::Equipment).unwrap()[0]
                .position
                .slot,
            19
        );
        assert!(!store.apply_preset(1, 1, |_, _| false).unwrap());
        assert!(store.apply_preset(1, 1, |_, _| true).unwrap());
    }
}
