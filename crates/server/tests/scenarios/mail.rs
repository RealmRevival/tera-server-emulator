// SPDX-License-Identifier: AGPL-3.0-only
//! Mail between two characters. The raw frames are checked at the offsets the GF client reads and
//! writes, since decoding with our own schemas would accept a wrong layout.

use super::*;
use tera_database::{Attachment, Letter, NewParcel, SendParcel};

fn u16_at(frame: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes(frame[at..at + 2].try_into().unwrap()))
}

fn i32_at(frame: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(frame[at..at + 4].try_into().unwrap())
}

fn i64_at(frame: &[u8], at: usize) -> i64 {
    i64::from_le_bytes(frame[at..at + 8].try_into().unwrap())
}

/// The text whose offset stands at `at`.
fn text_at(frame: &[u8], at: usize) -> String {
    let start = u16_at(frame, at);
    let units: Vec<u16> = frame[start..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&unit| u16::from_le_bytes(unit))
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16(&units).unwrap()
}

/// Where the entries of the array whose header stands at `at` begin.
fn entries_at(frame: &[u8], at: usize) -> Vec<usize> {
    let mut entries = Vec::new();
    let mut entry = u16_at(frame, at + 2);
    while entry != 0 {
        assert_eq!(u16_at(frame, entry), entry, "an entry names its own place");
        entries.push(entry);
        entry = u16_at(frame, entry + 2);
    }
    assert_eq!(entries.len(), u16_at(frame, at));
    entries
}

/// Sends the exact bytes that follow the frame's length and opcode.
async fn send_raw(client: &mut TestClient, opcode: u16, body: &[u8]) {
    client.write(frame(opcode, body).unwrap()).await;
}

fn body(values: &[i32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

async fn open_mailbox(client: &mut TestClient) -> i32 {
    client
        .send(C_REQUEST_CONTRACT {
            Type: 8,
            ..Default::default()
        })
        .await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 8);
    contract.Id
}

fn message(name: &str) -> String {
    tera_protocol::sysmsg::format(name, &[])
}

fn gift(item_id: u32, item_amount: u32, money: i64) -> NewParcel<'static> {
    NewParcel {
        sender: "GM",
        title: "Gift",
        body: "Attached",
        money,
        item_id,
        item_amount,
    }
}

#[tokio::test]
async fn mail_frames_have_the_layout_of_the_client() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{},"max_stacks":{"777":10}}"#,
    )
    .unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (900,2,777,0,0,9,0),(901,2,888,0,1,1,7);",
        )
        .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    // A letter without anything, one with money, and one with five items.
    let send = |body: &str, money, attachments: &[Attachment]| {
        let letter = Letter {
            recipient: "Alice",
            title: "Hello",
            body,
            money,
            fee: 0,
            attachments,
        };
        let sent = db.lock().send_parcel(2, &letter, 100).unwrap();
        assert_eq!(sent, SendParcel::Sent(1));
    };
    let copies = |amount| Attachment {
        instance: 0,
        item: 777,
        amount,
    };
    send("Only text", 0, &[]);
    send("Pay day", 1234, &[]);
    let sword = Attachment {
        instance: 901,
        item: 888,
        amount: 1,
    };
    send(
        "All I have",
        0,
        &[copies(1), copies(2), sword, copies(3), copies(3)],
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!((client.mail.Unread, client.mail.ReadUnclaimed), (3, 0));
    let contract = open_mailbox(&mut client).await;

    // C_LIST_PARCEL: box, page, only unfinished mails; 13 bytes.
    send_raw(
        &mut client,
        opcode::C_LIST_PARCEL,
        &[&body(&[0, 0])[..], &[0]].concat(),
    )
    .await;
    let list = client.expect(opcode::S_LIST_PARCEL_EX).await;
    assert_eq!([8, 12, 16, 20].map(|at| i32_at(&list, at)), [0, 0, 1, 3]);
    let mails = entries_at(&list, 4);
    // Newest first: ID, type, status, money, asked money, was read.
    let seen: Vec<_> = mails
        .iter()
        .map(|&at| {
            assert_eq!(text_at(&list, at + 8), "Boris");
            assert_eq!(text_at(&list, at + 10), "Hello");
            let sent = i64_at(&list, at + 24);
            assert!((now - 5..=now + 5).contains(&sent));
            assert_eq!(i64_at(&list, at + 48), sent + 180 * 86_400);
            assert_eq!(i64_at(&list, at + 40), 0);
            assert_eq!(list[at + 56], 0);
            (
                [12, 16, 20].map(|field| i32_at(&list, at + field)),
                i64_at(&list, at + 32),
                entries_at(&list, at + 4).len(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [([3, 1, 0], 0, 5), ([2, 1, 0], 1234, 0), ([1, 0, 0], 0, 0)]
    );
    let items: Vec<_> = entries_at(&list, mails[0] + 4)
        .iter()
        .map(|&at| {
            assert_eq!((list[at + 20], i32_at(&list, at + 21)), (0, 0));
            assert_eq!(list[at + 29], 0);
            [12, 16, 25].map(|field| i32_at(&list, at + field))
        })
        .collect();
    assert_eq!(
        items,
        [
            [777, 1, 0],
            [777, 2, 0],
            [888, 1, 7],
            [777, 3, 0],
            [777, 3, 0]
        ]
    );
    let sword = entries_at(&list, mails[0] + 4)[2];
    assert_eq!(i64_at(&list, sword + 4), 901);

    // C_SHOW_PARCEL_MESSAGE: the mail; 8 bytes.
    send_raw(&mut client, opcode::C_SHOW_PARCEL_MESSAGE, &body(&[2])).await;
    let shown = client.expect(opcode::S_SHOW_PARCEL_MESSAGE).await;
    assert_eq!(
        (text_at(&shown, 4).as_str(), i32_at(&shown, 6)),
        ("Pay day", 2)
    );
    let counters = client.expect(opcode::S_PARCEL_READ_RECV_STATUS).await;
    assert_eq!((i32_at(&counters, 4), i32_at(&counters, 8)), (2, 1));
    assert_eq!((counters.len(), counters[12]), (13, 0));

    // C_RECV_PARCEL: send counter, checksum, contract, mail; 20 bytes.
    send_raw(
        &mut client,
        opcode::C_RECV_PARCEL,
        &body(&[1, 99, contract, 2]),
    )
    .await;
    let taken = client.expect(opcode::S_RECV_PARCEL).await;
    assert_eq!((taken.len(), taken[4], i32_at(&taken, 5)), (9, 1, 2));
    let purse = client.receive_next::<S_ITEMLIST>().await.Money;
    assert_eq!(purse, 101_234);
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let money = tera_protocol::sysmsg::format("SMT_LOOTED_MONEY", &[("Money", "1234")]);
    assert_eq!(client.receive::<S_SYSTEM_MESSAGE>().await.Message, money);
    client.expect(opcode::S_PARCEL_READ_RECV_STATUS).await;

    // C_DELETE_PARCEL: array, contract, sent box, then 8 bytes per mail.
    let header = [2, 0, 13, 0];
    let mut delete = header.to_vec();
    delete.extend(contract.to_le_bytes());
    delete.push(0);
    for (at, next, id) in [(13_u16, 21_u16, 2_i32), (21, 0, 3)] {
        delete.extend(at.to_le_bytes());
        delete.extend(next.to_le_bytes());
        delete.extend(id.to_le_bytes());
    }
    send_raw(&mut client, opcode::C_DELETE_PARCEL, &delete).await;
    let deleted = client.expect(opcode::S_DELETE_PARCEL).await;
    assert_eq!((deleted.len(), deleted[4], deleted[5]), (6, 0, 0));
    let refused = client.receive::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refused, message("SMT_CANT_CHECK_BECAUSE_REG_ITEM"));
    client.expect(opcode::S_PARCEL_READ_RECV_STATUS).await;
    let left = db.lock().list_parcels(1).unwrap();
    let ids: Vec<_> = left.iter().map(|parcel| parcel.id).collect();
    assert_eq!(ids, [3, 1]);

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn mail_of_others_and_a_closed_mailbox_give_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let secret = db
        .lock()
        .create_parcel(2, &gift(777, 2, 5))
        .unwrap()
        .unwrap();
    let own = db
        .lock()
        .create_parcel(1, &gift(777, 2, 5))
        .unwrap()
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let take = |contract, id| C_RECV_PARCEL {
        ContractId: contract,
        Id: id,
    };
    let delete = |contract, id| C_DELETE_PARCEL {
        Ids: vec![ParcelIdEntry { Id: id }],
        ContractId: contract,
        SentBox: false,
    };
    // Without the window no request is answered, nor is somebody else's text.
    alice.send(take(1, own)).await;
    alice.send(delete(1, own)).await;
    alice.send(C_SHOW_PARCEL_MESSAGE { Id: secret }).await;
    let contract = open_mailbox(&mut alice).await;
    alice.send(take(contract, secret)).await;
    let refused = alice.receive::<S_RECV_PARCEL>().await;
    assert_eq!((refused.Success, refused.Id), (false, secret));
    assert_eq!(
        alice.receive::<S_SYSTEM_MESSAGE>().await.Message,
        message("SMT_CANNOT_RECEIVE_ITEM")
    );
    alice.expect(opcode::S_PARCEL_READ_RECV_STATUS).await;
    alice.send(delete(contract, secret)).await;
    assert!(!alice.receive::<S_DELETE_PARCEL>().await.Success);
    alice.expect(opcode::S_SYSTEM_MESSAGE).await;
    alice.expect(opcode::S_PARCEL_READ_RECV_STATUS).await;

    // Two requests at once for the same mail pay once.
    alice.send(take(contract, own)).await;
    alice.send(take(contract, own)).await;
    assert!(alice.receive::<S_RECV_PARCEL>().await.Success);
    assert!(!alice.receive_next::<S_RECV_PARCEL>().await.Success);
    assert_eq!(
        alice.receive::<S_SYSTEM_MESSAGE>().await.Message,
        message("SMT_PARCEL_PE_PAID")
    );
    assert_eq!(db.lock().money(1).unwrap(), 100_005);
    assert_eq!(db.lock().waiting_parcels(2).unwrap(), (1, 0));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_parcel_reaches_the_other_character_with_the_attached_items() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
             VALUES (1,777,0,0,5),(1,888,0,1,1);",
        )
        .unwrap();
    std::fs::write(
        temp.path().join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{},"untradable":[888]}"#,
    )
    .unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let stacks = |db: &Database| {
        let items = db.lock().items(1, tera_database::Container::Inventory);
        items
            .unwrap()
            .into_iter()
            .map(|item| (item.db_id as u64, item.template, item.amount))
            .collect::<Vec<_>>()
    };
    let (plain, bound) = (stacks(&db)[0].0, stacks(&db)[1].0);

    alice
        .send(C_REQUEST_CONTRACT {
            Type: 8,
            ..Default::default()
        })
        .await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 8);
    let attach = |stack: u64, item: u32, amount: u32| C_SET_SEND_PARCEL_ITEM {
        ContractId: contract.Id,
        DbId: stack,
        ItemId: item,
        Amount: amount,
    };
    let letter = |to: &str| C_SEND_PARCEL {
        Recipient: to.into(),
        Title: "Supplies".into(),
        Body: "For the road".into(),
        ContractId: contract.Id,
    };
    let message = |name: &str| tera_protocol::sysmsg::format(name, &[]);

    // An item that cannot be passed on is refused when attached.
    alice.send(attach(bound, 888, 1)).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_CANNOT_PARCEL_THISITEM"));
    // So is more than the stack holds, and nothing leaves the bag.
    alice.send(attach(plain, 777, 6)).await;
    alice.send(letter("Boris")).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(refused.Message, message("SMT_CANNOT_PARCEL_THISITEM"));
    alice.send(attach(plain, 777, 2)).await;
    for (to, answer) in [
        ("Nobody", "SMT_CANNOT_SENDPARCEL_NO_RECEIVER"),
        ("Alice", "SMT_CANNOT_SENDPARCEL_MYSELF"),
    ] {
        alice.send(letter(to)).await;
        let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
        assert_eq!(refused.Message, message(answer));
    }
    assert_eq!(stacks(&db), [(plain, 777, 5), (bound, 888, 1)]);

    alice.send(letter("boris")).await;
    let sent = alice.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(sent.Message, message("SMT_SENDPARCEL_OK"));
    let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (8, contract.Id));
    assert_eq!(stacks(&db), [(plain, 777, 3), (bound, 888, 1)]);

    let waiting = boris.receive_next::<S_PARCEL_READ_RECV_STATUS>().await;
    assert_eq!((waiting.Unread, waiting.ReadUnclaimed), (1, 0));
    let parcel = db.lock().list_parcels(2).unwrap().remove(0);
    assert_eq!(
        (parcel.sender.as_str(), parcel.title.as_str()),
        ("Alice", "Supplies")
    );
    assert_eq!((parcel.items[0].item, parcel.items[0].amount), (777, 2));
    // The contract ended with the parcel, so a repeated send does nothing.
    alice.send(letter("Boris")).await;
    alice.send(C_LIST_PARCEL::default()).await;
    alice.receive_next::<S_LIST_PARCEL_EX>().await;
    assert_eq!(db.lock().list_parcels(2).unwrap().len(), 1);
    drop(alice);
    drop(boris);
    server.await.unwrap();
}
