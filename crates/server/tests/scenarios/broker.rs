// SPDX-License-Identifier: AGPL-3.0-only

//! The trade broker.

use super::*;
use tera_database::{Container, NewOptions};
use tera_protocol::sysmsg;

pub(super) const SWORD: u32 = 10001;
const ORE: u32 = 20001;
/// The broker does not take it.
const LETTER: u32 = 20002;
/// A character may only own a few.
const RELIC: u32 = 20003;
const RUNE: u32 = 20004;
/// Binds to whoever picks it up.
const CHARM: u32 = 20005;
/// A Name Change Voucher.
pub(super) const VOUCHER: u32 = 20006;
pub(super) const PURSE: i64 = 1_000_000;

const ITEMS: &str = r#"{"equipment":{"10001":65},"cooldowns":{},
    "categories":{"10001":"dual","20001":"metal","20003":"etc"},
    "looks":{"vouchers":{"20006":"Name"}},
    "rare_grades":{"10001":3,"20001":1},
    "max_stacks":{"20001":100},"option_pools":{"10001":[1]},"stack_limits":{"20003":1},
    "bind_on_pickup":[20005]}"#;
const BROKER: &str = r#"{"Days":7,"Items":[
    {"TemplateId":10001,"Name":"Twin Swords of Ruin","Rank":13,"RequiredLevel":60},
    {"TemplateId":20001,"Name":"Shadowmetal Ore"},
    {"TemplateId":20003,"Name":"Relic"},
    {"TemplateId":20005,"Name":"Charm"}]}"#;

pub(super) struct Market {
    pub db: Database,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    pub sql: rusqlite::Connection,
    _temp: tempfile::TempDir,
}

impl Market {
    /// Alice (1) and Boris (2) with a purse each, and a broker beside them. Rows are instance,
    /// owner, item, slot, amount and enchant.
    pub async fn new(rows: &[(i64, i32, u32, u32, u32, u32)], connections: usize) -> Self {
        Self::prepared(rows, connections, "").await
    }

    /// The same, after some more SQL before the server starts.
    async fn prepared(
        rows: &[(i64, i32, u32, u32, u32, u32)],
        connections: usize,
        more: &str,
    ) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        let sql = rusqlite::Connection::open(&path).unwrap();
        sql.busy_timeout(Duration::from_secs(5)).unwrap();
        sql.execute("UPDATE characters SET money=?1", [PURSE])
            .unwrap();
        for row in rows {
            sql.execute(
                "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant)
                 VALUES (?1,?2,?3,0,?4,?5,?6)",
                *row,
            )
            .unwrap();
        }
        sql.execute_batch(more).unwrap();
        let files = [
            ("item_metadata.json", ITEMS),
            ("trade_broker.json", BROKER),
            (
                "passivities.json",
                r#"[{"Id":7,"Type":1001,"Method":3,"Value":1.05,"Condition":0},
                    {"Id":8,"Type":1001,"Method":3,"Value":1.02,"Condition":0}]"#,
            ),
            ("passivity_pools.json", r#"[{"Id":1,"Passivities":[7,8]}]"#),
            (
                "option_changes.json",
                r#"{"MaterialsPerLine":1,"Materials":[6550],"Tokens":[]}"#,
            ),
            (
                "npcs.tsv",
                "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
                 63\t1112\t100\t1\t5000\t1.0\t1\tBroker\n",
            ),
            (
                "spawns.tsv",
                "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
                 5\t63\t1112\t16290.0\t1253.0\t-4410.0\n",
            ),
            (
                "villager_services.json",
                r#"[{"HuntingZoneId":63,"TemplateId":1112,"Services":8,"Title":"Trade Broker"}]"#,
            ),
        ];
        for (name, text) in files {
            put(&temp, name, text);
        }
        let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
        let (address, server) = host_test_world(db.clone(), catalog, None, connections).await;
        Self {
            db,
            address,
            server,
            sql,
            _temp: temp,
        }
    }

    /// Enters the world and opens the window at the broker.
    pub async fn enter(&self, id: i32) -> TestClient {
        let account = ["first", "second"][id as usize - 1];
        let mut client = TestClient::connect(self.address, account, id).await;
        let npc = client.receive_next::<S_SPAWN_NPC>().await.GameId;
        open(&mut client, npc).await;
        client
    }

    pub fn bag(&self, owner: i32) -> Vec<(u32, u32)> {
        let items = self.db.lock().items(owner, Container::Inventory).unwrap();
        items
            .iter()
            .map(|item| (item.template, item.amount))
            .collect()
    }

    pub fn money(&self, owner: i32) -> i64 {
        self.db.lock().money(owner).unwrap()
    }

    pub async fn end(self, clients: Vec<TestClient>) {
        drop(clients);
        self.server.await.unwrap();
    }
}

/// Chooses "Trade Broker" in the menu of an NPC. Returns the contract.
async fn open(client: &mut TestClient, npc: u64) -> i32 {
    client.send(C_NPC_CONTACT { GameId: npc }).await;
    let menu = client.receive_next::<S_DIALOG>().await;
    let button = menu
        .Buttons
        .iter()
        .find(|entry| entry.Text == "Trade Broker");
    client
        .send(C_DIALOG {
            Id: menu.Id,
            Index: button.unwrap().Index,
            ..Default::default()
        })
        .await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, 28);
    client.receive_next::<S_DIALOG_CLOSE>().await;
    contract.Id
}

pub(super) fn offer(
    instance: i64,
    item: u32,
    amount: i32,
    unit: i64,
) -> C_TRADE_BROKER_REGISTER_ITEM {
    C_TRADE_BROKER_REGISTER_ITEM {
        DbId: instance,
        ItemId: item,
        Amount: amount,
        UnitPrice: unit,
        ..Default::default()
    }
}

async fn told(client: &mut TestClient, name: &str, params: &[(&str, &str)]) {
    let text = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(text, sysmsg::format(name, params));
}

pub(super) async fn offers(client: &mut TestClient) -> Vec<BrokerOwnOffer> {
    client
        .receive_next::<S_TRADE_BROKER_REGISTERED_ITEM_LIST>()
        .await
        .Offers
}

fn number<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    bytes[at..at + N].try_into().unwrap()
}

#[tokio::test]
async fn a_character_offers_items_and_takes_one_back() {
    let rows = [(100, 1, SWORD, 0, 1, 9), (101, 1, ORE, 1, 80, 0)];
    let market = Market::new(&rows, 2).await;
    let mut alice = market.enter(1).await;
    market
        .sql
        .execute("INSERT INTO item_crystals VALUES (100,0,?1,0)", [RUNE])
        .unwrap();
    // The price window needs an answer: nobody sells one, and registering costs 5%.
    alice
        .send(C_TRADE_BROKER_INPUT_PRICE {
            DbId: 100,
            Unidentified: 0,
        })
        .await;
    let price = alice.expect(opcode::S_TRADE_BROKER_INPUT_PRICE).await;
    assert_eq!(price.len(), 0x2C);
    assert_eq!(price[4..0x24], [0; 32]);
    assert_eq!(f64::from_le_bytes(number(&price, 0x24)), 0.05);

    // The request as the client writes it.
    let mut request = Vec::from(0x2C_u16.to_le_bytes());
    request.extend(opcode::C_TRADE_BROKER_REGISTER_ITEM.to_le_bytes());
    request.extend([0; 8]);
    request.extend(100_i64.to_le_bytes());
    request.extend(SWORD.to_le_bytes());
    request.extend(1_i32.to_le_bytes());
    request.extend(200_019_i64.to_le_bytes());
    request.extend(0_i64.to_le_bytes());
    alice.write(request).await;
    let sword = format!("@item:{SWORD}");
    let listed = [("Count", "1"), ("ItemName", &sword), ("amount", "200019")];
    told(&mut alice, "SMT_MEDIATE_REG_SUCCESS_ITEM", &listed).await;
    // One entry of 0x42 bytes at the offsets the client reads.
    let list = alice
        .expect(opcode::S_TRADE_BROKER_REGISTERED_ITEM_LIST)
        .await;
    assert_eq!(list.len(), 8 + 0x42);
    let entry = &list[8..];
    assert_eq!(i64::from_le_bytes(number(entry, 0x0C)), 100);
    assert_eq!(u32::from_le_bytes(number(entry, 0x14)), SWORD);
    assert_eq!(i32::from_le_bytes(number(entry, 0x18)), 1);
    assert_eq!(i32::from_le_bytes(number(entry, 0x1C)), 9);
    assert_eq!(i64::from_le_bytes(number(entry, 0x28)), 200_019);
    let registered = i64::from_le_bytes(number(entry, 0x20));
    assert!((registered - market.db.lock().clock().now()).abs() < 30);
    assert_eq!(market.money(1), PURSE - 10_000);
    assert_eq!(market.bag(1), [(ORE, 80)]);

    // A part of a stack. The price is for one copy, the list shows the whole.
    alice.send(offer(101, ORE, 30, 25)).await;
    let own = offers(&mut alice).await;
    assert_eq!((own[1].Amount, own[1].Price), (30, 750));
    assert_eq!(market.bag(1), [(ORE, 50)]);
    assert_eq!(market.money(1), PURSE - 10_037);

    // Boris sees what stands on the sword, and what ore costs. He cannot take either.
    let mut boris = market.enter(2).await;
    boris
        .send(C_SHOW_ITEM_TOOLTIP_EX {
            Type: 21,
            DbId: 100,
            ..Default::default()
        })
        .await;
    let tooltip = boris.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!((tooltip.Id, tooltip.Enchant), (SWORD, 9));
    assert_eq!(tooltip.Crystals[0].Id, RUNE);
    let take_back = |id| C_TRADE_BROKER_UNREGISTER_ITEM { TradeId: id };
    boris.send(take_back(own[0].TradeId)).await;
    assert!(offers(&mut boris).await.is_empty());
    assert!(market.bag(2).is_empty());

    alice.send(take_back(own[0].TradeId)).await;
    assert_eq!(offers(&mut alice).await.len(), 1);
    alice.send(take_back(own[1].TradeId)).await;
    assert!(offers(&mut alice).await.is_empty());
    // A second time nothing happens.
    alice.send(take_back(own[0].TradeId)).await;
    assert!(offers(&mut alice).await.is_empty());
    assert_eq!(market.bag(1), [(SWORD, 1), (ORE, 80)]);
    let back = market.db.lock().item(1, 100).unwrap().unwrap();
    assert_eq!((back.enchant, back.state.crystals.len()), (9, 1));
    assert_eq!(market.money(1), PURSE - 10_037, "the fee is gone");
    market.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn offers_that_cannot_be_are_refused() {
    let rows = [
        (100, 1, SWORD, 0, 1, 0),
        (101, 1, ORE, 1, 80, 0),
        (102, 1, LETTER, 2, 1, 0),
        (103, 1, RELIC, 3, 1, 0),
        (104, 1, SWORD, 4, 1, 0),
        (105, 1, SWORD, 5, 1, 0),
        (200, 2, ORE, 0, 5, 0),
    ];
    let market = Market::new(&rows, 1).await;
    market
        .sql
        .execute_batch(
            "UPDATE inventory_items SET soulbound=1 WHERE db_id=104;
             INSERT INTO item_ends VALUES (105,4000000000);",
        )
        .unwrap();
    let mut alice = market.enter(1).await;
    // Amounts and prices that cannot be. The client does not send them, so nothing answers.
    for (amount, unit) in [
        (0, 10),
        (-5, 10),
        (1, 0),
        (1, -10),
        (-1, -10),
        (i32::MAX, i64::MAX),
        (2, i64::MAX / 2 + 1),
        (1, 99_900_000_001),
        (80, 1_248_750_001),
    ] {
        alice.send(offer(101, ORE, amount, unit)).await;
    }
    let mut other = offer(101, ORE, 1, 10);
    other.UnitPriceTcat = 5;
    alice.send(other).await;

    let not_taken = "SMT_MEDIATE_REG_FAIL_IS_NO_AGENT_TYPE";
    let own = [("UserName", "Alice")];
    let cases: [(_, &str, &[(&str, &str)]); 9] = [
        (offer(102, LETTER, 1, 10), "SMT_CANT_IS_NOT_TRADABLE", &[]),
        (offer(103, RELIC, 1, 10), not_taken, &[]),
        (offer(104, SWORD, 1, 10), "SMT_BOUND_ITEM", &own),
        (offer(105, SWORD, 1, 10), not_taken, &[]),
        // More than there is, an item of Boris, one that does not exist, and another name.
        (offer(101, ORE, 81, 10), "SMT_NO_ITEM", &[]),
        (offer(200, ORE, 5, 10), "SMT_NO_ITEM", &[]),
        (offer(999, ORE, 1, 10), "SMT_NO_ITEM", &[]),
        (offer(101, SWORD, 1, 10), "SMT_NO_ITEM", &[]),
        // 5% of 20,000,020 are 1,000,001.
        (
            offer(100, SWORD, 1, 20_000_020),
            "SMT_MEDIATE_REG_FAIL",
            &[],
        ),
    ];
    for (request, refusal, params) in cases {
        alice.send(request).await;
        told(&mut alice, refusal, params).await;
    }
    assert_eq!(market.money(1), PURSE);
    assert_eq!(market.bag(1).len(), 6);

    // The whole purse for the fee, then ten offers and no more.
    alice.send(offer(100, SWORD, 1, 20_000_000)).await;
    assert_eq!(offers(&mut alice).await.len(), 1);
    assert_eq!(market.money(1), 0);
    for count in 2..=10 {
        alice.send(offer(101, ORE, 1, 19)).await;
        assert_eq!(offers(&mut alice).await.len(), count);
    }
    alice.send(offer(101, ORE, 1, 19)).await;
    let most = [("MaxRegisterItem", "10")];
    while alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message
        != sysmsg::format("SMT_MEDIATE_CANT_REG_ITEM_LIMIT", &most)
    {}
    assert_eq!(market.bag(1)[0], (ORE, 71));
    market.end(vec![alice]).await;
}

#[tokio::test]
async fn the_window_closes_and_then_does_nothing() {
    let market = Market::new(&[(101, 1, ORE, 0, 80, 0)], 1).await;
    let mut alice = market.enter(1).await;
    alice
        .write(frame(opcode::C_TRADE_BROKER_CLOSE, &[]).unwrap())
        .await;
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Type, 28);
    alice.send(offer(101, ORE, 5, 10)).await;
    alice
        .write(frame(opcode::C_TRADE_BROKER_REGISTERED_ITEM_LIST, &[]).unwrap())
        .await;
    // The level is asked for at every login, without a window.
    alice
        .write(frame(opcode::C_TRADE_BROKER_HIGHEST_ITEM_LEVEL, &[]).unwrap())
        .await;
    loop {
        let answer = alice.read().await;
        match field_u16(&answer, 2).unwrap() {
            opcode::S_TRADE_BROKER_HIGHEST_ITEM_LEVEL => {
                assert_eq!(answer[4..], 65_f32.to_le_bytes());
                break;
            }
            code => assert_ne!(code, opcode::S_TRADE_BROKER_REGISTERED_ITEM_LIST),
        }
    }
    assert_eq!(market.bag(1), [(ORE, 80)]);
    market.end(vec![alice]).await;
}

/// A name, a change to the request, and the offers it finds.
type Case = (
    &'static str,
    fn(&mut C_TRADE_BROKER_WAITING_ITEM_LIST_NEW),
    &'static [i32],
);

/// A search that asks for nothing yet, with the values the client sends for empty fields.
pub(super) fn search() -> C_TRADE_BROKER_WAITING_ITEM_LIST_NEW {
    C_TRADE_BROKER_WAITING_ITEM_LIST_NEW {
        MinItemLevel: -1,
        MaxItemLevel: -1,
        MinRank: -1,
        MaxRank: -1,
        MinEnchant: -1,
        MaxEnchant: -1,
        ..Default::default()
    }
}

async fn found(client: &mut TestClient) -> S_TRADE_BROKER_WAITING_ITEM_LIST {
    client.receive_next().await
}

fn ids(list: &S_TRADE_BROKER_WAITING_ITEM_LIST) -> Vec<i32> {
    list.Offers.iter().map(|offer| offer.TradeId).collect()
}

impl Market {
    /// An offer that somebody else put up: seller, item, amount, enchant and price.
    fn stock(&self, id: i32, (seller, item, amount, enchant, price): (i32, u32, u32, u32, i64)) {
        let instance = 1_000 + id;
        self.sql
            .execute(
                "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant)
                 VALUES (?1,0,?2,104,0,?3,?4)",
                (instance, item, amount, enchant),
            )
            .unwrap();
        self.sql
            .execute(
                "INSERT INTO broker_offers
                 (id,seller,seller_name,instance,item_id,amount,enchant,price,registered_at)
                 VALUES (?1,?2,'Boris',?3,?4,?5,?6,?7,unixepoch())",
                (id, seller, instance, item, amount, enchant, price),
            )
            .unwrap();
    }
}

#[tokio::test]
async fn a_search_finds_sorts_and_pages_the_offers() {
    let market = Market::new(&[], 1).await;
    // Twenty lots of ore: 1 copper for one copy in the first, 20 in the last.
    for id in 1..=20 {
        market.stock(id, (2, ORE, 10, 0, i64::from(id) * 10));
    }
    market.stock(21, (2, SWORD, 1, 9, 5_000));
    market.stock(22, (1, SWORD, 1, 12, 100));
    market
        .sql
        .execute_batch(
            "UPDATE broker_offers SET masterwork=1 WHERE id=21;
             INSERT INTO item_traits(instance,unidentified) VALUES (1005,2);
             INSERT INTO item_options VALUES (1021,0,0,8),(1021,1,0,7),(1022,0,0,7);",
        )
        .unwrap();
    let mut alice = market.enter(1).await;
    // Everything needs a name, a category or an item, unless the client says otherwise.
    alice.send(search()).await;
    told(&mut alice, "SMT_TRADE_BROKER_CANT_SEARCH_ALL", &[]).await;

    // The request as the client writes it: offsets of four texts, then the fields.
    let mut request = vec![0; 0x75];
    for (at, value) in [
        (0x27, -1_i32),
        (0x2B, -1),
        (0x3F, -1),
        (0x43, -1),
        (0x47, -1),
        (0x4B, -1),
    ] {
        request[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (at, text) in [
        (0x0C, "ORE shadow"),
        (0x0E, "dual;metal"),
        (0x10, ""),
        (0x12, ""),
    ] {
        let offset = request.len() as u16;
        request[at..at + 2].copy_from_slice(&offset.to_le_bytes());
        request.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    let length = request.len() as u16;
    request[..2].copy_from_slice(&length.to_le_bytes());
    let code = opcode::C_TRADE_BROKER_WAITING_ITEM_LIST_NEW.to_le_bytes();
    request[2..4].copy_from_slice(&code);
    alice.write(request).await;
    let list = alice.expect(opcode::S_TRADE_BROKER_WAITING_ITEM_LIST).await;
    assert_eq!(field_u16(&list, 4).unwrap(), 9);
    assert_eq!(list[8..16], [0, 0, 0, 0, 3, 0, 0, 0]);
    // The cheapest first, at the offsets the client reads: 0x64 bytes and the name of the seller.
    let start = field_u16(&list, 6).unwrap() as usize;
    let entry = &list[start..];
    assert_eq!(field_u16(entry, 4).unwrap() as usize, start + 0x64);
    let seller: Vec<u8> = "Boris\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(entry[0x64..][..seller.len()], seller);
    assert_eq!(i32::from_le_bytes(number(entry, 0x06)), 1);
    assert_eq!(i64::from_le_bytes(number(entry, 0x0A)), 1_001);
    assert_eq!(u32::from_le_bytes(number(entry, 0x12)), ORE);
    assert_eq!(i32::from_le_bytes(number(entry, 0x16)), 10);
    assert_eq!(i64::from_le_bytes(number(entry, 0x23)), 10);
    assert_eq!(
        i64::from_le_bytes(number(entry, 0x2B)),
        11,
        "15% for the buyer"
    );
    assert_eq!(i32::from_le_bytes(number(entry, 0x33)), 1);
    assert_eq!(i32::from_le_bytes(number(entry, 0x37)), 2);
    assert_eq!(entry[0x43..0x64], [0; 0x21]);

    let page = |page| C_TRADE_BROKER_WAITING_ITEM_LIST_PAGE { Page: page };
    let sort = |column, descending| C_TRADE_BROKER_WAITING_ITEM_LIST_SORT {
        Column: column,
        Descending: descending,
    };
    // The grade of what is unidentified and the rank, where the client reads them.
    alice.send(sort(3, true)).await;
    let list = alice.expect(opcode::S_TRADE_BROKER_WAITING_ITEM_LIST).await;
    let entry = &list[field_u16(&list, 6).unwrap() as usize..];
    assert_eq!(i64::from_le_bytes(number(entry, 0x0A)), 1_005);
    assert_eq!(i32::from_le_bytes(number(entry, 0x1F)), 2);
    alice.send(sort(8, false)).await;
    found(&mut alice).await;
    alice.send(page(2)).await;
    let last = found(&mut alice).await;
    assert_eq!((last.Page, last.Pages, ids(&last)), (2, 3, vec![19, 20]));
    // Pages that are not there get no answer.
    alice.send(page(3)).await;
    alice.send(page(-1)).await;
    alice.send(sort(7, true)).await;
    let sorted = found(&mut alice).await;
    assert_eq!((sorted.Page, ids(&sorted)[0]), (0, 20));
    // An offer that ended since is left out of its page.
    market
        .sql
        .execute("UPDATE broker_offers SET sold_at=1,buyer=1 WHERE id=19", [])
        .unwrap();
    alice.send(page(0)).await;
    let left = ids(&found(&mut alice).await);
    assert_eq!(left, [20, 18, 17, 16, 15, 14, 13, 12]);

    // Conditions. The own sword is shown as such.
    let changes: [Case; 16] = [
        (
            "everything",
            |q| q.Everything = true,
            &[1, 2, 3, 4, 5, 6, 7, 8, 9],
        ),
        ("item", |q| q.Items = "10001".into(), &[22, 21]),
        ("exact", |q| (q.Name, q.Exact) = ("ruin".into(), true), &[]),
        (
            "enchant",
            |q| (q.Name, q.MinEnchant) = ("ruin".into(), 10),
            &[22],
        ),
        (
            "no enchant",
            |q| (q.Name, q.MaxEnchant) = ("ruin".into(), 0),
            &[],
        ),
        (
            "masterwork",
            |q| (q.Name, q.Masterwork) = ("ruin".into(), true),
            &[21],
        ),
        (
            "unidentified",
            |q| (q.Name, q.Identified) = ("ore".into(), 1),
            &[5],
        ),
        (
            "price",
            |q| (q.Name, q.MinPrice, q.MaxPrice) = ("ore".into(), 3, 5),
            &[3, 4, 5],
        ),
        (
            "level",
            |q| (q.Everything, q.MinLevel, q.MaxLevel, q.MinPrice) = (true, 1, 59, 18),
            &[18, 20],
        ),
        (
            "item level",
            |q| (q.Name, q.MinItemLevel, q.MaxItemLevel) = ("ruin".into(), 66, 100),
            &[],
        ),
        (
            "rank",
            |q| (q.Everything, q.MinRank, q.MaxRank) = (true, 13, 13),
            &[22, 21],
        ),
        (
            "awakened",
            |q| (q.Name, q.Awakened) = ("ruin".into(), true),
            &[],
        ),
        // The option set that works counts: the first one of both swords.
        (
            "option",
            |q| (q.Name, q.Option) = ("ruin".into(), 1001),
            &[22, 21],
        ),
        (
            "option at least",
            |q| (q.Name, q.Option, q.OptionValue) = ("ruin".into(), 1001, 1.05),
            &[22],
        ),
        (
            "other option",
            |q| (q.Name, q.Option) = ("ruin".into(), 1002),
            &[],
        ),
        // The client took "masterwork" out of the text and sends what was typed besides.
        (
            "typed",
            |q| {
                (q.Name, q.TypedName, q.Masterwork) = ("ruin".into(), "of ruin".into(), true);
            },
            &[22, 21],
        ),
    ];
    for (name, change, expected) in changes {
        let mut request = search();
        change(&mut request);
        alice.send(request).await;
        let list = found(&mut alice).await;
        assert_eq!(ids(&list), expected, "{name}");
        for offer in list.Offers.iter().filter(|offer| offer.TradeId > 20) {
            assert_eq!(offer.SellerState, if offer.TradeId == 22 { 3 } else { 1 });
            assert_eq!(offer.Rank, 13);
        }
    }
    // An unidentified sword has no options yet, so a search for one passes it over. It is found
    // once the server has identified all gear.
    market
        .sql
        .execute(
            "INSERT INTO item_traits(instance,unidentified) VALUES (1022,3)",
            [],
        )
        .unwrap();
    let option = || {
        let mut request = search();
        (request.Name, request.Option) = ("ruin".into(), 1001);
        request
    };
    alice.send(option()).await;
    assert_eq!(ids(&found(&mut alice).await), [21]);
    let drawn = |_| Ok(Some(NewOptions::Drawn([vec![7], vec![8]])));
    market.db.lock().identify_items(None, drawn).unwrap();
    alice.send(option()).await;
    let list = found(&mut alice).await;
    assert_eq!(ids(&list), [22, 21]);
    assert_eq!(list.Offers[0].Unidentified, 0);
    // Nobody but Alice is online.
    let mut request = search();
    (request.Everything, request.SellerOnline) = (true, true);
    alice.send(request).await;
    let list = found(&mut alice).await;
    assert_eq!((list.Pages, list.Offers.len()), (1, 0));
    market.end(vec![alice]).await;
}

fn buy(id: i32) -> C_TRADE_BROKER_BUY_IT_NOW {
    C_TRADE_BROKER_BUY_IT_NOW {
        TradeId: id,
        PayWithTcat: false,
    }
}

fn trades(ids: &[i32]) -> Vec<BrokerTradeId> {
    ids.iter()
        .map(|&id| BrokerTradeId { TradeId: id })
        .collect()
}

#[tokio::test]
async fn a_sale_reaches_both_sides_and_waits_until_they_collect_it() {
    let market = Market::new(&[(100, 1, SWORD, 0, 1, 9)], 4).await;
    let mut alice = market.enter(1).await;
    alice.send(offer(100, SWORD, 1, 10_007)).await;
    let id = offers(&mut alice).await[0].TradeId;
    let mut boris = market.enter(2).await;
    boris.send(buy(id)).await;
    // 10,007 and 15% of it.
    told(
        &mut boris,
        "SMT_MEDIATE_TRADE_FINISH_USE_MONEY",
        &[("Amount", "11508")],
    )
    .await;
    let sword = format!("@item:{SWORD}");
    told(
        &mut boris,
        "SMT_MEDIATE_SUCCESS_BUY",
        &[("ItemName", &sword)],
    )
    .await;
    assert_eq!(
        boris.expect(opcode::S_TRADE_BROKER_BUY_IT_NOW).await[4..],
        [1]
    );
    // Alice hears of it at once, without a window for sales open.
    told(
        &mut alice,
        "SMT_MEDIATE_SUCCESS_SELL",
        &[("ItemName", &sword)],
    )
    .await;
    let notice = alice.expect(opcode::S_TRADE_BROKER_CALC_NOTIFY).await;
    assert_eq!(notice[4..], [1, 0, 0, 0, 0, 0, 0, 0]);
    let fee = 500;
    assert_eq!(
        (market.money(1), market.money(2)),
        (PURSE - fee, PURSE - 11_508)
    );
    assert!(market.bag(1).is_empty() && market.bag(2).is_empty());

    // What was bought, at the offsets the client reads: 0x62 bytes and the seller.
    send_empty(&mut boris, opcode::C_TRADE_BROKER_BOUGHT_ITEM_LIST).await;
    let list = boris.expect(opcode::S_TRADE_BROKER_BOUGHT_ITEM_LIST).await;
    assert_eq!(field_u16(&list, 4).unwrap(), 1);
    let entry = &list[8..];
    assert_eq!(field_u16(entry, 4).unwrap(), 8 + 0x62);
    assert_eq!(i32::from_le_bytes(number(entry, 0x06)), id);
    assert_eq!(i64::from_le_bytes(number(entry, 0x0E)), 100);
    assert_eq!(u32::from_le_bytes(number(entry, 0x16)), SWORD);
    assert_eq!(i32::from_le_bytes(number(entry, 0x1E)), 9);
    assert_eq!(i64::from_le_bytes(number(entry, 0x2F)), 10_007);
    assert_eq!(i32::from_le_bytes(number(entry, 0x37)), 1);
    assert_eq!(entry[0x3B], 1);
    let sold_at = i64::from_le_bytes(number(entry, 0x3C));
    assert!((sold_at - market.db.lock().clock().now()).abs() < 30);
    assert_eq!(i64::from_le_bytes(number(entry, 0x44)), 11_508);
    // What was sold: 0x6A bytes, after the sum of all.
    send_empty(&mut alice, opcode::C_TRADE_BROKER_SOLD_ITEM_LIST).await;
    let list = alice.expect(opcode::S_TRADE_BROKER_SOLD_ITEM_LIST).await;
    assert_eq!(i64::from_le_bytes(number(&list, 8)), 10_007);
    let entry = &list[0x18..];
    assert_eq!(field_u16(entry, 4).unwrap(), 0x18 + 0x6A);
    assert_eq!(i64::from_le_bytes(number(entry, 0x44)), 11_508);
    assert_eq!(i64::from_le_bytes(number(entry, 0x4C)), 10_007);

    // Neither takes the other's part.
    boris
        .send(C_TRADE_BROKER_CALC_SOLD_ITEM {
            Trades: trades(&[id]),
        })
        .await;
    let list = boris.receive_next::<S_TRADE_BROKER_SOLD_ITEM_LIST>().await;
    assert!(list.Offers.is_empty());
    // Both come back later, and are reminded.
    drop(alice);
    drop(boris);
    let mut boris = TestClient::connect(market.address, "second", 2).await;
    let notice = boris.receive_next::<S_TRADE_BROKER_CALC_NOTIFY>().await;
    assert_eq!((notice.Sold, notice.Bought), (0, 1));
    // Away from a broker nothing is handed over.
    boris
        .send(C_TRADE_BROKER_CALC_BOUGHT_ITEM {
            Trades: trades(&[id]),
        })
        .await;
    boris.send(chat("/@whereis")).await;
    boris.receive_next::<S_CHAT>().await;
    assert!(market.bag(2).is_empty());
    drop(boris);

    let mut alice = market.enter(1).await;
    // The request as the client writes it: linked entries of 8 bytes, one of them forged.
    let mut request = Vec::from(24_u16.to_le_bytes());
    request.extend(opcode::C_TRADE_BROKER_CALC_SOLD_ITEM.to_le_bytes());
    for value in [2_u16, 8, 8, 16] {
        request.extend(value.to_le_bytes());
    }
    request.extend(id.to_le_bytes());
    request.extend([16, 0, 0, 0]);
    request.extend(777_i32.to_le_bytes());
    alice.write(request).await;
    told(&mut alice, "SMT_MEDIATE_CALCULATE", &[]).await;
    told(
        &mut alice,
        "SMT_MEDIATE_CALCULATE_GET_MONEY",
        &[("Amount", "10007")],
    )
    .await;
    let list = alice.receive_next::<S_TRADE_BROKER_SOLD_ITEM_LIST>().await;
    assert_eq!((list.Offers.len(), list.Total), (0, 0));
    assert_eq!(market.money(1), PURSE - fee + 10_007);
    alice
        .send(C_TRADE_BROKER_CALC_SOLD_ITEM {
            Trades: trades(&[id, id]),
        })
        .await;
    alice.receive_next::<S_TRADE_BROKER_SOLD_ITEM_LIST>().await;
    assert_eq!(market.money(1), PURSE - fee + 10_007);
    market.end(vec![alice]).await;
}

#[tokio::test]
async fn an_offer_is_sold_once_and_only_to_who_can_have_it() {
    let market = Market::new(&[(100, 1, ORE, 0, 50, 0)], 2).await;
    // Offers of a character that is long gone, one of them too dear.
    market.stock(1, (9, ORE, 10, 0, 1_000));
    market.stock(2, (9, SWORD, 1, 3, 869_566));
    let (mut alice, mut boris) = (market.enter(1).await, market.enter(2).await);
    alice.send(offer(100, ORE, 50, 2)).await;
    let own = offers(&mut alice).await[0].TradeId;

    // Both want the ore at the same moment.
    let (request, same) = (buy(1), buy(1));
    tokio::join!(alice.send(request), boris.send(same));
    let mut successes = Vec::new();
    for client in [&mut alice, &mut boris] {
        let answer = client.receive_next::<S_TRADE_BROKER_BUY_IT_NOW>().await;
        successes.push(answer.Success);
    }
    successes.sort_unstable();
    assert_eq!(successes, [false, true]);
    let spent = 2 * PURSE - 5 - market.money(1) - market.money(2);
    assert_eq!(spent, 1_150);

    // 869,566 and its 15% are one copper more than a purse. Forged offers, the own one, another
    // currency.
    let mut other = buy(own);
    other.PayWithTcat = true;
    let money = market.money(1);
    for (request, refusal) in [
        (buy(2), Some("SMT_NOT_ENOUGH_MONEY")),
        (buy(1), Some("SMT_CANT_BUY_ALREADY_SELLOUT")),
        (buy(999), Some("SMT_CANT_BUY_ALREADY_SELLOUT")),
        (buy(-1), Some("SMT_CANT_BUY_ALREADY_SELLOUT")),
        (buy(own), None),
        (other, Some("SMT_NOT_ENOUGH_MONEY")),
    ] {
        alice.send(request).await;
        if let Some(refusal) = refusal {
            told(&mut alice, refusal, &[]).await;
        }
        let answer = alice.receive_next::<S_TRADE_BROKER_BUY_IT_NOW>().await;
        assert!(!answer.Success);
    }
    assert_eq!(market.money(1), money);

    // Boris buys what Alice takes back at the same time: one of the two gets it.
    let take_back = C_TRADE_BROKER_UNREGISTER_ITEM { TradeId: own };
    tokio::join!(alice.send(take_back), boris.send(buy(own)));
    let bought = boris.receive_next::<S_TRADE_BROKER_BUY_IT_NOW>().await;
    offers(&mut alice).await;
    let back = market.bag(1).contains(&(ORE, 50));
    assert_ne!(back, bought.Success);
    // The other way round: it is gone from the shop for good.
    assert_eq!(market.db.lock().own_offers(1).unwrap().len(), 0);
    market.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn bought_goods_fill_the_bag_as_far_as_it_goes() {
    let market = Market::new(&[(100, 1, ORE, 0, 95, 0)], 1).await;
    for id in 1..=3 {
        market.stock(id, (9, SWORD, 1, 0, 10));
    }
    market.stock(4, (9, ORE, 5, 0, 10));
    market
        .sql
        .execute(
            "UPDATE broker_offers SET buyer=1,paid=11,sold_at=1000+id",
            [],
        )
        .unwrap();
    // One slot is free.
    let slots = market
        .db
        .lock()
        .container_slots(1, Container::Inventory)
        .unwrap();
    for slot in 2..slots {
        market
            .sql
            .execute(
                "INSERT INTO inventory_items(character_id,item_id,container,slot) VALUES (1,?1,0,?2)",
                (LETTER, slot),
            )
            .unwrap();
    }
    let mut alice = market.enter(1).await;
    alice
        .send(C_TRADE_BROKER_CALC_BOUGHT_ITEM {
            Trades: trades(&[4, 1, 2, 3]),
        })
        .await;
    told(&mut alice, "SMT_MEDIATE_CALCULATE", &[]).await;
    for (item, amount) in [(ORE, "5"), (SWORD, "1")] {
        let name = format!("@item:{item}");
        let got = [("ItemName", name.as_str()), ("ItemAmount", amount)];
        told(&mut alice, "SMT_MEDIATE_CALCULATE_GET_ITEM", &got).await;
    }
    told(&mut alice, "SMT_INVEN_FULL", &[]).await;
    let list = alice
        .receive_next::<S_TRADE_BROKER_BOUGHT_ITEM_LIST>()
        .await;
    let left: Vec<i32> = list.Offers.iter().map(|offer| offer.TradeId).collect();
    assert_eq!(left, [2, 3]);
    assert_eq!(market.bag(1)[..2], [(ORE, 100), (SWORD, 1)]);
    market.end(vec![alice]).await;
}

#[tokio::test]
async fn past_sales_are_listed_and_tell_the_price() {
    let market = Market::new(&[(100, 1, ORE, 0, 50, 0)], 2).await;
    market.stock(1, (1, ORE, 10, 0, 1_000));
    market.stock(2, (1, SWORD, 1, 3, 5_000));
    let mut boris = market.enter(2).await;
    for id in [1, 2] {
        boris.send(buy(id)).await;
        let answer = boris.receive_next::<S_TRADE_BROKER_BUY_IT_NOW>().await;
        assert!(answer.Success);
    }
    market
        .sql
        .execute_batch(
            "UPDATE broker_history SET sold_at=sold_at-100 WHERE id=1;
             INSERT INTO broker_history SELECT 3,seller,seller_name,instance,item_id,amount,enchant,
                 masterwork,unidentified,400,sold_at-86400*4 FROM broker_history WHERE id=1;",
        )
        .unwrap();
    // The request as the client writes it.
    let mut request = vec![0; 0x6C];
    for at in [0x1E, 0x22, 0x36, 0x3A, 0x3E, 0x42] {
        request[at..at + 4].copy_from_slice(&(-1_i32).to_le_bytes());
    }
    request[0x68] = 1;
    for at in [4, 6, 8, 10] {
        let offset = request.len() as u16;
        request[at..at + 2].copy_from_slice(&offset.to_le_bytes());
        request.extend([0, 0]);
    }
    let length = request.len() as u16;
    request[..2].copy_from_slice(&length.to_le_bytes());
    let code = opcode::C_TRADE_BROKER_HISTORY_ITEM_LIST_NEW.to_le_bytes();
    request[2..4].copy_from_slice(&code);
    boris.write(request).await;
    // The last sale first, in entries of 0x4E bytes.
    let list = boris.expect(opcode::S_TRADE_BROKER_HISTORY_ITEM_LIST).await;
    assert_eq!(field_u16(&list, 4).unwrap(), 3);
    assert_eq!(list[8..16], [0, 0, 0, 0, 1, 0, 0, 0]);
    let entry = &list[0x10..];
    assert_eq!(field_u16(entry, 4).unwrap(), 0x10 + 0x4E);
    assert_eq!(i32::from_le_bytes(number(entry, 0x06)), 2);
    assert_eq!(u32::from_le_bytes(number(entry, 0x12)), SWORD);
    assert_eq!(i32::from_le_bytes(number(entry, 0x1A)), 3);
    assert_eq!(entry[0x27], 1);
    let sold_at = i64::from_le_bytes(number(entry, 0x28));
    assert!((sold_at - market.db.lock().clock().now()).abs() < 30);
    assert_eq!(i64::from_le_bytes(number(entry, 0x30)), 5_000);
    let sort = C_TRADE_BROKER_HISTORY_ITEM_LIST_SORT {
        Column: 7,
        Descending: false,
    };
    boris.send(sort).await;
    let list = boris
        .receive_next::<S_TRADE_BROKER_HISTORY_ITEM_LIST>()
        .await;
    let order: Vec<i32> = list.Sales.iter().map(|sale| sale.TradeId).collect();
    assert_eq!(order, [3, 1, 2]);
    boris
        .send(C_TRADE_BROKER_HISTORY_ITEM_LIST_PAGE { Page: 1 })
        .await;

    // What ore sold for in three days: 100 for one; the older sale does not count.
    let mut alice = market.enter(1).await;
    alice
        .send(C_TRADE_BROKER_INPUT_PRICE {
            DbId: 100,
            Unidentified: 0,
        })
        .await;
    let price = alice.receive_next::<S_TRADE_BROKER_INPUT_PRICE>().await;
    assert_eq!((price.Lowest, price.Average), (0, 100));
    market.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn an_offer_ends_after_seven_days() {
    let market = Market::prepared(
        &[],
        1,
        "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (500,0,10001,104,0,1,9),(501,0,20001,104,0,5,0);
         INSERT INTO broker_offers(id,seller,seller_name,instance,item_id,amount,enchant,price,
             registered_at)
             VALUES (1,1,'Alice',500,10001,1,9,100,unixepoch()-86400*7-5),
                    (2,1,'Alice',501,20001,5,0,100,unixepoch()-86400*7+500);",
    )
    .await;
    // The server looks when it starts.
    let mut alice = market.enter(1).await;
    send_empty(&mut alice, opcode::C_TRADE_BROKER_REGISTERED_ITEM_LIST).await;
    assert_eq!(offers(&mut alice).await[0].TradeId, 2);
    let parcel = market.db.lock().list_parcels(1).unwrap().remove(0);
    assert_eq!(parcel.items[0].enchant, 9);
    // The client puts its own words for these.
    let name = format!("@item:{SWORD}");
    let text = "SMT_TRADEBROKER_EXPIRE_ITEM_CONTENTS";
    assert_eq!(parcel.body, sysmsg::format(text, &[("ItemName", &name)]));
    let title = sysmsg::format("SMT_TRADEBROKER_EXPIRE_ITEM_TITLE", &[]);
    assert_eq!(parcel.title, title);
    let taken = market.db.lock().claim_parcel(1, parcel.id).unwrap();
    assert!(matches!(taken, tera_database::TakeParcel::Taken { .. }));
    let back = market.db.lock().item(1, 500).unwrap().unwrap();
    assert_eq!((back.template, back.enchant), (SWORD, 9));
    market.end(vec![alice]).await;
}

fn walk(x: f32) -> C_PLAYER_LOCATION {
    C_PLAYER_LOCATION {
        X: x,
        Y: 1253.0,
        Z: -4410.0,
        DestX: x,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    }
}

async fn closed(client: &mut TestClient, contract: i32) {
    let closed = client.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (28, contract));
}

#[tokio::test]
async fn distance_and_death_close_the_window() {
    let market = Market::new(&[(101, 1, ORE, 0, 80, 0)], 1).await;
    let mut alice = TestClient::connect(market.address, "first", 1).await;
    let npc = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let start = alice.entry.X;
    alice.send(walk(start)).await;
    let contract = open(&mut alice, npc).await;
    // 190 units away it is still open.
    alice.send(walk(start + 190.0)).await;
    alice.send(offer(101, ORE, 5, 100)).await;
    assert_eq!(offers(&mut alice).await.len(), 1);
    alice.send(walk(start + 201.0)).await;
    closed(&mut alice, contract).await;
    alice.send(offer(101, ORE, 5, 100)).await;

    alice.send(walk(start)).await;
    let contract = open(&mut alice, npc).await;
    alice.send(chat("/@killme")).await;
    alice.send(offer(101, ORE, 5, 100)).await;
    closed(&mut alice, contract).await;
    send_empty(&mut alice, opcode::C_TRADE_BROKER_REGISTERED_ITEM_LIST).await;
    send_empty(&mut alice, opcode::C_TRADE_BROKER_HIGHEST_ITEM_LEVEL).await;
    loop {
        match field_u16(&alice.read().await, 2).unwrap() {
            opcode::S_TRADE_BROKER_HIGHEST_ITEM_LEVEL => break,
            code => assert_ne!(code, opcode::S_TRADE_BROKER_REGISTERED_ITEM_LIST),
        }
    }
    assert_eq!(market.bag(1), [(ORE, 75)]);
    assert_eq!(market.money(1), PURSE - 25, "one fee");
    market.end(vec![alice]).await;
}

#[tokio::test]
async fn an_item_in_a_trade_or_in_the_option_window_is_not_offered() {
    let rows = [(100, 1, SWORD, 0, 1, 0), (101, 1, SWORD, 1, 1, 0)];
    let market = Market::new(&rows, 2).await;
    market
        .sql
        .execute_batch(
            "INSERT INTO item_traits(instance,unidentified) VALUES (100,1);
             INSERT INTO item_options VALUES (101,0,0,7),(101,1,0,8);",
        )
        .unwrap();
    // The trade comes first: whoever stands at the broker cannot begin one.
    let mut alice = TestClient::connect(market.address, "first", 1).await;
    let npc = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let mut boris = TestClient::connect(market.address, "second", 2).await;
    alice.expect(opcode::S_SPAWN_USER).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: 3,
            ..Default::default()
        })
        .await;
    let trade = boris.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    boris.send(C_ACCEPT_CONTRACT { Type: 3, Id: trade }).await;
    alice.receive_next::<S_TRADE_BOX>().await;
    alice
        .send(C_ADD_TRADE_BAG {
            Contract: trade,
            Slot: 1,
            Amount: 1,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_TRADE_BOX>().await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 52,
            Data: 100_i64.to_le_bytes().to_vec(),
            ..Default::default()
        })
        .await;
    assert_eq!(alice.receive_next::<S_REQUEST_CONTRACT>().await.Type, 52);
    open(&mut alice, npc).await;
    let refusal = sysmsg::format("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    for instance in [100, 101] {
        alice.send(offer(instance, SWORD, 1, 100)).await;
        while alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message != refusal {}
    }
    assert_eq!(market.bag(1).len(), 2);
    assert_eq!(market.money(1), PURSE);
    market.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn an_offer_comes_from_the_extra_pocket_and_leaves_the_gear_sets() {
    let rows = [(100, 1, SWORD, 0, 1, 0), (101, 1, ORE, 1, 80, 0)];
    let market = Market::prepared(
        &rows,
        1,
        "UPDATE inventory_items SET container=101;
         INSERT INTO equipment_presets(owner,preset,slot,instance)
             VALUES (1,1,1,100),(1,2,1,100);",
    )
    .await;
    let mut alice = market.enter(1).await;
    alice.send(offer(100, SWORD, 1, 100)).await;
    assert_eq!(offers(&mut alice).await[0].DbId, 100);
    let sets = "SELECT COUNT(*) FROM equipment_presets";
    let sets: i64 = market.sql.query_row(sets, [], |row| row.get(0)).unwrap();
    assert_eq!(sets, 0);
    alice.send(offer(101, ORE, 30, 10)).await;
    let own = offers(&mut alice).await;
    let left = market.db.lock().items(1, Container::Pocket).unwrap();
    assert_eq!((left[0].db_id, left[0].amount), (101, 50));
    // What is taken back lies in the bag.
    for offer in &own {
        let id = offer.TradeId;
        alice
            .send(C_TRADE_BROKER_UNREGISTER_ITEM { TradeId: id })
            .await;
        offers(&mut alice).await;
    }
    assert_eq!(market.bag(1), [(SWORD, 1), (ORE, 30)]);
    market.end(vec![alice]).await;
}

#[tokio::test]
async fn an_item_that_binds_on_pickup_binds_to_its_buyer_only() {
    let rows = [(100, 1, CHARM, 0, 1, 0), (101, 1, CHARM, 1, 1, 0)];
    let market = Market::new(&rows, 2).await;
    let (mut alice, mut boris) = (market.enter(1).await, market.enter(2).await);
    let mut own = Vec::new();
    for instance in [100, 101] {
        alice.send(offer(instance, CHARM, 1, 100)).await;
        own = offers(&mut alice).await;
    }
    let bound = |owner, instance| {
        let item = market.db.lock().item(owner, instance).unwrap();
        item.unwrap().soulbound
    };
    alice
        .send(C_TRADE_BROKER_UNREGISTER_ITEM {
            TradeId: own[0].TradeId,
        })
        .await;
    offers(&mut alice).await;
    assert!(!bound(1, 100));
    let id = own[1].TradeId;
    boris.send(buy(id)).await;
    let answer = boris.receive_next::<S_TRADE_BROKER_BUY_IT_NOW>().await;
    assert!(answer.Success);
    boris
        .send(C_TRADE_BROKER_CALC_BOUGHT_ITEM {
            Trades: trades(&[id]),
        })
        .await;
    boris
        .receive_next::<S_TRADE_BROKER_BOUGHT_ITEM_LIST>()
        .await;
    assert!(bound(2, 101));
    market.end(vec![alice, boris]).await;
}

#[tokio::test]
async fn a_player_looks_through_offers_four_times_a_second_at_most() {
    let market = Market::new(&[(100, 1, ORE, 0, 5, 0)], 1).await;
    market.stock(1, (2, ORE, 1, 0, 10));
    let mut alice = TestClient::connect(market.address, "first", 1).await;
    let npc = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    open(&mut alice, npc).await;
    let everything = C_TRADE_BROKER_WAITING_ITEM_LIST_NEW {
        Everything: true,
        ..search()
    };
    let price = C_TRADE_BROKER_INPUT_PRICE {
        DbId: 100,
        Unidentified: 0,
    };
    let past = C_TRADE_BROKER_HISTORY_ITEM_LIST_PAGE { Page: 0 };
    let (list, sales, prices) = (
        opcode::S_TRADE_BROKER_WAITING_ITEM_LIST,
        opcode::S_TRADE_BROKER_HISTORY_ITEM_LIST,
        opcode::S_TRADE_BROKER_INPUT_PRICE,
    );
    let requests = [
        (everything.encode(), list),
        (
            C_TRADE_BROKER_WAITING_ITEM_LIST_SORT {
                Column: 0,
                Descending: false,
            }
            .encode(),
            list,
        ),
        (
            C_TRADE_BROKER_WAITING_ITEM_LIST_PAGE { Page: 0 }.encode(),
            list,
        ),
        (past.encode(), sales),
        (price.encode(), prices),
        (price.encode(), prices),
    ];
    // Each answer is at least the pause after the request before it.
    let mut sent = None;
    for (index, (request, answer)) in requests.into_iter().enumerate() {
        if index == 5 {
            // A new window does not shorten it.
            send_empty(&mut alice, opcode::C_TRADE_BROKER_CLOSE).await;
            open(&mut alice, npc).await;
        }
        let before = sent.replace(tokio::time::Instant::now());
        alice.write(request.unwrap()).await;
        while field_u16(&alice.read().await, 2).unwrap() != answer {}
        if let Some(before) = before {
            let waited = before.elapsed();
            assert!(waited >= Duration::from_millis(249), "{index}: {waited:?}");
        }
    }
    market.end(vec![alice]).await;
}

/// Boris buys, and logs in anew while the purchase still waits for the database.
#[tokio::test]
async fn a_purchase_under_way_is_complete_when_a_new_login_takes_over() {
    let market = Market::new(&[], 2).await;
    market.stock(1, (1, SWORD, 1, 0, 10_007));
    let mut old = market.enter(2).await;
    old.frames_so_far().await;
    let pending = || Arc::strong_count(&market.db);
    let before = pending();
    let stuck = Stuck::new(&market.db);
    old.send(buy(1)).await;
    // Every step that waits for the database holds it.
    while pending() == before {
        tokio::task::yield_now().await;
    }
    let mut new = TestClient::login(market.address, "second").await;
    let bought = pending();
    tokio::join!(new.choose(2), async {
        // The new session asks the database for the character.
        while pending() == bought {
            tokio::task::yield_now().await;
        }
        drop(stuck);
    });
    // Paid once, and sold.
    let paid = PURSE - market.money(2);
    let sold: i64 = market
        .sql
        .query_row(
            "SELECT COUNT(*) FROM broker_offers WHERE sold_at IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!((paid, sold), (11_508, 1));
    new.write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let notice = new.receive_next::<S_TRADE_BROKER_CALC_NOTIFY>().await;
    assert_eq!((notice.Sold, notice.Bought), (0, 1));
    assert_eq!(PURSE - market.money(2), paid);
    drop((old, new));
    market.server.await.unwrap();
}
