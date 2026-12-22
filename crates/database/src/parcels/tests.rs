// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{ItemSlot, MoveItem};
use std::path::Path;
use tera_protocol::packets::C_CREATE_USER;

const ALICE: i32 = 1;
const BORIS: i32 = 2;
/// Ten to a stack.
const POTION: u32 = 10;
const SWORD: u32 = 20;

fn store() -> Store {
    let db = Store::open(Path::new(":memory:")).unwrap();
    for (account, name) in [("one", "Alice"), ("two", "Boris")] {
        let hero = C_CREATE_USER {
            Name: name.into(),
            ..Default::default()
        };
        assert!(db.create(account, &hero).unwrap());
    }
    db.limit_stacks(|item| if item == POTION { 10 } else { 1 })
        .unwrap();
    db
}

fn bag(db: &Store, owner: i32) -> Vec<(u32, u32)> {
    let items = db.items(owner, Container::Inventory).unwrap();
    items.iter().map(|row| (row.template, row.amount)).collect()
}

fn system(item_id: u32, item_amount: u32, money: i64) -> NewParcel<'static> {
    NewParcel {
        sender: "GM",
        title: "Gift",
        body: "Attached",
        money,
        item_id,
        item_amount,
    }
}

fn letter<'a>(money: i64, fee: i64, attachments: &'a [Attachment]) -> Letter<'a> {
    Letter {
        recipient: "boris",
        title: "Supplies",
        body: "For the road",
        money,
        fee,
        attachments,
    }
}

fn copies(item: u32, amount: u32) -> Attachment {
    Attachment {
        instance: 0,
        item,
        amount,
    }
}

fn is_taken(outcome: TakeParcel) -> bool {
    matches!(outcome, TakeParcel::Taken { .. })
}

#[test]
fn contents_wait_for_room_and_are_taken_once_by_their_owner() {
    let mut db = store();
    let slots = db.container_slots(ALICE, Container::Inventory).unwrap();
    let stock: Vec<_> = (0..slots).map(|slot| (100 + slot, 1)).collect();
    db.exchange(ALICE, &stock, 0).unwrap().unwrap();
    let gift = system(SWORD, 2, 25);
    let id = db.create_parcel(ALICE, &gift).unwrap().unwrap();
    let money = db.money(ALICE).unwrap();
    assert_eq!(db.claim_parcel(BORIS, id).unwrap(), TakeParcel::Refused);
    assert_eq!(db.claim_parcel(ALICE, id).unwrap(), TakeParcel::BagFull);
    // One free slot does not hold two swords, and the money stays inside as well.
    db.exchange(ALICE, &[(100, -1)], 0).unwrap().unwrap();
    assert_eq!(db.claim_parcel(ALICE, id).unwrap(), TakeParcel::BagFull);
    assert_eq!(db.money(ALICE).unwrap(), money);
    assert_eq!(
        db.list_parcels(ALICE).unwrap()[0].status,
        ParcelStatus::Unread
    );
    db.exchange(ALICE, &[(101, -1)], 0).unwrap().unwrap();
    assert!(is_taken(db.claim_parcel(ALICE, id).unwrap()));
    assert_eq!(
        db.claim_parcel(ALICE, id).unwrap(),
        TakeParcel::AlreadyTaken
    );
    assert_eq!(db.money(ALICE).unwrap(), money + 25);
    let bag = bag(&db, ALICE);
    assert_eq!(bag.iter().filter(|row| row.0 == SWORD).count(), 2);
    // Both boxes go on listing what was inside.
    let parcel = &db.list_parcels(ALICE).unwrap()[0];
    assert_eq!(
        (parcel.status, parcel.items.len(), parcel.money),
        (ParcelStatus::Finished, 2, 25)
    );
}

#[test]
fn a_full_purse_leaves_the_mail_as_it_is() {
    let mut db = store();
    let gift = system(SWORD, 1, 25);
    let id = db.create_parcel(ALICE, &gift).unwrap().unwrap();
    db.connection
        .execute("UPDATE characters SET money=?1", [i64::MAX - 24])
        .unwrap();
    assert_eq!(db.claim_parcel(ALICE, id).unwrap(), TakeParcel::Refused);
    assert!(bag(&db, ALICE).is_empty());
    db.connection
        .execute("UPDATE characters SET money=?1", [i64::MAX - 25])
        .unwrap();
    assert!(is_taken(db.claim_parcel(ALICE, id).unwrap()));
    assert_eq!(db.money(ALICE).unwrap(), i64::MAX);
}

#[test]
fn no_system_parcel_holds_more_than_its_slots() {
    let mut db = store();
    for (item, amount) in [(SWORD, 0), (SWORD, 6), (SWORD, u32::MAX), (POTION, 51)] {
        let parcel = system(item, amount, 5);
        assert_eq!(db.create_parcel(ALICE, &parcel).unwrap(), None);
    }
    assert!(db.list_parcels(ALICE).unwrap().is_empty());
    db.create_parcel(ALICE, &system(0, 0, 5)).unwrap().unwrap();
    let full = db.create_parcel(ALICE, &system(POTION, 45, 0)).unwrap();
    assert!(is_taken(db.claim_parcel(ALICE, full.unwrap()).unwrap()));
    assert_eq!(bag(&db, ALICE), [10, 10, 10, 10, 5].map(|n| (POTION, n)));

    // An achievement cannot be refused: its reward comes in several parcels.
    let reward = [(SWORD, 120)];
    db.accomplish_achievement_with_rewards(ALICE, 19, 100, &reward, 0, false)
        .unwrap();
    let mailed = db.list_parcels(ALICE).unwrap();
    let swords = mailed
        .iter()
        .flat_map(|parcel| &parcel.items)
        .filter(|item| item.item == SWORD);
    assert_eq!(swords.count(), 120);
    assert!(
        mailed
            .iter()
            .all(|parcel| parcel.items.len() <= PARCEL_SLOTS)
    );
}

#[test]
fn a_letter_takes_plain_copies_and_exact_instances_out_of_the_bag() {
    let mut db = store();
    // Two stacks of potions, a bound one, an enchanted and worn sword, and a bound sword.
    db.connection
        .execute_batch(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant,soulbound)
             VALUES (1,1,10,0,0,10,0,0),(2,1,10,0,1,4,0,0),(3,1,10,0,2,9,0,1),
                    (4,1,20,0,3,1,7,0),(5,1,20,0,4,1,0,1),(6,1,20,14,1,1,0,0),(7,2,20,0,0,1,0,0);
             INSERT INTO equipment_wear VALUES (4,30);",
        )
        .unwrap();
    let sword = |instance| Attachment {
        instance,
        item: SWORD,
        amount: 1,
    };
    let before = bag(&db, ALICE);
    for refused in [
        // Bound, worn, somebody else's, unknown, renamed, multiplied and more than there is.
        vec![sword(5)],
        vec![sword(6)],
        vec![sword(7)],
        vec![sword(99)],
        vec![Attachment {
            item: 21,
            ..sword(4)
        }],
        vec![Attachment {
            amount: 2,
            ..sword(4)
        }],
        vec![copies(POTION, 15)],
        vec![copies(POTION, 14), copies(POTION, 1)],
        vec![copies(POTION, 0)],
        vec![sword(4), sword(4)],
    ] {
        let sent = db.send_parcel(ALICE, &letter(0, 0, &refused), 100);
        assert_eq!(sent.unwrap(), SendParcel::BadItem, "{refused:?}");
    }
    assert_eq!(bag(&db, ALICE), before);
    assert_eq!(db.list_parcels(BORIS).unwrap().len(), 0);

    let both = [copies(POTION, 12), sword(4)];
    let sent = db.send_parcel(ALICE, &letter(0, 0, &both), 100).unwrap();
    assert_eq!(sent, SendParcel::Sent(BORIS));
    let left = [(POTION, 2), (POTION, 9), (SWORD, 1)];
    assert_eq!(bag(&db, ALICE), left);
    let parcel = db.list_parcels(BORIS).unwrap().remove(0);
    let listed: Vec<_> = parcel
        .items
        .iter()
        .map(|item| (item.item, item.amount, item.enchant))
        .collect();
    assert_eq!(listed, [(POTION, 10, 0), (POTION, 2, 0), (SWORD, 1, 7)]);
    // In the mail nobody can use the items.
    assert!(db.items(ALICE, Container::Mail).unwrap().is_empty());
    assert_eq!(db.items(BORIS, Container::Mail).unwrap().len(), 3);
    let grab = MoveItem {
        from: ItemSlot {
            container: Container::Mail,
            slot: 0,
        },
        to: Container::Inventory,
        destination: None,
        swap: false,
        expected_id: None,
    };
    assert_eq!(db.move_item(BORIS, grab).unwrap(), None);

    assert!(is_taken(db.claim_parcel(BORIS, parcel.id).unwrap()));
    let sword = db.item(BORIS, 4).unwrap().unwrap();
    assert!(sword.position.container == Container::Inventory);
    assert_eq!((sword.enchant, sword.wear), (7, 30));
}

#[test]
fn refused_letters_cost_nothing() {
    let mut db = store();
    db.exchange(ALICE, &[(POTION, 5)], 0).unwrap().unwrap();
    let money = db.money(ALICE).unwrap();
    let items = [copies(POTION, 5)];
    let mut send = |letter: Letter<'_>, most| db.send_parcel(ALICE, &letter, most).unwrap();
    let to = |recipient| Letter {
        recipient,
        ..letter(10, 50, &items)
    };
    assert_eq!(send(to("Nobody"), 100), SendParcel::NoRecipient);
    assert_eq!(send(to("ALICE"), 100), SendParcel::Myself);
    assert_eq!(send(to("Boris"), 0), SendParcel::Full);
    for (sum, fee) in [(money - 49, 50), (i64::MAX, 50), (-1, 50), (50, -1)] {
        assert_eq!(send(letter(sum, fee, &items), 100), SendParcel::NoMoney);
    }
    assert_eq!(
        send(letter(money - 50, 50, &items), 100),
        SendParcel::Sent(BORIS)
    );
    assert_eq!(db.money(ALICE).unwrap(), 0);
    assert!(bag(&db, ALICE).is_empty());
    assert_eq!(db.list_parcels(BORIS).unwrap()[0].money, money - 50);
}

#[test]
fn boxes_have_pages_filters_and_their_own_deletion() {
    let mut db = store();
    db.exchange(ALICE, &[(POTION, 5)], 0).unwrap().unwrap();
    for _ in 0..10 {
        db.send_parcel(ALICE, &letter(0, 0, &[]), 100).unwrap();
    }
    let present = [copies(POTION, 5)];
    db.send_parcel(ALICE, &letter(0, 0, &present), 100).unwrap();
    let page = |db: &Store, owner, mailbox, page, unfinished| {
        let page = db.mail_page(owner, mailbox, page, unfinished).unwrap();
        let ids: Vec<_> = page.parcels.iter().map(|parcel| parcel.id).collect();
        ((page.page, page.pages, page.total), ids)
    };
    use Mailbox::{Received, Sent};
    let first: Vec<u32> = (2..=11).rev().collect();
    assert_eq!(page(&db, BORIS, Received, 0, false), ((0, 2, 11), first));
    assert_eq!(page(&db, BORIS, Received, 9, false), ((1, 2, 11), vec![1]));
    assert_eq!(page(&db, ALICE, Sent, 1, false), ((1, 2, 11), vec![1]));
    assert_eq!(page(&db, BORIS, Sent, -5, false), ((0, 1, 0), vec![]));

    // Reading finishes a letter, not a present. Only the recipient's look counts.
    assert!(db.open_parcel(ALICE, 11).unwrap().is_some());
    assert_eq!(db.waiting_parcels(BORIS).unwrap(), (11, 0));
    for id in [1, 11] {
        assert_eq!(
            db.open_parcel(BORIS, id).unwrap().as_deref(),
            Some("For the road")
        );
    }
    assert_eq!(db.waiting_parcels(BORIS).unwrap(), (9, 1));
    let open: Vec<u32> = (2..=11).rev().collect();
    assert_eq!(page(&db, BORIS, Received, 1, true), ((0, 1, 11), open));

    // The present stays, the letters go, and Alice still sees them all.
    assert!(!db.delete_parcels(BORIS, Received, &[1, 11, 2]).unwrap());
    assert_eq!(page(&db, BORIS, Received, 0, false).0, (0, 1, 9));
    assert_eq!(page(&db, ALICE, Sent, 0, false).0, (0, 2, 11));
    assert_eq!(db.open_parcel(BORIS, 1).unwrap(), None);
    // Nobody deletes, reads or takes what is not theirs.
    assert!(!db.delete_parcels(ALICE, Received, &[3]).unwrap());
    assert!(!db.delete_parcels(BORIS, Sent, &[3]).unwrap());
    db.create_parcel(BORIS, &system(0, 0, 5)).unwrap().unwrap();
    assert_eq!(db.open_parcel(ALICE, 12).unwrap(), None);
    // The sender's entry goes alone; the mail is gone when nobody lists it any more.
    assert!(db.delete_parcels(ALICE, Sent, &[1, 11]).unwrap());
    assert!(!db.delete_parcels(ALICE, Sent, &[1]).unwrap());
    let rows: i64 = db
        .connection
        .query_row("SELECT COUNT(*) FROM character_parcels", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 11);
    assert!(is_taken(db.claim_parcel(BORIS, 11).unwrap()));
}

#[test]
fn system_mail_does_not_fill_the_mailbox() {
    let mut db = store();
    for _ in 0..3 {
        db.create_parcel(BORIS, &system(0, 0, 5)).unwrap().unwrap();
    }
    assert_eq!(
        db.send_parcel(ALICE, &letter(0, 0, &[]), 1).unwrap(),
        SendParcel::Sent(BORIS)
    );
    assert_eq!(
        db.send_parcel(ALICE, &letter(0, 0, &[]), 1).unwrap(),
        SendParcel::Full
    );
}

#[test]
fn attachments_fit_the_bag_and_the_slots() {
    let mut db = store();
    db.exchange(ALICE, &[(POTION, 60), (SWORD, 6)], 0)
        .unwrap()
        .unwrap();
    let bag = db.items(ALICE, Container::Inventory).unwrap();
    let potions = bag[0].db_id;
    let swords: Vec<i64> = bag[6..].iter().map(|row| row.db_id).collect();
    let ask = |letter: &[Attachment], instance, item, amount| {
        let wanted = Attachment {
            instance,
            item,
            amount,
        };
        db.may_attach(ALICE, letter, wanted).unwrap()
    };
    // Copies come from any stack, five full stacks at most.
    assert_eq!(
        ask(&[], potions, POTION, 50),
        Attach::Yes(copies(POTION, 50), 0)
    );
    assert_eq!(ask(&[], potions, POTION, 51), Attach::NoRoom);
    assert_eq!(ask(&[], potions, POTION, 61), Attach::Missing);
    assert_eq!(
        ask(&[copies(POTION, 45)], potions, POTION, 6),
        Attach::NoRoom
    );
    assert_eq!(
        ask(&[copies(POTION, 45)], potions, POTION, 16),
        Attach::Missing
    );
    assert_eq!(ask(&[], potions, POTION, 0), Attach::Missing);
    let sword = |index: usize| Attachment {
        instance: swords[index],
        item: SWORD,
        amount: 1,
    };
    let mut letter = Vec::new();
    for sword in (0..5).map(sword) {
        let answer = ask(&letter, sword.instance, SWORD, 1);
        assert_eq!(answer, Attach::Yes(sword, 0));
        letter.push(sword);
    }
    assert_eq!(ask(&letter, swords[5], SWORD, 1), Attach::NoRoom);
    assert_eq!(ask(&letter, swords[0], SWORD, 1), Attach::Missing);
    assert_eq!(ask(&letter[1..], potions, POTION, 11), Attach::NoRoom);
    assert_eq!(ask(&[], swords[0], SWORD, 2), Attach::Missing);
    assert_eq!(ask(&[], swords[0], POTION, 1), Attach::Missing);
}

#[test]
fn expiry_spares_only_items_that_were_not_taken() {
    let mut db = store();
    let mails = [(0, 0, 0), (0, 0, 7), (SWORD, 1, 7), (SWORD, 1, 0)];
    let ids: Vec<u32> = mails
        .iter()
        .map(|&(item, amount, money)| {
            let parcel = system(item, amount, money);
            db.create_parcel(ALICE, &parcel).unwrap().unwrap()
        })
        .collect();
    assert_eq!(db.full_parcels(ALICE).unwrap(), [ids[3], ids[2], ids[1]]);
    assert!(is_taken(db.claim_parcel(ALICE, ids[3]).unwrap()));
    db.connection
        .execute("UPDATE character_parcels SET sent_at=1000", [])
        .unwrap();
    assert!(db.expire_parcels(1000, 50).unwrap().is_empty());
    assert_eq!(db.expire_parcels(1001, 1).unwrap(), [ALICE]);
    assert_eq!(db.expire_parcels(1001, 50).unwrap(), [ALICE, ALICE]);
    let left = db.list_parcels(ALICE).unwrap();
    assert_eq!(left.iter().map(|p| p.id).collect::<Vec<_>>(), [ids[2]]);
    // Its money and its item are still there.
    assert!(is_taken(db.claim_parcel(ALICE, ids[2]).unwrap()));
    assert_eq!(bag(&db, ALICE), [(SWORD, 1), (SWORD, 1)]);
    assert_eq!(db.expire_parcels(1001, 50).unwrap(), [ALICE]);
    assert_eq!(bag(&db, ALICE).len(), 2);
}
