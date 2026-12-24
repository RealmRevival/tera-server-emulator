// SPDX-License-Identifier: AGPL-3.0-only
//! Achievement event counters and accomplished achievements per character.

use std::collections::HashMap;

use rusqlite::{Result, TransactionBehavior, params};

use crate::{
    FriendKind, Store,
    inventory::{
        Container,
        changes::{add_item, change_balance},
        expansion::grow,
        workshop::earn_pocket,
    },
    parcels::{NewParcel, insert_parcel, parcel_holds},
};

/// How an achievement makes the bag larger.
#[derive(Clone, Copy, Debug, Default)]
pub struct BagGrowth {
    /// By one step of slots.
    pub slots: bool,
    /// By the extra pocket that a character can earn.
    pub pocket: bool,
}

impl Store {
    /// Event counters by condition template and parameter (0 when the template has none, or
    /// the abnormality or item it counts).
    pub fn achievement_events(&self, owner: i32) -> Result<HashMap<(i32, i64), i64>> {
        let mut query = self.connection.prepare_cached(
            "SELECT template_id,param,value FROM character_achievement_events
             WHERE character_id=?1",
        )?;
        query
            .query_map([owner], |row| Ok(((row.get(0)?, row.get(1)?), row.get(2)?)))?
            .collect()
    }

    /// Adds to an event counter and returns its new value.
    pub fn add_achievement_event(
        &self,
        owner: i32,
        template: i32,
        param: i64,
        amount: i64,
    ) -> Result<i64> {
        self.connection.query_row(
            "INSERT INTO character_achievement_events(character_id,template_id,param,value)
             VALUES(?1,?2,?3,?4)
             ON CONFLICT(character_id,template_id,param) DO UPDATE SET value=value+excluded.value
             RETURNING value",
            params![owner, template, param, amount],
            |row| row.get(0),
        )
    }

    /// GM: sets an event counter to `value` (`set_achievement_cond_value`).
    pub fn set_achievement_event(
        &self,
        owner: i32,
        template: i32,
        param: i64,
        value: i64,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO character_achievement_events(character_id,template_id,param,value)
             VALUES(?1,?2,?3,?4)
             ON CONFLICT(character_id,template_id,param) DO UPDATE SET value=excluded.value",
            params![owner, template, param, value],
        )?;
        Ok(())
    }

    /// GM: forgets accomplished achievements (all when `ids` is `None`); returns how many.
    pub fn clear_achievements(&self, owner: i32, ids: Option<&[i32]>) -> Result<usize> {
        match ids {
            None => self.connection.execute(
                "DELETE FROM character_achievements WHERE character_id=?1",
                [owner],
            ),
            Some(ids) => ids.iter().try_fold(0, |sum, id| {
                Ok(sum
                    + self.connection.execute(
                        "DELETE FROM character_achievements WHERE character_id=?1 AND achievement_id=?2",
                        params![owner, id],
                    )?)
            }),
        }
    }

    /// Raises an event record to `value` when it is higher (a best enchant level).
    pub fn raise_achievement_event(
        &self,
        owner: i32,
        template: i32,
        param: i64,
        value: i64,
    ) -> Result<()> {
        self.connection.execute(
            "INSERT INTO character_achievement_events(character_id,template_id,param,value)
             VALUES(?1,?2,?3,?4)
             ON CONFLICT(character_id,template_id,param)
             DO UPDATE SET value=max(value,excluded.value)",
            params![owner, template, param, value],
        )?;
        Ok(())
    }

    pub fn friend_count(&self, owner: i32) -> Result<usize> {
        // Requests nobody accepted yet are no friends.
        let friends = self.friends(owner)?.into_iter();
        Ok(friends
            .filter(|friend| friend.kind == FriendKind::Friends)
            .count())
    }

    /// The applied achievement title; 0 when none.
    pub fn title(&self, owner: i32) -> Result<i32> {
        use rusqlite::OptionalExtension;
        Ok(self
            .connection
            .query_row(
                "SELECT title FROM character_titles WHERE character_id=?1",
                [owner],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    pub fn set_title(&self, owner: i32, title: i32) -> Result<()> {
        self.connection.execute(
            "INSERT INTO character_titles(character_id,title) VALUES(?1,?2)
             ON CONFLICT(character_id) DO UPDATE SET title=excluded.title",
            params![owner, title],
        )?;
        Ok(())
    }

    /// Accomplished achievements with their completion time (unix seconds).
    pub fn accomplished_achievements(&self, owner: i32) -> Result<Vec<(i32, i64)>> {
        let mut query = self.connection.prepare_cached(
            "SELECT achievement_id,completion_time FROM character_achievements
             WHERE character_id=?1 ORDER BY achievement_id",
        )?;
        query
            .query_map([owner], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    /// Records an accomplished achievement; false when it already was.
    pub fn accomplish_achievement(&self, owner: i32, achievement: i32, time: i64) -> Result<bool> {
        Ok(self.connection.execute(
            "INSERT OR IGNORE INTO character_achievements(character_id,achievement_id,completion_time)
             VALUES(?1,?2,?3)",
            params![owner, achievement, time],
        )? == 1)
    }

    /// Records an accomplished achievement together with its rewards, in one transaction.
    /// Items that do not fit the bag, and money past the purse limit, go out as a parcel so
    /// nothing is lost. `growth` makes the bag larger. `None` when the achievement was already accomplished; otherwise
    /// whether anything reached the bag or purse directly.
    pub fn accomplish_achievement_with_rewards(
        &mut self,
        owner: i32,
        achievement: i32,
        time: i64,
        items: &[(u32, u32)],
        money: u32,
        growth: BagGrowth,
    ) -> Result<Option<bool>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "INSERT OR IGNORE INTO character_achievements(character_id,achievement_id,completion_time)
             VALUES(?1,?2,?3)",
            params![owner, achievement, time],
        )? != 1
        {
            return Ok(None);
        }
        let mut direct = false;
        // A bag that is already at its largest gets nothing instead.
        if growth.slots && grow(&tx, owner, Container::Inventory, false)?.is_some() {
            direct = true;
        }
        direct |= growth.pocket && earn_pocket(&tx, owner)?;
        let mut mailed_money = 0i64;
        if money > 0 {
            if change_balance(&tx, owner, i64::from(money))?.is_some() {
                direct = true;
            } else {
                mailed_money = i64::from(money);
            }
        }
        let mut mailed = Vec::new();
        for &(item, amount) in items {
            if amount == 0 {
                continue;
            }
            if add_item(&tx, owner, item, amount)? {
                direct = true;
            } else {
                mailed.push((item, amount));
            }
        }
        // As many parcels as the items need; the first also carries money that did not fit.
        if mailed.is_empty() && mailed_money > 0 {
            mailed.push((0, 0));
        }
        let body = format!("Reward for achievement #{achievement}; your inventory was full.");
        for (item, mut left) in mailed {
            let most = parcel_holds(&tx, item)?;
            loop {
                let parcel = NewParcel {
                    sender: "Achievements",
                    title: "Achievement reward",
                    body: &body,
                    money: std::mem::take(&mut mailed_money),
                    item_id: item,
                    item_amount: left.min(most),
                };
                insert_parcel(&tx, owner, &parcel)?;
                left -= parcel.item_amount;
                if left == 0 {
                    break;
                }
            }
        }
        tx.commit()?;
        Ok(Some(direct))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_add_up_raise_and_achievements_record_once() {
        let store = Store::open(std::path::Path::new(":memory:")).unwrap();
        assert_eq!(store.add_achievement_event(7, 1009, 0, 2).unwrap(), 2);
        assert_eq!(store.add_achievement_event(7, 1009, 0, 3).unwrap(), 5);
        store.add_achievement_event(7, 1074, 429017, 1).unwrap();
        store.raise_achievement_event(7, 4021, 0, 3).unwrap();
        store.raise_achievement_event(7, 4021, 0, 2).unwrap();
        let events = store.achievement_events(7).unwrap();
        assert_eq!(
            (
                events[&(1009, 0)],
                events[&(1074, 429017)],
                events[&(4021, 0)]
            ),
            (5, 1, 3)
        );
        assert!(store.achievement_events(8).unwrap().is_empty());
        assert!(store.accomplish_achievement(7, 19, 100).unwrap());
        assert!(!store.accomplish_achievement(7, 19, 200).unwrap());
        assert_eq!(store.accomplished_achievements(7).unwrap(), [(19, 100)]);
        assert_eq!(store.title(7).unwrap(), 0);
        store.set_title(7, 12).unwrap();
        store.set_title(7, 13).unwrap();
        assert_eq!(store.title(7).unwrap(), 13);
    }
}
