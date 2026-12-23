// SPDX-License-Identifier: AGPL-3.0-only
//! Opening a box: it goes and its goods come, in one transaction.
use super::changes::{add_item, consume_inventory_item, max_stack, remove_items};
use crate::{
    Store,
    parcels::{NewParcel, mail_copies},
};
use rusqlite::{Result, TransactionBehavior};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenedBox {
    /// The bag does not hold the box.
    Missing,
    /// The bag does not hold the key.
    NoKey,
    /// The goods find no room, and there is no letter to send them with.
    Full,
    /// The goods came; for each whether some of it went by mail.
    Opened(Vec<bool>),
}

impl Store {
    /// Takes one box `item` out of the bag, `instance` if that is still one, and one of `keys`
    /// unless there are none. Then puts `goods`, as item and amount, into the bag. What finds no
    /// room goes by mail like `letter`. Anything but [`OpenedBox::Opened`] changes nothing.
    pub fn open_box(
        &mut self,
        owner: i32,
        (item, instance): (u32, Option<i64>),
        keys: &[u32],
        goods: &[(u32, u32)],
        letter: Option<&NewParcel<'_>>,
    ) -> Result<OpenedBox> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !consume_inventory_item(&tx, owner, item, instance)?
            && (instance.is_none() || !consume_inventory_item(&tx, owner, item, None)?)
        {
            return Ok(OpenedBox::Missing);
        }
        let mut unlocked = keys.is_empty();
        for &key in keys {
            unlocked = unlocked || remove_items(&tx, owner, key, 1)?;
        }
        if !unlocked {
            return Ok(OpenedBox::NoKey);
        }
        let (mut mailed, mut by_mail) = (Vec::new(), Vec::with_capacity(goods.len()));
        for &(good, amount) in goods {
            let most = max_stack(&tx, good)?;
            let (mut left, mut sent) = (amount, false);
            while left > 0 {
                let stack = left.min(most);
                if !add_item(&tx, owner, good, stack)? {
                    // The rest finds no room either.
                    mailed.push((good, left));
                    sent = true;
                    break;
                }
                left -= stack;
            }
            by_mail.push(sent);
        }
        if !mailed.is_empty() {
            let Some(letter) = letter else {
                return Ok(OpenedBox::Full);
            };
            if !mail_copies(&tx, owner, letter, &mailed)? {
                return Ok(OpenedBox::Full);
            }
        }
        tx.commit()?;
        Ok(OpenedBox::Opened(by_mail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Container;
    use tera_protocol::packets::C_CREATE_USER;

    const BOX: u32 = 500;
    const KEY: u32 = 501;
    const POTION: u32 = 600;
    const SWORD: u32 = 700;
    const LETTER: NewParcel<'static> = NewParcel {
        sender: "Sender",
        title: "Title",
        body: "Body",
        money: 0,
        item_id: 0,
        item_amount: 0,
    };

    fn store() -> (Store, i32) {
        let mut db = Store::open(std::path::Path::new(":memory:")).unwrap();
        db.limit_stacks(|item| if item == SWORD { 1 } else { 10 })
            .unwrap();
        let user = C_CREATE_USER {
            Name: "Alice".into(),
            ..Default::default()
        };
        assert!(db.create("alice", &user).unwrap());
        assert!(give(&mut db, BOX, 3));
        (db, 1)
    }

    fn give(db: &mut Store, item: u32, amount: u32) -> bool {
        db.grant_loot(1, item, amount, 0).unwrap().is_some()
    }

    fn held(db: &Store, owner: i32, item: u32) -> u32 {
        let bag = db.items(owner, Container::Inventory).unwrap();
        bag.iter()
            .filter(|held| held.template == item)
            .map(|held| held.amount)
            .sum()
    }

    #[test]
    fn a_box_turns_into_its_goods() {
        let (mut db, owner) = store();
        let goods = [(POTION, 25), (SWORD, 2)];
        let opened = db.open_box(owner, (BOX, None), &[], &goods, None);
        assert_eq!(opened.unwrap(), OpenedBox::Opened(vec![false, false]));
        let held = |item| held(&db, owner, item);
        assert_eq!((held(BOX), held(POTION), held(SWORD)), (2, 25, 2));
    }

    #[test]
    fn an_instance_that_is_used_up_gives_way_to_another_stack() {
        let (mut db, owner) = store();
        let gone = db.open_box(owner, (BOX, Some(9_999)), &[], &[(POTION, 1)], None);
        assert_eq!(gone.unwrap(), OpenedBox::Opened(vec![false]));
        assert_eq!(held(&db, owner, BOX), 2);
        let none = db.open_box(owner, (BOX + 9, None), &[], &[(POTION, 1)], None);
        assert_eq!(none.unwrap(), OpenedBox::Missing);
    }

    #[test]
    fn a_locked_box_takes_a_key() {
        let (mut db, owner) = store();
        let open = |db: &mut Store| {
            let opened = db.open_box(owner, (BOX, None), &[KEY - 9, KEY], &[(POTION, 1)], None);
            opened.unwrap()
        };
        assert_eq!(open(&mut db), OpenedBox::NoKey);
        assert_eq!(held(&db, owner, BOX), 3);
        assert!(give(&mut db, KEY, 1));
        assert_eq!(open(&mut db), OpenedBox::Opened(vec![false]));
        assert_eq!((held(&db, owner, BOX), held(&db, owner, KEY)), (2, 0));
    }

    #[test]
    fn what_finds_no_room_goes_by_mail_or_nothing_happens() {
        let (mut db, owner) = store();
        // One free slot is left beside the boxes.
        while give(&mut db, SWORD, 1) {}
        let sword = db.items(owner, Container::Inventory).unwrap();
        let sword = sword.iter().find(|held| held.template == SWORD).unwrap();
        assert!(
            db.remove_inventory_amount(owner, sword.position.slot, 1)
                .unwrap()
        );
        let before = held(&db, owner, SWORD);
        let goods = [(POTION, 25), (SWORD, 1), (POTION, 3)];
        let refused = db.open_box(owner, (BOX, None), &[], &goods, None);
        assert_eq!(refused.unwrap(), OpenedBox::Full);
        assert_eq!((held(&db, owner, BOX), held(&db, owner, POTION)), (3, 0));

        let opened = db.open_box(owner, (BOX, None), &[], &goods, Some(&LETTER));
        assert_eq!(opened.unwrap(), OpenedBox::Opened(vec![true, true, true]));
        assert_eq!((held(&db, owner, BOX), held(&db, owner, POTION)), (2, 10));
        assert_eq!(held(&db, owner, SWORD), before);
        let mail = db.list_parcels(owner).unwrap();
        let items: Vec<_> = mail[0].items.iter().map(|i| (i.item, i.amount)).collect();
        assert_eq!(items, [(POTION, 10), (POTION, 5), (SWORD, 1), (POTION, 3)]);
    }
}
