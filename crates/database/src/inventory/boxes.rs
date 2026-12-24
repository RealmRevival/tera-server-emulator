// SPDX-License-Identifier: AGPL-3.0-only
//! Opening a box: it goes and its goods come, in one transaction.
use super::changes::{WriteScope, add_item, consume_inventory_item, max_stack, remove_items};
use crate::{
    Store,
    parcels::{NewParcel, mail_copies, waiting_parcels},
};
use rusqlite::{Result, Transaction, TransactionBehavior};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenedBox {
    /// The bag does not hold the box.
    Missing,
    /// The bag does not hold the key.
    NoKey,
    /// Something the box may give finds no room, and no mail takes it.
    Full,
    /// The goods came; for each whether some of it went by mail.
    Opened(Vec<bool>),
}

/// Items and amounts.
pub(super) type Goods = Vec<(u32, u32)>;

/// Puts `goods` into the bag. Returns what finds no room, and for each whether that is so.
pub(crate) fn put(
    tx: &impl WriteScope,
    owner: i32,
    goods: &[(u32, u32)],
) -> Result<(Goods, Vec<bool>)> {
    let (mut over, mut parted) = (Vec::new(), Vec::with_capacity(goods.len()));
    for &(good, amount) in goods {
        let most = max_stack(tx, good)?;
        let (mut left, mut short) = (amount, false);
        while left > 0 {
            let stack = left.min(most);
            if !add_item(tx, owner, good, stack)? {
                // The rest finds no room either.
                over.push((good, left));
                short = true;
                break;
            }
            left -= stack;
        }
        parted.push(short);
    }
    Ok((over, parted))
}

/// Whether the bag has room for each of `outcomes` alone. It changes nothing.
pub(crate) fn fits_each(tx: &mut Transaction<'_>, owner: i32, outcomes: &[Goods]) -> Result<bool> {
    for outcome in outcomes {
        // It rolls back when it is dropped.
        let trial = tx.savepoint()?;
        if !put(&trial, owner, outcome)?.0.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Store {
    /// Takes one box `item` out of the bag, `instance` if that is still one, and one of `keys`
    /// unless there are none. Then puts `goods`, as item and amount, into the bag. What finds no
    /// room goes by mail like `letter`, while fewer mails of the system than its number wait for
    /// the character. Without mail each of `outcomes`, all that the box may give at most, has to
    /// fit: a refusal must not tell what was drawn, or players would try until they like it.
    /// Anything but [`OpenedBox::Opened`] changes nothing.
    pub fn open_box(
        &mut self,
        owner: i32,
        (item, instance): (u32, Option<i64>),
        keys: &[u32],
        goods: &[(u32, u32)],
        outcomes: &[Goods],
        letter: Option<(&NewParcel<'_>, u32)>,
    ) -> Result<OpenedBox> {
        let mut tx = self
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
        let letter = match letter {
            Some((letter, most)) if waiting_parcels(&tx, owner)? < most => Some(letter),
            _ => None,
        };
        if letter.is_none() && !fits_each(&mut tx, owner, outcomes)? {
            return Ok(OpenedBox::Full);
        }
        let (over, by_mail) = put(&tx, owner, goods)?;
        if !over.is_empty() {
            let Some(letter) = letter else {
                return Ok(OpenedBox::Full);
            };
            if !mail_copies(&tx, owner, letter, &over)? {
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
        let opened = db.open_box(owner, (BOX, None), &[], &goods, &[], None);
        assert_eq!(opened.unwrap(), OpenedBox::Opened(vec![false, false]));
        let held = |item| held(&db, owner, item);
        assert_eq!((held(BOX), held(POTION), held(SWORD)), (2, 25, 2));
    }

    #[test]
    fn an_instance_that_is_used_up_gives_way_to_another_stack() {
        let (mut db, owner) = store();
        let gone = db.open_box(owner, (BOX, Some(9_999)), &[], &[(POTION, 1)], &[], None);
        assert_eq!(gone.unwrap(), OpenedBox::Opened(vec![false]));
        assert_eq!(held(&db, owner, BOX), 2);
        let none = db.open_box(owner, (BOX + 9, None), &[], &[(POTION, 1)], &[], None);
        assert_eq!(none.unwrap(), OpenedBox::Missing);
    }

    #[test]
    fn a_locked_box_takes_a_key() {
        let (mut db, owner) = store();
        let open = |db: &mut Store| {
            let opened = db.open_box(
                owner,
                (BOX, None),
                &[KEY - 9, KEY],
                &[(POTION, 1)],
                &[],
                None,
            );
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
            db.remove_bag_amount(
                owner,
                crate::ItemSlot {
                    container: crate::Container::Inventory,
                    slot: sword.position.slot
                },
                1
            )
            .unwrap()
        );
        let before = held(&db, owner, SWORD);
        let goods = [(POTION, 25), (SWORD, 1), (POTION, 3)];
        let refused = db.open_box(owner, (BOX, None), &[], &goods, &[], None);
        assert_eq!(refused.unwrap(), OpenedBox::Full);
        assert_eq!((held(&db, owner, BOX), held(&db, owner, POTION)), (3, 0));

        let opened = db.open_box(owner, (BOX, None), &[], &goods, &[], Some((&LETTER, 1)));
        assert_eq!(opened.unwrap(), OpenedBox::Opened(vec![true, true, true]));
        assert_eq!((held(&db, owner, BOX), held(&db, owner, POTION)), (2, 10));
        assert_eq!(held(&db, owner, SWORD), before);
        let mail = db.list_parcels(owner).unwrap();
        let items: Vec<_> = mail[0].items.iter().map(|i| (i.item, i.amount)).collect();
        assert_eq!(items, [(POTION, 10), (POTION, 5), (SWORD, 1), (POTION, 3)]);
    }

    /// Fills every slot that is left with swords.
    fn fill(db: &mut Store) {
        while give(db, SWORD, 1) {}
    }

    #[test]
    fn a_refusal_does_not_depend_on_the_draw() {
        let (mut db, owner) = store();
        // Nine potions leave room for one more, and for nothing else.
        assert!(give(&mut db, POTION, 9));
        fill(&mut db);
        let outcomes = [vec![(POTION, 1)], vec![(SWORD, 1)]];
        let mut open = |outcomes: &[Goods]| {
            let drawn = [(POTION, 1)];
            let opened = db.open_box(owner, (BOX, None), &[], &drawn, outcomes, None);
            (
                opened.unwrap(),
                held(&db, owner, BOX),
                held(&db, owner, POTION),
            )
        };
        // The potion that was drawn has room, the sword that may come instead has none.
        assert_eq!(open(&outcomes), (OpenedBox::Full, 3, 9));
        // Trying what fits leaves nothing behind.
        let opened = OpenedBox::Opened(vec![false]);
        assert_eq!(open(&outcomes[..1]), (opened, 2, 10));
    }

    #[test]
    fn a_mailbox_that_is_full_ends_the_mail_from_boxes() {
        let (mut db, owner) = store();
        assert!(give(&mut db, POTION, 9));
        fill(&mut db);
        let outcomes = [vec![(POTION, 1)], vec![(SWORD, 1)]];
        let open = |db: &mut Store, drawn: &[(u32, u32)]| {
            let letter = Some((&LETTER, 1));
            let opened = db.open_box(owner, (BOX, None), &[], drawn, &outcomes, letter);
            opened.unwrap()
        };
        let mailed = OpenedBox::Opened(vec![true]);
        assert_eq!(open(&mut db, &[(SWORD, 1)]), mailed);
        // One mail waits now. Whatever is drawn, the box stays.
        for drawn in [(POTION, 1), (SWORD, 1)] {
            assert_eq!(open(&mut db, &[drawn]), OpenedBox::Full);
        }
        assert_eq!(held(&db, owner, BOX), 2);
        assert_eq!(db.list_parcels(owner).unwrap().len(), 1);
        // An emptied mail does not count.
        let mail = db.list_parcels(owner).unwrap()[0].id;
        let bag = db.items(owner, Container::Inventory).unwrap();
        let sword = bag.iter().find(|held| held.template == SWORD).unwrap();
        let slot = sword.position.slot;
        assert!(
            db.remove_bag_amount(
                owner,
                crate::ItemSlot {
                    container: crate::Container::Inventory,
                    slot
                },
                1
            )
            .unwrap()
        );
        let taken = db.claim_parcel(owner, mail).unwrap();
        assert!(matches!(taken, crate::TakeParcel::Taken { .. }));
        assert_eq!(open(&mut db, &[(SWORD, 1)]), mailed);
    }
}
