// SPDX-License-Identifier: AGPL-3.0-only

//! Items and skills that end after some time.

use super::*;
use tera_database::Container;
use tera_protocol::sysmsg;

const SWORD: u32 = 10001;
const DRESS: u32 = 299301;
/// Lasts longer than the dress and adds its time to it, unlike the hat.
const GOWN: u32 = 299302;
const HAT: u32 = 299303;
/// Nobody knows when it should end.
const PRIZE: u32 = 299304;
const POTION: u32 = 299305;
const BOOK: u32 = 299306;
const RIDING: u32 = 111202;
const DAY: i64 = 86_400;

const ITEMS: &str = r#"{"equipment":{},"cooldowns":{},
    "categories":{"10001":"dual","299301":"style_body","299302":"style_body","299303":"style_hair"},
    "max_stacks":{"299305":10},
    "lifetimes":{"299301":1440,"299302":10080,"299303":1440,"299305":60},
    "event_items":[299304],
    "lifetime_groups":{"299301":5,"299302":5,"299303":6},
    "skill_days":{"299306":7}}"#;

fn unix_now() -> i64 {
    let now = std::time::SystemTime::now();
    let since = now.duration_since(std::time::UNIX_EPOCH).unwrap();
    since.as_secs() as i64
}

/// A row of Alice: instance, item, container, slot, amount and the seconds until it ends.
type Row = (i64, u32, u32, u32, u32, Option<i64>);

struct World {
    db: Database,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    sql: rusqlite::Connection,
    _temp: tempfile::TempDir,
}

impl World {
    async fn new(rows: &[Row], connections: usize) -> Self {
        Self::at(unix_now(), rows, connections).await
    }

    /// A server that last ran at `time`.
    async fn at(time: i64, rows: &[Row], connections: usize) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        let sql = rusqlite::Connection::open(&path).unwrap();
        sql.busy_timeout(Duration::from_secs(5)).unwrap();
        for &(id, item, container, slot, amount, left) in rows {
            sql.execute(
                "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
                 VALUES (?1,1,?2,?3,?4,?5)",
                (id, item, container, slot, amount),
            )
            .unwrap();
            if let Some(left) = left {
                let row = (id, time + left);
                sql.execute("INSERT INTO item_ends VALUES (?1,?2)", row)
                    .unwrap();
            }
        }
        sql.execute(
            "INSERT INTO server_time(id,seen_at,ran) VALUES (1,?1,0)",
            [time],
        )
        .unwrap();
        std::fs::write(temp.path().join("item_metadata.json"), ITEMS).unwrap();
        std::fs::write(
            temp.path().join("item_use.json"),
            format!(
                r#"[{{"TemplateId":{BOOK},"Name":"","Category":"skillbook",
                    "CombatItemType":"SKILLBOOK","LinkSkillId":{RIDING},"VehicleId":0}}]"#
            ),
        )
        .unwrap();
        std::fs::write(
            temp.path().join("player_skills.json"),
            r#"[{"TemplateId":10101,"SkillId":10100,"StageDurationsMs":[100]}]"#,
        )
        .unwrap();
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let (address, server) =
            host_test_world(db.clone(), Arc::new(catalog), None, connections).await;
        Self {
            db,
            address,
            server,
            sql,
            _temp: temp,
        }
    }

    async fn alice(&self) -> TestClient {
        TestClient::connect(self.address, "first", 1).await
    }

    /// Instances of Alice in `container`.
    fn ids(&self, container: Container) -> Vec<i64> {
        let items = self.db.lock().items(1, container).unwrap();
        items.iter().map(|item| item.db_id).collect()
    }

    /// Lets items end, and waits nearly until the server looks at ends again (ten seconds).
    async fn end_now(&self, which: &str) {
        let sql = format!("UPDATE item_ends SET ends_at=?1 WHERE {which}");
        self.sql.execute(&sql, [unix_now()]).unwrap();
        tokio::time::sleep(Duration::from_secs(9)).await;
    }

    fn end_of(&self, id: i64) -> Option<i64> {
        self.db.lock().item(1, id).unwrap().unwrap().ends_at
    }
}

fn about(name: &str, parameter: &str, item: u32) -> String {
    sysmsg::format(name, &[(parameter, &format!("@item:{item}"))])
}

fn expired(item: u32) -> String {
    about("SMT_PERIOD_ITEM_EXPIRE", "ItemName", item)
}

async fn message(client: &mut TestClient) -> String {
    client.receive_next::<S_SYSTEM_MESSAGE>().await.Message
}

fn gm(line: &str) -> C_CHAT {
    C_CHAT {
        Message: line.into(),
        Channel: 0,
    }
}

fn number(bytes: &[u8], offset: usize) -> i64 {
    i64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[tokio::test]
async fn items_end_while_the_player_is_away_and_while_he_plays() {
    let rows = [
        (100, DRESS, 14, 17, 1, Some(-5)),
        (101, POTION, 100, 0, 3, Some(-5)),
        (102, SWORD, 14, 1, 1, Some(550)),
        (103, GOWN, 100, 1, 1, Some(550)),
        (104, DRESS, 0, 0, 1, Some(DAY)),
        (105, DRESS, 0, 1, 1, None),
        (106, POTION, 0, 2, 3, Some(550)),
    ];
    let world = World::new(&rows, 2).await;
    let mut alice = world.alice().await;
    // The dress went before Alice came in, and the potions in the bank with it.
    assert_eq!(world.ids(Container::Equipment), [102]);
    assert_eq!(world.ids(Container::Vault), [103]);
    let mut gone = [message(&mut alice).await, message(&mut alice).await];
    gone.sort();
    let mut expected = [expired(DRESS), expired(POTION)];
    expected.sort();
    assert_eq!(gone, expected);
    let warning = about("SMT_WARNING_DELETE_PERIOD_ITEM", "item", SWORD);
    assert_eq!(message(&mut alice).await, warning);

    // The offsets the client reads: 160 bytes for each item, the end in the last eight.
    alice
        .send(C_SHOW_ITEMLIST {
            GameId: player_game_id(1),
            Container: 0,
            Pocket: 0,
            Requested: true,
        })
        .await;
    alice.expect(opcode::S_INVEN_USERDATA).await;
    let list = alice.expect(opcode::S_ITEMLIST).await;
    let mut entry = field_u16(&list, 6).unwrap() as usize;
    let mut ends = Vec::new();
    while entry != 0 {
        assert_eq!(field_u16(&list, entry).unwrap() as usize, entry);
        ends.push(number(&list, entry + 0x98));
        entry = field_u16(&list, entry + 2).unwrap() as usize;
    }
    let of = |id| world.end_of(id).unwrap_or(0);
    assert_eq!(ends, [of(104), 0, of(106)]);
    for (id, left) in [(104, DAY), (105, -2)] {
        alice
            .send(C_SHOW_ITEM_TOOLTIP_EX {
                Type: 20,
                DbId: id,
                ..Default::default()
            })
            .await;
        let tooltip = alice.expect(opcode::S_SHOW_ITEM_TOOLTIP).await;
        let shown = number(&tooltip, 0xF8);
        assert!((left - 30..=left).contains(&shown), "{id}: {shown}");
    }

    // Worn, in the bag and in the bank: gone together, and the look changes.
    world.end_now("instance IN (102,103,106)").await;
    let look = alice.receive_next::<S_USER_EXTERNAL_CHANGE>().await;
    assert_eq!((look.Weapon, look.StyleBody), (0, 0));
    let mut gone = Vec::new();
    for _ in 0..3 {
        gone.push(message(&mut alice).await);
    }
    assert_eq!(gone, [SWORD, GOWN, POTION].map(expired));
    assert!(world.ids(Container::Equipment).is_empty() && world.ids(Container::Vault).is_empty());
    assert_eq!(world.ids(Container::Inventory), [104, 105]);
    drop(alice);

    // Nothing starts again and nothing else goes when the player comes back.
    let end = world.end_of(104);
    let mut alice = world.alice().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    alice.send(gm("/@whereis")).await;
    loop {
        let frame = alice.read().await;
        let code = field_u16(&frame, 2).unwrap();
        assert_ne!(code, opcode::S_SYSTEM_MESSAGE);
        if code == opcode::S_CHAT {
            break;
        }
    }
    assert_eq!(world.ids(Container::Inventory), [104, 105]);
    assert_eq!(world.end_of(104), end);
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn new_items_start_their_time_and_a_fight_puts_the_end_off() {
    let world = World::new(&[(100, SWORD, 14, 1, 1, Some(DAY))], 1).await;
    let mut alice = world.alice().await;
    let mut made = Vec::new();
    for item in [DRESS, PRIZE, POTION] {
        alice.send(gm(&format!("/@makeitem {item} 1"))).await;
        // The bag comes first, then what is worn.
        let entry = loop {
            let list = alice.receive_next::<S_ITEMLIST>().await.Items;
            if let Some(entry) = list.into_iter().find(|entry| entry.Id == item as i32) {
                break entry;
            }
        };
        made.push(entry.AvailableUntil);
    }
    let now = unix_now();
    assert!((made[0] - now - DAY).abs() < 30, "{made:?}");
    assert_eq!(made[1], 0, "an unknown end is no end");
    assert!((made[2] - now - 3_600).abs() < 30);

    // Alice keeps fighting past the end of her sword, for longer than the server takes to look.
    let swing = C_START_SKILL {
        SkillId: (1_u64 << 28) | 10100,
        X: alice.entry.X,
        Y: alice.entry.Y,
        Z: alice.entry.Z,
        ..Default::default()
    };
    alice.send(swing.clone()).await;
    let stance = alice.receive_next::<S_USER_STATUS>().await;
    let mut fights = stance.Status == 1;
    assert!(fights);
    world
        .sql
        .execute("UPDATE item_ends SET ends_at=?1", [unix_now()])
        .unwrap();
    // Between two late swings of a slow machine the fight may end, and the sword with it.
    let mut swings = 0;
    let mut gone = false;
    while !gone {
        if swings < 22 {
            alice.send(swing.clone()).await;
            swings += 1;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        for frame in alice.frames_so_far().await {
            match field_u16(&frame, 2).unwrap() {
                opcode::S_USER_STATUS => {
                    fights = S_USER_STATUS::decode(&frame).unwrap().Status == 1;
                }
                opcode::S_SYSTEM_MESSAGE => {
                    let text = S_SYSTEM_MESSAGE::decode(&frame).unwrap().Message;
                    if text == expired(SWORD) {
                        assert!(!fights, "taken away in the middle of a fight");
                        gone = true;
                    }
                }
                _ => {}
            }
        }
    }
    assert!(world.ids(Container::Equipment).is_empty());
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn dropping_an_item_on_another_of_its_kind_adds_the_time() {
    let rows = [
        (100, DRESS, 0, 0, 1, Some(DAY)),
        (101, GOWN, 0, 5, 1, Some(7 * DAY)),
        (102, HAT, 0, 6, 1, Some(DAY)),
        (103, POTION, 0, 7, 2, Some(DAY)),
        (104, DRESS, 0, 8, 1, None),
        (105, SWORD, 14, 1, 1, Some(300)),
        (106, SWORD, 0, 9, 1, Some(100)),
        (107, HAT, 101, 2, 1, Some(DAY)),
    ];
    let begun = unix_now();
    let world = World::new(&rows, 1).await;
    world
        .sql
        .execute("INSERT INTO item_crystals VALUES (100,1,20,0)", [])
        .unwrap();
    let mut alice = world.alice().await;
    let warning = about("SMT_WARNING_DELETE_PERIOD_ITEM", "item", SWORD);
    assert_eq!(message(&mut alice).await, warning);
    // The request as the client writes it: two places, each a pocket and a slot.
    let drop_between = |places: [i32; 4]| {
        let mut request = Vec::from(28_u16.to_le_bytes());
        request.extend(opcode::C_MERGE_ITEM.to_le_bytes());
        request.extend([0; 8]);
        for value in places {
            request.extend(value.to_le_bytes());
        }
        request
    };
    let drop_on = |from: i32, to: i32| drop_between([0, from, 0, to]);
    for (from, to, refusal) in [
        (0, 6, "SMT_PERIOD_ITEM_CANT_MERGE_CATEGORY"),
        (0, 7, "SMT_PERIOD_ITEM_CANT_MERGE_ITEM"),
    ] {
        alice.write(drop_on(from, to)).await;
        assert_eq!(message(&mut alice).await, sysmsg::format(refusal, &[]));
    }
    // An item without an end, an empty place and the item itself.
    for (from, to) in [(0, 8), (8, 0), (0, 10), (0, 0), (-1, 0)] {
        alice.write(drop_on(from, to)).await;
    }
    let before = world.end_of(101).unwrap();
    alice.write(drop_on(0, 5)).await;
    let bag = alice.receive_next::<S_ITEMLIST>().await.Items;
    assert_eq!(bag.len(), 5);
    // The crystal that was in the dress is in the mail.
    let mail = alice.receive_next::<S_PARCEL_READ_RECV_STATUS>().await;
    assert_eq!(mail.Unread, 1);
    let parcel = world.db.lock().list_parcels(1).unwrap().remove(0);
    assert_eq!((parcel.items.len(), parcel.items[0].item), (1, 20));
    let text = message(&mut alice).await;
    assert!(text.contains(&format!("@item:{GOWN}")), "{text}");
    let days = ["Day\u{b}8\u{b}Hour\u{b}0", "Day\u{b}7\u{b}Hour\u{b}23"];
    assert!(days.iter().any(|left| text.contains(left)), "{text}");
    let added = world.end_of(101).unwrap() - before;
    // The rest of the time goes over, so what the scenario took so far is missing.
    let passed = || unix_now() - begun + 1;
    assert!((DAY - passed()..=DAY).contains(&added), "{added}");
    assert_eq!(world.ids(Container::Inventory), [101, 102, 103, 104, 106]);

    // Into the extra pocket, and out of it nothing that is not there.
    alice.write(drop_between([0, 6, 1, 3])).await;
    alice.write(drop_between([0, 6, 1, 2])).await;
    let text = message(&mut alice).await;
    assert!(text.contains(&format!("@item:{HAT}")), "{text}");
    assert_eq!(world.ids(Container::Pocket), [107]);
    let left = world.end_of(107).unwrap() - unix_now();
    assert!((2 * DAY - 2 * passed()..=2 * DAY).contains(&left), "{left}");
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_year_on_the_clock_ends_nothing_until_the_operator_says_so() {
    let last = unix_now() - 365 * DAY;
    let rows = [
        (100, SWORD, 14, 1, 1, Some(30 * DAY)),
        (101, GOWN, 0, 0, 1, Some(400 * DAY)),
    ];
    let world = World::at(last, &rows, 2).await;
    let mut alice = world.alice().await;
    // The client is told the time that the ends go by.
    let near = |time: i64, expected: i64| (time - expected).abs() < 30;
    alice
        .write(frame(opcode::C_SERVER_TIME, &[]).unwrap())
        .await;
    let time = alice.receive_next::<S_SERVER_TIME>().await.Time;
    assert!(near(time, last), "{time}");
    alice
        .send(C_SHOW_ITEM_TOOLTIP_EX {
            Type: 20,
            DbId: 100,
            ..Default::default()
        })
        .await;
    let tooltip = alice.expect(opcode::S_SHOW_ITEM_TOOLTIP).await;
    assert!(near(number(&tooltip, 0xF8), 30 * DAY));
    assert_eq!(world.ids(Container::Equipment), [100]);
    drop(alice);
    let mut alice = world.alice().await;
    assert_eq!(world.ids(Container::Equipment), [100]);

    alice.send(gm("/@trust_clock")).await;
    let time = alice.receive_next::<S_SERVER_TIME>().await.Time;
    assert!(near(time, unix_now()), "{time}");
    tokio::time::sleep(Duration::from_secs(9)).await;
    loop {
        if message(&mut alice).await == expired(SWORD) {
            break;
        }
    }
    assert!(world.ids(Container::Equipment).is_empty());
    assert_eq!(world.ids(Container::Inventory), [101]);

    // Nothing is lost: it can be listed and given back.
    alice.send(gm("/@list_ended")).await;
    let text = alice.receive_next::<S_CHAT>().await.Message;
    assert!(text.contains(&format!("100: item #{SWORD}x1")), "{text}");
    alice.send(gm("/@return_ended 100 alice")).await;
    let mail = alice.receive_next::<S_PARCEL_READ_RECV_STATUS>().await;
    assert_eq!(mail.Unread, 1);
    {
        let mut db = world.db.lock();
        let parcels = db.full_parcels(1, 10).unwrap();
        db.claim_parcels(1, &parcels).unwrap();
    }
    let left = world.end_of(100).unwrap() - unix_now();
    assert!(near(left, 7 * DAY), "{left}");
    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_skill_for_some_days_is_shown_extended_and_forgotten() {
    let world = World::new(&[(100, BOOK, 0, 0, 1, None), (101, BOOK, 0, 1, 1, None)], 1).await;
    let mut alice = world.alice().await;
    let read = |id| C_USE_ITEM {
        ItemId: BOOK,
        DbId: id,
        ..Default::default()
    };
    alice.send(read(100)).await;
    assert_eq!(
        alice.receive_next::<S_SKILL_LEARN_RESULT>().await.NewSkill,
        RIDING
    );
    let skills = alice.receive_next::<S_SKILL_LIST>().await.Skills;
    assert!(skills.iter().any(|skill| skill.Id == u64::from(RIDING)));
    // One entry of 20 bytes: skill, end, and no time that only runs in the game.
    let periods = alice.expect(opcode::S_SKILL_PERIOD).await;
    assert_eq!(periods.len(), 28);
    assert_eq!(field_u16(&periods, 4).unwrap(), 1);
    assert_eq!(field_u16(&periods, 6).unwrap(), 8);
    assert_eq!(periods[12..16], RIDING.to_le_bytes());
    let first = number(&periods, 16);
    assert!((first - unix_now() - 7 * DAY).abs() < 30);
    assert_eq!(periods[24..28], [0; 4]);

    alice.send(read(101)).await;
    let name = format!("@skill:{RIDING}");
    let extended = sysmsg::format("SMT_EXTEND_SKILL_PERIOD", &[("SkillName", &name)]);
    assert_eq!(message(&mut alice).await, extended);
    let periods = alice.receive_next::<S_SKILL_PERIOD>().await.Skills;
    assert_eq!(periods[0].EndsAt, first + 7 * DAY);
    assert!(world.ids(Container::Inventory).is_empty());

    world
        .sql
        .execute("UPDATE skill_ends SET ends_at=?1", [unix_now()])
        .unwrap();
    // The next look comes within ten seconds, and tells by itself.
    let skills = alice.receive_next::<S_SKILL_LIST>().await.Skills;
    assert!(skills.iter().all(|skill| skill.Id != u64::from(RIDING)));
    let periods = alice.receive_next::<S_SKILL_PERIOD>().await.Skills;
    assert!(periods.is_empty());
    assert!(world.db.lock().learned_skills(1).unwrap().is_empty());
    drop(alice);
    world.server.await.unwrap();
}
