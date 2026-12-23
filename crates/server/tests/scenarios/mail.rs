// SPDX-License-Identifier: AGPL-3.0-only
//! Mail between two characters. The raw frames are checked at the offsets the GF client reads and
//! writes, since decoding with our own schemas would accept a wrong layout.

use super::*;
use tera_database::{Attachment, Letter, MailLimits, NewParcel, SendParcel};

const LIMITS: MailLimits = MailLimits {
    mailbox: 100,
    account: 20,
};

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
        let sent = db.lock().send_parcel(2, &letter, LIMITS).unwrap();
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

    // The other box, with values that differ in every field: 13 mails sent, 11 of them read.
    for _ in 0..13 {
        let letter = Letter {
            recipient: "Boris",
            title: "Hello",
            body: "",
            money: 0,
            fee: 0,
            attachments: &[],
        };
        let sent = db.lock().send_parcel(1, &letter, LIMITS).unwrap();
        assert_eq!(sent, SendParcel::Sent(2));
    }
    for id in 4..15 {
        db.lock().open_parcel(2, id).unwrap().unwrap();
    }
    let list = |only: u8| [&body(&[1, 1])[..], &[only]].concat();
    send_raw(&mut client, opcode::C_LIST_PARCEL, &list(0)).await;
    let all = client.expect(opcode::S_LIST_PARCEL_EX).await;
    assert_eq!([8, 12, 16, 20].map(|at| i32_at(&all, at)), [1, 1, 2, 13]);
    let mails = entries_at(&all, 4);
    let last = mails[2];
    assert_eq!(text_at(&all, last + 8), "Boris");
    assert_eq!([12, 20].map(|at| i32_at(&all, last + at)), [4, 2]);
    assert_eq!(all[last + 56], 1);
    // Only unfinished ones: two on one page, so page 1 does not exist.
    send_raw(&mut client, opcode::C_LIST_PARCEL, &list(1)).await;
    let open = client.expect(opcode::S_LIST_PARCEL_EX).await;
    assert_eq!([8, 12, 16, 20].map(|at| i32_at(&open, at)), [1, 0, 1, 13]);
    assert_eq!(entries_at(&open, 4).len(), 2);

    // Deleting there fails for a mail of the other box (box 1, success 0) and works for a sent
    // one; received mail answers box 0, success 1.
    for (sent_box, id, success) in [(1, 1, 0), (1, 4, 1), (0, 1, 1)] {
        let mut delete = vec![1, 0, 13, 0];
        delete.extend(contract.to_le_bytes());
        delete.push(sent_box);
        delete.extend([13, 0, 0, 0]);
        delete.extend(i32::to_le_bytes(id));
        if (sent_box, id) == (0, 1) {
            db.lock().open_parcel(1, 1).unwrap().unwrap();
        }
        send_raw(&mut client, opcode::C_DELETE_PARCEL, &delete).await;
        let deleted = client.expect(opcode::S_DELETE_PARCEL).await;
        assert_eq!((deleted[4], deleted[5]), (sent_box, success), "mail {id}");
        client.expect(opcode::S_SYSTEM_MESSAGE).await;
        client.expect(opcode::S_PARCEL_READ_RECV_STATUS).await;
    }

    // C_SEND_PARCEL: stamp, three text offsets, contract, then the texts.
    let mut send = body(&[1, 99]);
    let texts = ["Boris", "Title", "And the text"].map(|text| {
        let units = text.encode_utf16().chain([0]);
        units.flat_map(u16::to_le_bytes).collect::<Vec<u8>>()
    });
    let mut at = 22_u16;
    for text in &texts {
        send.extend(at.to_le_bytes());
        at += text.len() as u16;
    }
    send.extend(contract.to_le_bytes());
    texts.iter().for_each(|text| send.extend(text));
    send_raw(&mut client, opcode::C_SEND_PARCEL, &send).await;
    let sent = client.expect(opcode::S_SEND_PARCEL).await;
    assert_eq!((sent.len(), sent[4], i32_at(&sent, 5)), (9, 1, 0));
    let arrived = db.lock().list_parcels(2).unwrap().remove(0);
    assert_eq!(
        (arrived.title.as_str(), arrived.body.as_str()),
        ("Title", "And the text")
    );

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
    assert_eq!(purse(&db, 1), 100_005);
    assert_eq!(db.lock().waiting_parcels(2).unwrap(), (1, 0));
    drop(alice);
    server.await.unwrap();
}

fn purse(db: &Database, owner: i32) -> i64 {
    db.lock().money(owner).unwrap()
}

/// Alice with 24 potions (item 777, ten to a stack, worth 1,000 each), an enchanted sword (888,
/// worth 25,050) and an untradable one (889), in slots 0 to 4.
async fn draft_world(temp: &Path) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let path = temp.join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.join("item_metadata.json"),
        r#"{"equipment":{},"categories":{},"cooldowns":{},"untradable":[889],
            "max_stacks":{"777":10},"buy_prices":{"777":1000,"888":25050}}"#,
    )
    .unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (900,1,777,0,0,10,0),(901,1,777,0,1,10,0),(902,1,777,0,2,4,0),
                    (903,1,888,0,3,1,9),(904,1,889,0,4,1,0);",
        )
        .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    (db, address, server)
}

fn bag(db: &Database, owner: i32) -> Vec<(u32, u32, u32)> {
    let items = db
        .lock()
        .items(owner, tera_database::Container::Inventory)
        .unwrap();
    let row = |item: tera_database::Item| (item.template, item.amount, item.enchant);
    items.into_iter().map(row).collect()
}

pub(super) fn attach(
    contract: i32,
    instance: u64,
    item: u32,
    amount: i32,
) -> C_SET_SEND_PARCEL_ITEM {
    C_SET_SEND_PARCEL_ITEM {
        ContractId: contract,
        DbId: instance,
        ItemId: item,
        Amount: amount,
    }
}

fn letter(contract: i32, to: &str) -> C_SEND_PARCEL {
    C_SEND_PARCEL {
        Recipient: to.into(),
        Title: "Supplies".into(),
        Body: "For the road".into(),
        ContractId: contract,
    }
}

/// Opens the mailbox and starts a mail with contents.
pub(super) async fn start_parcel(client: &mut TestClient) -> i32 {
    let contract = open_mailbox(client).await;
    client
        .send(C_SET_SEND_PARCEL_TYPE {
            ContractId: contract,
            Type: 1,
        })
        .await;
    client.expect(opcode::S_SET_SEND_PARCEL_ITEM).await;
    client.expect(opcode::S_SET_SEND_PARCEL_MONEY).await;
    client.expect(opcode::S_SEND_PARCEL_TAX).await;
    contract
}

async fn fee(client: &mut TestClient) -> i64 {
    client.receive::<S_SEND_PARCEL_TAX>().await.Fee
}

/// The answer to a sent letter: the frame's flag and error, and the message.
async fn answer(client: &mut TestClient) -> (bool, i32, String) {
    let sent = client.receive_next::<S_SEND_PARCEL>().await;
    let message = client.receive::<S_SYSTEM_MESSAGE>().await.Message;
    (sent.Success, sent.Error, message)
}

#[tokio::test]
async fn draft_frames_have_the_layout_of_the_client() {
    let temp = tempfile::tempdir().unwrap();
    let (_db, address, server) = draft_world(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    let contract = open_mailbox(&mut alice).await;

    // C_SET_SEND_PARCEL_TYPE: contract, type; 12 bytes. The answer empties slots and money.
    send_raw(
        &mut alice,
        opcode::C_SET_SEND_PARCEL_TYPE,
        &body(&[contract, 1]),
    )
    .await;
    let empty = alice.expect(opcode::S_SET_SEND_PARCEL_ITEM).await;
    assert_eq!(
        (empty.len(), empty[4], i32_at(&empty, 5)),
        (35, 1, contract)
    );
    assert!(empty[9..].iter().all(|&byte| byte == 0));
    let money = alice.expect(opcode::S_SET_SEND_PARCEL_MONEY).await;
    assert_eq!(
        (money.len(), money[4], i32_at(&money, 5)),
        (17, 1, contract)
    );
    assert_eq!(i64_at(&money, 9), 0);
    let tax = alice.expect(opcode::S_SEND_PARCEL_TAX).await;
    assert_eq!(
        (tax.len(), i32_at(&tax, 4), i64_at(&tax, 8)),
        (16, contract, 50)
    );

    // C_SET_SEND_PARCEL_ITEM: stamp, contract, instance, item, amount; 32 bytes.
    let put = |amount| body(&[1, 99, contract, 903, 0, 888, amount]);
    send_raw(&mut alice, opcode::C_SET_SEND_PARCEL_ITEM, &put(1)).await;
    let added = alice.expect(opcode::S_SET_SEND_PARCEL_ITEM).await;
    assert_eq!((added[4], i64_at(&added, 9)), (1, 903));
    // Item, amount, unidentified grade and enchant.
    assert_eq!(
        [17, 21, 26, 30].map(|at| i32_at(&added, at)),
        [888, 1, 0, 9]
    );
    assert_eq!((added[25], added[34]), (0, 0));
    // One percent of 25,050 copper.
    assert_eq!(fee(&mut alice).await, 300);
    send_raw(&mut alice, opcode::C_SET_SEND_PARCEL_ITEM, &put(-1)).await;
    let removed = alice.expect(opcode::S_SET_SEND_PARCEL_ITEM).await;
    assert_eq!((removed[4], i64_at(&removed, 9)), (1, 903));
    assert_eq!([17, 21].map(|at| i32_at(&removed, at)), [888, -1]);
    assert_eq!(fee(&mut alice).await, 50);

    // C_SET_SEND_PARCEL_MONEY: stamp, contract, i64; 24 bytes.
    let pay = body(&[1, 99, contract, 1234, 0]);
    send_raw(&mut alice, opcode::C_SET_SEND_PARCEL_MONEY, &pay).await;
    let money = alice.expect(opcode::S_SET_SEND_PARCEL_MONEY).await;
    assert_eq!((money[4], i64_at(&money, 9)), (1, 1234));
    assert_eq!(fee(&mut alice).await, 62);

    // C_CLEAR_SEND_PARCEL and C_CLOSE_SEND_PARCEL: contract; 8 bytes.
    send_raw(&mut alice, opcode::C_CLEAR_SEND_PARCEL, &body(&[contract])).await;
    assert_eq!(fee(&mut alice).await, 50);
    send_raw(&mut alice, opcode::C_CLOSE_SEND_PARCEL, &body(&[contract])).await;

    alice.send(letter(contract, "Nobody")).await;
    let refused = alice.expect(opcode::S_SEND_PARCEL).await;
    assert_eq!((refused.len(), refused[4], i32_at(&refused, 5)), (9, 0, 1));
    alice.expect(opcode::S_SYSTEM_MESSAGE).await;

    // C_RETURN_PARCEL: stamp, contract, mail; 20 bytes.
    let back = body(&[1, 99, contract, 7]);
    send_raw(&mut alice, opcode::C_RETURN_PARCEL, &back).await;
    let refused = alice.expect(opcode::S_RETURN_PARCEL).await;
    assert_eq!((refused.len(), refused[4], i32_at(&refused, 5)), (9, 0, 7));
    assert_eq!(
        alice.receive::<S_SYSTEM_MESSAGE>().await.Message,
        message("SMT_PARCEL_CANT_SENDING_BACK")
    );
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_parcel_carries_items_and_money_for_a_fee() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = draft_world(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    boris.expect(opcode::S_SPAWN_USER).await;
    let before = bag(&db, 1);

    // A letter has no room for contents, and only the open window counts.
    let contract = open_mailbox(&mut alice).await;
    alice.send(attach(contract, 903, 888, 1)).await;
    let pay = |money| C_SET_SEND_PARCEL_MONEY {
        ContractId: contract,
        Money: money,
    };
    alice.send(pay(5)).await;
    alice.send(letter(contract + 1, "Boris")).await;
    let kind = C_SET_SEND_PARCEL_TYPE {
        ContractId: contract,
        Type: 1,
    };
    alice.send(kind).await;
    alice.expect(opcode::S_SET_SEND_PARCEL_ITEM).await;
    alice.expect(opcode::S_SET_SEND_PARCEL_MONEY).await;
    assert_eq!(fee(&mut alice).await, 50);

    // Forged instances, items and amounts stay out.
    for (instance, item, amount) in [
        (904, 889, 1),
        (903, 777, 1),
        (903, 888, 2),
        (999, 888, 1),
        (900, 777, 25),
        (900, 777, i32::MAX),
        (900, 777, 0),
    ] {
        alice.send(attach(contract, instance, item, amount)).await;
        let name = format!("@item:{item}");
        let refused =
            tera_protocol::sysmsg::format("SMT_CANNOT_PARCEL_THISITEM", &[("ItemName", &name)]);
        assert_eq!(alice.receive::<S_SYSTEM_MESSAGE>().await.Message, refused);
        assert!(!alice.receive::<S_SET_SEND_PARCEL_ITEM>().await.Success);
        assert_eq!(fee(&mut alice).await, 50);
    }
    for (money, accepted) in [
        (-1, false),
        (100_001, false),
        (i64::MAX, false),
        (7_050, true),
    ] {
        alice.send(pay(money)).await;
        let answer = alice.receive::<S_SET_SEND_PARCEL_MONEY>().await;
        let shown = if accepted { money } else { 0 };
        assert_eq!((answer.Success, answer.Money), (accepted, shown));
        fee(&mut alice).await;
    }
    // Copies come from several stacks and are named without an instance.
    alice.send(attach(contract, 902, 777, 20)).await;
    let added = alice.receive::<S_SET_SEND_PARCEL_ITEM>().await;
    assert_eq!((added.Success, added.DbId, added.Amount), (true, 0, 20));
    assert_eq!(fee(&mut alice).await, 50 + 70 + 200);
    for removed in [-21, i32::MIN] {
        alice.send(attach(contract, 0, 777, removed)).await;
        assert!(!alice.receive::<S_SET_SEND_PARCEL_ITEM>().await.Success);
        fee(&mut alice).await;
    }
    alice.send(attach(contract, 0, 777, -8)).await;
    assert!(alice.receive::<S_SET_SEND_PARCEL_ITEM>().await.Success);
    assert_eq!(fee(&mut alice).await, 50 + 70 + 120);
    alice.send(attach(contract, 903, 888, 1)).await;
    alice.receive::<S_SET_SEND_PARCEL_ITEM>().await;
    assert_eq!(fee(&mut alice).await, 50 + 70 + 120 + 250);
    // Nothing has left the bag yet.
    assert_eq!(bag(&db, 1), before);

    // A refused letter keeps its contents and costs nothing.
    alice.send(letter(contract, "Nobody")).await;
    let text = message("SMT_CANNOT_SENDPARCEL_NO_RECEIVER");
    assert_eq!(answer(&mut alice).await, (false, 1, text));
    alice.send(letter(contract, "alice")).await;
    assert_eq!(
        alice.receive::<S_SYSTEM_MESSAGE>().await.Message,
        message("SMT_CANNOT_SENDPARCEL_MYSELF")
    );
    let money = purse(&db, 1);
    alice.send(letter(contract, "boris")).await;
    let text = message("SMT_SENDPARCEL_OK");
    assert_eq!(answer(&mut alice).await, (true, 0, text));
    // The draft is empty again and the window stays open.
    assert_eq!(alice.receive::<S_SET_SEND_PARCEL_ITEM>().await.ItemId, 0);
    alice.expect(opcode::S_SET_SEND_PARCEL_MONEY).await;
    assert_eq!(fee(&mut alice).await, 50);
    assert_eq!(purse(&db, 1), money - 7_050 - 490);
    assert_eq!(bag(&db, 1), [(777, 8, 0), (777, 4, 0), (889, 1, 0)]);
    alice.send(letter(contract, "Boris")).await;
    assert!(answer(&mut alice).await.0);
    assert_eq!(purse(&db, 1), money - 7_050 - 490 - 50);
    alice
        .send(C_LIST_PARCEL {
            Box: 1,
            ..Default::default()
        })
        .await;
    let sent = alice.receive_next::<S_LIST_PARCEL_EX>().await;
    assert_eq!((sent.Box, sent.Total), (1, 2));
    assert_eq!(sent.Parcels[1].Other, "Boris");

    // Boris hears of both, and takes everything at once.
    for unread in [1, 2] {
        let counters = boris.receive::<S_PARCEL_READ_RECV_STATUS>().await;
        assert_eq!((counters.Unread, counters.ReadUnclaimed), (unread, 0));
    }
    let mailbox = open_mailbox(&mut boris).await;
    send_raw(
        &mut boris,
        opcode::C_RECV_PARCEL_ALL,
        &body(&[1, 99, mailbox]),
    )
    .await;
    let all = boris.expect(opcode::S_RECV_PARCEL_ALL).await;
    assert_eq!((all.len(), all[4]), (5, 1));
    let popups = [(777, 10, 0), (777, 2, 0), (888, 1, 9)];
    for (item, amount, enchant) in popups {
        let popup = boris.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
        assert_eq!(
            (popup.Item, popup.Amount, popup.EnchantCount),
            (item, amount, enchant)
        );
    }
    let counters = boris.receive_next::<S_PARCEL_READ_RECV_STATUS>().await;
    assert_eq!((counters.Unread, counters.ReadUnclaimed), (1, 0));
    assert_eq!(bag(&db, 2), [(777, 10, 0), (777, 2, 0), (888, 1, 9)]);
    assert_eq!(purse(&db, 2), 107_050);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_blocked_player_sees_a_full_mailbox() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = draft_world(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    let block = C_BLOCK_USER {
        Name: "Alice".into(),
        ServerId: 2800,
    };
    boris.send(block).await;
    boris.receive_next::<S_USER_BLOCK_LIST>().await;
    let contract = start_parcel(&mut alice).await;
    alice.send(attach(contract, 903, 888, 1)).await;
    alice.expect(opcode::S_SET_SEND_PARCEL_ITEM).await;
    fee(&mut alice).await;
    let before = (purse(&db, 1), bag(&db, 1));
    alice.send(letter(contract, "Boris")).await;
    let text = message("SMT_CANNOT_SENDPARCEL_LIST_FULL");
    assert_eq!(answer(&mut alice).await, (false, 2, text));
    assert_eq!((purse(&db, 1), bag(&db, 1)), before);
    assert!(db.lock().list_parcels(2).unwrap().is_empty());
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn an_attachment_that_left_the_bag_stops_the_letter() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = draft_world(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    let contract = start_parcel(&mut alice).await;
    for (instance, item, amount) in [(903, 888, 1), (900, 777, 24)] {
        alice.send(attach(contract, instance, item, amount)).await;
        assert!(alice.receive::<S_SET_SEND_PARCEL_ITEM>().await.Success);
        fee(&mut alice).await;
    }
    // One potion is used up; then the potions are back and the sword goes to the bank.
    let exchange = |amount| {
        let changed = db.lock().exchange(1, &[(777, amount)], 0).unwrap();
        changed.unwrap()
    };
    let to_bank = tera_database::MoveItem {
        from: tera_database::ItemSlot {
            container: tera_database::Container::Inventory,
            slot: 3,
        },
        to: tera_database::Container::Vault,
        destination: Some(0),
        swap: false,
        expected_id: Some(903),
    };
    exchange(-1);
    let text = message("SMT_SENDPARCEL_FAIL");
    alice.send(letter(contract, "Boris")).await;
    assert_eq!(answer(&mut alice).await, (false, 0, text.clone()));
    exchange(1);
    db.lock().move_item(1, to_bank).unwrap().unwrap();
    let (money, items) = (purse(&db, 1), bag(&db, 1));
    alice.send(letter(contract, "Boris")).await;
    assert_eq!(answer(&mut alice).await, (false, 0, text));
    assert_eq!((purse(&db, 1), bag(&db, 1)), (money, items));
    assert!(db.lock().list_parcels(2).unwrap().is_empty());
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_player_who_disconnects_while_sending_loses_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = draft_world(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let contract = start_parcel(&mut alice).await;
    alice.send(attach(contract, 903, 888, 1)).await;
    alice.send(letter(contract, "Boris")).await;
    drop(alice);
    let mut boris = TestClient::connect(address, "second", 2).await;
    let mailbox = open_mailbox(&mut boris).await;
    let arrived = db.lock().list_parcels(2).unwrap();
    let swords = |owner| bag(&db, owner).iter().filter(|row| row.0 == 888).count();
    if let Some(parcel) = arrived.first() {
        // It was sent before the connection ended: item, fee and mail agree.
        assert_eq!((arrived.len(), swords(1)), (1, 0));
        assert_eq!(purse(&db, 1), 100_000 - 300);
        let take = C_RECV_PARCEL {
            ContractId: mailbox,
            Id: parcel.id,
        };
        boris.send(take).await;
        assert!(boris.receive_next::<S_RECV_PARCEL>().await.Success);
        assert_eq!(swords(2), 1);
    } else {
        assert_eq!(swords(1), 1);
        assert_eq!(purse(&db, 1), 100_000);
    }
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn taking_several_mails_stops_at_the_first_that_does_not_fit() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = draft_world(temp.path()).await;
    let system = |item, amount, money| {
        let parcel = gift(item, amount, money);
        let id = db.lock().create_parcel(2, &parcel).unwrap();
        id.unwrap()
    };
    let ids = [
        system(888, 1, 0),
        system(888, 5, 9),
        system(0, 0, 0),
        system(0, 0, 40),
    ];
    // Boris has three free slots.
    let slots = db
        .lock()
        .container_slots(2, tera_database::Container::Inventory)
        .unwrap();
    let stock: Vec<_> = (3..slots).map(|slot| (100 + slot, 1)).collect();
    db.lock().exchange(2, &stock, 0).unwrap().unwrap();
    let mut boris = TestClient::connect(address, "second", 2).await;
    let mailbox = open_mailbox(&mut boris).await;

    // C_RECV_PARCEL_EX: stamp, array, contract, then 8 bytes per mail. The letter is passed over.
    let mut selected = body(&[1, 99]);
    selected.extend([4, 0, 20, 0]);
    selected.extend(mailbox.to_le_bytes());
    let order = [ids[3], ids[2], ids[1], ids[0]];
    for (index, id) in order.iter().enumerate() {
        let at = 20 + 8 * index as u16;
        let next = if index == 3 { 0 } else { at + 8 };
        selected.extend(at.to_le_bytes());
        selected.extend(next.to_le_bytes());
        selected.extend(id.to_le_bytes());
    }
    send_raw(&mut boris, opcode::C_RECV_PARCEL_EX, &selected).await;
    let taken = boris.expect(opcode::S_RECV_PARCEL_EX).await;
    let entries: Vec<_> = entries_at(&taken, 4)
        .iter()
        .map(|&at| (i32_at(&taken, at + 5) as u32, taken[at + 4]))
        .collect();
    assert_eq!(
        entries,
        [(ids[3], 1), (ids[2], 0), (ids[1], 0), (ids[0], 0)]
    );
    let full = message("SMT_INVEN_FULL");
    while boris.receive_next::<S_SYSTEM_MESSAGE>().await.Message != full {}
    assert_eq!(purse(&db, 2), 100_040);

    // All: the newest comes first and still does not fit, so nothing more is taken.
    let all = C_RECV_PARCEL_ALL {
        ContractId: mailbox,
    };
    boris.send(all.clone()).await;
    assert!(!boris.receive_next::<S_RECV_PARCEL_ALL>().await.Success);
    assert_eq!(db.lock().full_parcels(2, 9).unwrap(), [ids[1], ids[0]]);
    db.lock()
        .exchange(
            2,
            &stock[..3].iter().map(|row| (row.0, -1)).collect::<Vec<_>>(),
            0,
        )
        .unwrap()
        .unwrap();
    boris.send(all).await;
    assert!(boris.receive_next::<S_RECV_PARCEL_ALL>().await.Success);
    assert!(db.lock().full_parcels(2, 9).unwrap().is_empty());
    assert_eq!(purse(&db, 2), 100_049);
    let swords = bag(&db, 2).into_iter().filter(|row| row.0 == 888);
    assert_eq!(swords.count(), 6);
    let alice = TestClient::connect(address, "first", 1).await;
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn expired_mail_disappears_unless_items_wait_in_it() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    for (item, amount, money) in [(0, 0, 0), (0, 0, 40), (888, 1, 9)] {
        let parcel = gift(item, amount, money);
        db.lock().create_parcel(1, &parcel).unwrap().unwrap();
    }
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE character_parcels SET sent_at=sent_at-180*86400-5",
            [],
        )
        .unwrap();
    let recent = db.lock().create_parcel(1, &gift(0, 0, 0)).unwrap().unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 1).await;
    // The first sweep runs when the world starts.
    for _ in 0..100 {
        if db.lock().list_parcels(1).unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut client = TestClient::connect(address, "first", 1).await;
    client.send(C_LIST_PARCEL::default()).await;
    let list = client.receive::<S_LIST_PARCEL_EX>().await;
    let ids: Vec<_> = list.Parcels.iter().map(|mail| mail.Id).collect();
    assert_eq!(ids, [recent, 3]);
    assert_eq!(purse(&db, 1), 100_000);
    drop(client);
    server.await.unwrap();
}

async fn attached(client: &mut TestClient) -> bool {
    client
        .receive_next::<S_SET_SEND_PARCEL_ITEM>()
        .await
        .Success
}

async fn open_window(client: &mut TestClient, kind: i32) -> i32 {
    let request = C_REQUEST_CONTRACT {
        Type: kind,
        ..Default::default()
    };
    client.send(request).await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, kind);
    contract.Id
}

/// Reads on until the refusal of an item that another window uses.
async fn in_use(client: &mut TestClient) {
    let text = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(text, message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT"));
}

const WEAPON: u32 = 299012;
const TWIN: u32 = 299011;
const CLOTH: u32 = 700;
/// Evolves at +1, bound or not.
const EVOLVING: u32 = 117865;
/// Its shop sells [`GEAR`] for five.
const TOKEN: u32 = 98309;
const GEAR: u32 = 19740;

/// Alice with a damaged weapon (100), two equal ones (101, 102), two stacks of cloth (103, 104),
/// tokens (105) and gear that can evolve (106), next to a merchant who buys TWIN.
async fn windows_world(
    temp: &Path,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let path = temp.join("test.db");
    let db = empty_inventory_fixture(&path);
    let file = |name: &str, text: &str| std::fs::write(temp.join(name), text).unwrap();
    file(
        "item_metadata.json",
        r#"{"equipment":{},"cooldowns":{},"categories":{"299011":"dual","299012":"dual"},
            "enchant_rows":{"299011":10100,"299012":1117},"enchant_limits":{"10100":12,"1117":15},
            "repair_rows":{"299012":1117},"decompositions":{"299011":900,"700":900},
            "max_stacks":{"700":100,"98309":10,"800":100}}"#,
    );
    file(
        "decompositions.json",
        r#"[{"Id":900,"Fixed":[{"Enchant":0,"ItemId":800,"Amount":2}]}]"#,
    );
    file(
        "item_use.json",
        r#"[{"TemplateId":98309,"Name":"","Category":"etc","CombatItemType":"MEDAL_USEABLE",
             "LinkSkillId":0,"VehicleId":0}]"#,
    );
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (100,1,299012,0,0,1),(101,1,299011,0,1,1),(102,1,299011,0,2,1),
                    (103,1,700,0,3,5),(104,1,700,0,4,5),(105,1,98309,0,5,8);
             INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (106,1,117865,0,6,1,1);
             INSERT INTO item_upgrades(instance,damaged) VALUES (100,1);",
        )
        .unwrap();
    let rules = temp.join("rules.json");
    file(
        "rules.json",
        r#"{"Storefronts": [{"Name": "Supplies", "ZoneId": 5,
            "Position": [16260.0, 1253.0, -4410.0], "Radius": 250.0,
            "Offers": [{"ItemId": 299011, "SellPrice": 500}]}]}"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 2).await;
    (db, address, server)
}

fn dismantle(contract: i32, items: &[(u64, u32)]) -> C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT {
    let entry = |&(db_id, item): &(u64, u32)| DismantleItem {
        DbId: db_id,
        ItemId: item as i32,
        Amount: 1,
    };
    C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT {
        Items: items.iter().map(entry).collect(),
        ContractId: contract,
    }
}

/// Puts the TWIN in this slot of the bag into the merchant's basket.
fn sale(store: i32, slot: u32) -> C_STORE_SELL_ADD_BASKET {
    C_STORE_SELL_ADD_BASKET {
        GameId: player_game_id(1),
        ContractId: store,
        Items: vec![SellBasketItem {
            ItemId: TWIN,
            Amount: 1,
            Pocket: 0,
            Slot: slot,
        }],
    }
}

async fn listed(client: &mut TestClient) -> Vec<u64> {
    let answer = client
        .receive_next::<S_RP_ADD_ITEM_TO_DECOMPOSITION_CONTRACT>()
        .await;
    answer.Items.iter().map(|item| item.DbId).collect()
}

#[tokio::test]
async fn no_window_works_on_an_attached_item() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = windows_world(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    let mailbox = start_parcel(&mut alice).await;
    let attachments = [
        (100, WEAPON, 1),
        (101, TWIN, 1),
        (103, CLOTH, 2),
        (105, TOKEN, 1),
        (106, EVOLVING, 1),
    ];
    for (instance, item, amount) in attachments {
        alice.send(attach(mailbox, instance, item, amount)).await;
        assert!(attached(&mut alice).await, "{instance}");
        fee(&mut alice).await;
    }

    let enchanting = open_window(&mut alice, 88).await;
    let enchant = |db_id, item: u32| C_REGISTER_ENCHANT_ITEM {
        ContractId: enchanting,
        DbId: db_id,
        ItemId: item as i32,
    };
    alice.send(enchant(101, TWIN)).await;
    in_use(&mut alice).await;
    let repairing = open_window(&mut alice, 95).await;
    let repair = C_REGISTER_REPAIR_ITEM {
        ContractId: repairing,
        DbId: 100,
        ItemId: WEAPON as i32,
    };
    alice.send(repair).await;
    in_use(&mut alice).await;
    // Mailed cloth comes from any stack, so neither is dismantled.
    let dismantling = open_window(&mut alice, 90).await;
    let items = [(101, TWIN), (103, CLOTH), (104, CLOTH), (102, TWIN)];
    alice.send(dismantle(dismantling, &items)).await;
    in_use(&mut alice).await;
    assert_eq!(listed(&mut alice).await, [102]);
    // An equal item that is not attached is free.
    alice.send(enchant(102, TWIN)).await;
    alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;

    let evolving = open_window(&mut alice, 89).await;
    let register = C_REGISTER_EVOLUTION_ITEM {
        ContractId: evolving,
        DbId: 106,
        ItemId: EVOLVING as i32,
    };
    alice.send(register).await;
    in_use(&mut alice).await;
    let evolve = C_REQUEST_EVOLUTION {
        ContractId: evolving,
        DbId: 106,
        ItemId: EVOLVING as i32,
    };
    alice.send(evolve).await;
    in_use(&mut alice).await;
    let store = open_window(&mut alice, 9).await;
    alice.receive_next::<S_STORE_BASKET>().await;
    alice.send(sale(store, 1)).await;
    in_use(&mut alice).await;

    // The shop does not take tokens that are in the mail.
    let use_token = C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: TOKEN,
        ..Default::default()
    };
    alice.send(use_token).await;
    let shop = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    let basket = C_MEDAL_STORE_BUY_ADD_BASKET {
        GameId: player_game_id(1),
        ContractId: shop,
        ItemId: GEAR,
        Amount: 1,
    };
    alice.send(basket).await;
    let pay = C_MEDAL_STORE_COMMIT {
        GameId: player_game_id(1),
        ContractId: shop,
    };
    alice.send(pay).await;
    in_use(&mut alice).await;

    // All of it is still there for the letter.
    alice.send(letter(mailbox, "Boris")).await;
    assert!(answer(&mut alice).await.0);
    let rest = [(TWIN, 1, 0), (CLOTH, 3, 0), (CLOTH, 5, 0), (TOKEN, 7, 0)];
    assert_eq!(bag(&db, 1), rest);
    let parcel = db.lock().list_parcels(2).unwrap()[0].id;
    db.lock().claim_parcel(2, parcel).unwrap();
    let weapon = db.lock().item(2, 100).unwrap().unwrap();
    assert!(weapon.damaged, "damage travels with the item");
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn an_item_in_another_window_is_not_attached() {
    let temp = tempfile::tempdir().unwrap();
    let (_db, address, server) = windows_world(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    let enchanting = open_window(&mut alice, 88).await;
    let enchant = C_REGISTER_ENCHANT_ITEM {
        ContractId: enchanting,
        DbId: 101,
        ItemId: TWIN as i32,
    };
    alice.send(enchant).await;
    alice.receive_next::<S_REGISTER_ENCHANT_ITEM>().await;
    let dismantling = open_window(&mut alice, 90).await;
    alice.send(dismantle(dismantling, &[(103, CLOTH)])).await;
    assert_eq!(listed(&mut alice).await, [103]);

    let mailbox = start_parcel(&mut alice).await;
    for (instance, item) in [(101, TWIN), (103, CLOTH), (104, CLOTH)] {
        alice.send(attach(mailbox, instance, item, 1)).await;
        in_use(&mut alice).await;
        assert!(!attached(&mut alice).await, "{instance}");
        fee(&mut alice).await;
    }
    let store = open_window(&mut alice, 9).await;
    alice.receive_next::<S_STORE_BASKET>().await;
    alice.send(sale(store, 2)).await;
    assert_eq!(alice.receive::<S_STORE_BASKET>().await.Profit, 500);
    alice.send(attach(mailbox, 102, TWIN, 1)).await;
    in_use(&mut alice).await;
    assert!(!attached(&mut alice).await);
    fee(&mut alice).await;
    alice.send(attach(mailbox, 100, WEAPON, 1)).await;
    assert!(attached(&mut alice).await);
    fee(&mut alice).await;
    // Closing the window frees its items.
    let close = C_CANCEL_CONTRACT {
        Type: 90,
        Id: dismantling,
    };
    alice.send(close).await;
    alice.expect(opcode::S_CANCEL_CONTRACT).await;
    alice.send(attach(mailbox, 104, CLOTH, 10)).await;
    assert!(attached(&mut alice).await);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn an_item_is_either_traded_or_mailed() {
    let temp = tempfile::tempdir().unwrap();
    let (_db, address, server) = windows_world(temp.path()).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    let invite = C_REQUEST_CONTRACT {
        Name: "Boris".into(),
        Type: 3,
        ..Default::default()
    };
    alice.send(invite).await;
    let trade = boris.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    let accept = C_ACCEPT_CONTRACT { Type: 3, Id: trade };
    boris.send(accept).await;
    alice.receive_next::<S_TRADE_BOX>().await;
    let offer = |slot| C_ADD_TRADE_BAG {
        Contract: trade,
        Slot: slot,
        Amount: 1,
        ..Default::default()
    };
    for slot in [1, 3] {
        alice.send(offer(slot)).await;
        alice.receive_next::<S_TRADE_BOX>().await;
    }
    // The mailbox opens beside a trade.
    let mailbox = start_parcel(&mut alice).await;
    for (instance, item) in [(101, TWIN), (104, CLOTH)] {
        alice.send(attach(mailbox, instance, item, 1)).await;
        in_use(&mut alice).await;
        assert!(!attached(&mut alice).await, "{instance}");
        fee(&mut alice).await;
    }
    for (instance, item) in [(102, TWIN), (105, TOKEN)] {
        alice.send(attach(mailbox, instance, item, 1)).await;
        assert!(attached(&mut alice).await, "{instance}");
        fee(&mut alice).await;
    }
    for slot in [2, 5] {
        alice.send(offer(slot)).await;
        in_use(&mut alice).await;
    }
    drop((alice, boris));
    server.await.unwrap();
}
