// SPDX-License-Identifier: AGPL-3.0-only
//! Character-local inventory services. A rejected operation rolls back its fee.
use super::{Container, Item, Store, changes, expansion};
use rusqlite::{OptionalExtension, Result, Transaction, TransactionBehavior, params};
use std::collections::{BTreeMap, HashSet};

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
        if item.position.container != Container::Inventory
            || item.template == output
            || item.soulbound
            || item.enchant != 0
            || item.wear != 0
        {
            return Ok(false);
        }
        self.paid_change(owner,cost,|tx|{
            let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM inventory_items WHERE character_id=?1 AND db_id=?2
                AND item_id=?3 AND slot=?4 AND enchant=0 AND soulbound=0 AND NOT EXISTS(SELECT 1 FROM equipment_wear WHERE instance=db_id))",
                params![owner,item.db_id,item.template,item.position.slot],|row|row.get(0))?;
            Ok(valid && changes::remove_stack(tx,owner,item.db_id,item.amount,required)? && changes::add_item(tx,owner,output,amount)?)
        })
    }

    pub fn pocket_filter(&self, owner: i32) -> Result<Option<u32>> {
        self.connection
            .query_row(
                "SELECT filter FROM inventory_pockets WHERE owner=?1",
                [owner],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn unlock_pocket(&mut self, owner: i32, cost: i64) -> Result<bool> {
        self.paid_change(owner, cost, |tx| {
            Ok(tx.execute(
                "INSERT OR IGNORE INTO inventory_pockets(owner) VALUES (?1)",
                [owner],
            )? == 1)
        })
    }

    pub fn set_pocket_filter(&self, owner: i32, template: u32) -> Result<bool> {
        Ok(self.connection.execute(
            "UPDATE inventory_pockets SET filter=?2 WHERE owner=?1",
            params![owner, template],
        )? == 1)
    }

    pub fn collect_pocket(&mut self, owner: i32) -> Result<bool> {
        self.paid_change(owner,0,|tx|{
            let slots = |sql:&str| -> Result<Vec<u32>> {
                tx.prepare(sql)?.query_map([owner],|row| row.get(0))?.collect()
            };
            let used=slots("SELECT slot FROM inventory_items WHERE character_id=?1 AND container=101")?;
            let sources=slots("SELECT slot FROM inventory_items WHERE character_id=?1 AND container=0 AND item_id=
                (SELECT filter FROM inventory_pockets WHERE owner=?1 AND filter>0) ORDER BY slot")?;
            if sources.is_empty(){return Ok(false);}
            let mut free=(0..expansion::slots(tx,owner,Container::Pocket)?).filter(|slot|!used.contains(slot));
            for source in sources {
                let Some(slot)=free.next() else {return Ok(false);};
                if tx.execute("UPDATE inventory_items SET container=101,slot=?3 WHERE character_id=?1 AND container=0 AND slot=?2",params![owner,source,slot])?!=1 {return Ok(false);}
            }
            Ok(true)
        })
    }

    pub fn set_binding(&mut self, owner: i32, item: &Item, bound: bool, cost: i64) -> Result<bool> {
        self.paid_change(owner,cost,|tx|Ok(tx.execute(
            "UPDATE inventory_items SET soulbound=?4 WHERE character_id=?1 AND db_id=?2 AND item_id=?3
             AND amount=1 AND container=0 AND soulbound<>?4 AND slot=?5",
            params![owner,item.db_id,item.template,bound,item.position.slot])?==1))
    }

    pub fn revive_with_wear(&mut self, owner: i32, hp: i64, mp: i32, points: u32) -> Result<()> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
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
        tx.commit()
    }

    pub fn repair_item(&mut self, owner: i32, item: &Item, rate: i64) -> Result<bool> {
        let Some(cost) = rate.checked_mul(item.wear.into()) else {
            return Ok(false);
        };
        self.paid_change(owner,cost,|tx|Ok(tx.execute("DELETE FROM equipment_wear WHERE instance=?2 AND wear=?3
            AND EXISTS(SELECT 1 FROM inventory_items WHERE character_id=?1 AND db_id=?2 AND container=0 AND slot=?4 AND amount=1)",
            params![owner,item.db_id,item.wear,item.position.slot])?==1))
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
    /// incoming gear can hold outgoing pieces even when the bag starts full.
    pub fn apply_preset(&mut self, owner: i32, preset: u32) -> Result<bool> {
        self.paid_change(owner,0,|tx|{
            let desired=tx.prepare("SELECT instance,slot FROM equipment_presets WHERE owner=?1 AND preset=?2")?
                .query_map(params![owner,preset],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,u32>(1)?)))?.collect::<Result<BTreeMap<_,_>>>()?;
            if desired.is_empty(){return Ok(false);}
            let items=tx.prepare("SELECT db_id,container,slot,amount FROM inventory_items
                WHERE character_id=?1 AND container IN (0,14) ORDER BY slot,db_id")?
                .query_map([owner],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,u32>(1)?,r.get::<_,u32>(2)?,r.get::<_,u32>(3)?)))?.collect::<Result<Vec<_>>>()?;
            let mut occupied=HashSet::new();
            let mut outgoing=Vec::new();
            let mut found=0;
            for (id,container,slot,amount) in items {
                if let Some(&target)=desired.get(&id){
                    if amount!=1 || target>=Container::Equipment.capacity(){return Ok(false);}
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
