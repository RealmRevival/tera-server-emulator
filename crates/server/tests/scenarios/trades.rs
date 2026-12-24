// SPDX-License-Identifier: AGPL-3.0-only
use tera_database::Container;
use tera_protocol::sysmsg;

use super::*;

pub(super) const TRADE: i32 = 3;
const HERBS: u32 = 777;
const KEEPSAKE: u32 = 888;
const SWORD: u32 = 10001;
const ORE: u32 = 555;
/// A box with ore. Nobody has one unless a test gives it.
const CRATE: u32 = 444;

/// Alice and Boris stand together. Alice has 10 herbs (slot 0), an untradable keepsake (1), a
/// bound sword (2) and a free +3 sword (3); Boris has 5 ore and 2 herbs. Both own 1000 money.
struct Market {
    alice: TestClient,
    boris: TestClient,
    db: Database,
    server: tokio::task::JoinHandle<()>,
    temp: tempfile::TempDir,
}

impl Market {
    async fn open(extra: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(&format!(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount,enchant,soulbound)
                 VALUES (1,{HERBS},0,0,10,0,0),(1,{KEEPSAKE},0,1,1,0,0),(1,{SWORD},0,2,1,0,1),
                        (1,{SWORD},0,3,1,3,0),(2,{ORE},0,0,5,0,0),(2,{HERBS},0,1,2,0,0);
                 UPDATE characters SET money=1000;
                 {extra}"
            ))
            .unwrap();
        put(
            &temp,
            "item_metadata.json",
            format!(
                r#"{{"equipment":{{}},"categories":{{"{SWORD}":"dual"}},"cooldowns":{{}},
                    "untradable":[{KEEPSAKE}],"option_pools":{{"{SWORD}":[1]}},
                    "trade_hours":{{"0":12,"{ORE}":1}}}}"#
            ),
        );
        put(
            &temp,
            "boxes.json",
            format!(r#"[{{"Id":{CRATE},"Kind":"Window","Fixed":[[[0,0,0],[[{ORE},1]]]]}}]"#),
        );
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 2).await;
        Self {
            alice: TestClient::connect(address, "first", 1).await,
            boris: TestClient::connect(address, "second", 2).await,
            db,
            server,
            temp,
        }
    }

    async fn invite(&mut self) -> i32 {
        self.alice.send(ask("boris")).await;
        let shown = self.alice.receive_next::<S_REQUEST_CONTRACT>().await;
        let invitation = self.boris.receive_next::<S_REQUEST_CONTRACT>().await;
        assert_eq!(shown, invitation);
        assert_eq!((shown.Type, shown.Time), (TRADE, 30_000));
        assert_eq!(
            (shown.SenderId, shown.RecipientId),
            (player_game_id(1), player_game_id(2))
        );
        says(
            &mut self.boris,
            "SMT_REQUEST_TRADE",
            &[("UserName", "Alice")],
        )
        .await;
        shown.Id
    }

    async fn begin(&mut self) -> i32 {
        let id = self.invite().await;
        self.boris
            .send(C_ACCEPT_CONTRACT {
                Type: TRADE,
                Id: id,
            })
            .await;
        for client in [&mut self.alice, &mut self.boris] {
            assert_eq!(client.receive_next::<S_ACCEPT_CONTRACT>().await.Id, id);
            let empty = client.receive_next::<S_TRADE_BOX>().await;
            assert!(empty.RequesterItems.is_empty() && empty.TargetItems.is_empty());
            says(client, "SMT_BEGINNING_TRADE", &[]).await;
        }
        id
    }

    /// The same box in both windows.
    async fn boxes(&mut self) -> S_TRADE_BOX {
        let shown = self.alice.receive_next::<S_TRADE_BOX>().await;
        assert_eq!(self.boris.receive_next::<S_TRADE_BOX>().await, shown);
        shown
    }

    /// Bag rows (template, amount, enchant) and money of a character.
    fn owned(&self, owner: i32) -> (Vec<(u32, u32, u32)>, i64) {
        let store = self.db.lock();
        let items = store.items(owner, Container::Inventory).unwrap();
        (
            items
                .iter()
                .map(|item| (item.template, item.amount, item.enchant))
                .collect(),
            store.money(owner).unwrap(),
        )
    }

    /// Everything both characters own together: amounts by template, and money.
    fn total(&self) -> (std::collections::BTreeMap<u32, u32>, i64) {
        let mut items = std::collections::BTreeMap::new();
        let mut purse = 0;
        for owner in [1, 2] {
            let (owned, money) = self.owned(owner);
            for (template, amount, _) in owned {
                *items.entry(template).or_default() += amount;
            }
            purse += money;
        }
        (items, purse)
    }

    async fn close(self) {
        drop((self.alice, self.boris));
        self.server.await.unwrap();
        drop(self.temp);
    }
}

pub(super) fn ask(name: &str) -> C_REQUEST_CONTRACT {
    C_REQUEST_CONTRACT {
        Name: name.into(),
        Type: TRADE,
        ..Default::default()
    }
}

fn add(id: i32, slot: i32, amount: i32) -> C_ADD_TRADE_BAG {
    C_ADD_TRADE_BAG {
        Requester: player_game_id(1),
        Target: player_game_id(2),
        Contract: id,
        Pocket: 0,
        Slot: slot,
        Amount: amount,
        Money: 0,
    }
}

fn pay(id: i32, money: i64) -> C_ADD_TRADE_BAG {
    C_ADD_TRADE_BAG {
        Money: money,
        ..add(id, -1, 0)
    }
}

fn done(id: i32, own: i32) -> C_TRADE_BAG_DONE {
    C_TRADE_BAG_DONE {
        Requester: player_game_id(1),
        Target: player_game_id(2),
        Contract: id,
        GameId: player_game_id(own),
    }
}

async fn says(client: &mut TestClient, name: &str, params: &[(&str, &str)]) {
    let line = client.receive_next::<S_TRADE_MESSAGE>().await;
    assert_eq!(line.Message, sysmsg::format(name, params));
}

async fn told(client: &mut TestClient, name: &str, params: &[(&str, &str)]) {
    let line = client.receive_next::<S_SYSTEM_MESSAGE>().await;
    assert_eq!(line.Message, sysmsg::format(name, params));
}

/// Template and amount of each 30-byte record.
fn records(block: &[u8]) -> Vec<(u32, u32)> {
    assert_eq!(block.len() % 30, 0);
    let number = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().unwrap());
    block
        .chunks(30)
        .map(|record| (number(&record[4..8]), number(&record[8..12])))
        .collect()
}

#[tokio::test]
async fn a_trade_swaps_items_and_money_once_both_confirm() {
    let mut market = Market::open("").await;
    let before = market.total();
    let id = market.begin().await;

    // What cannot be passed on is refused when offered.
    market.alice.send(add(id, 1, 1)).await;
    let link = format!("@item:{KEEPSAKE}");
    let refused = [("ItemName", link.as_str())];
    told(&mut market.alice, "SMT_CANNOT_TRADE_THISITEM", &refused).await;
    market.alice.send(add(id, 2, 1)).await;
    let owner = [("UserName", "Alice")];
    told(&mut market.alice, "SMT_BOUND_ITEM", &owner).await;
    market.alice.send(add(id, 9, 1)).await;
    told(&mut market.alice, "SMT_NO_ITEM", &[]).await;

    // An offer beyond the stack changes nothing; both windows see every accepted one.
    market.alice.send(add(id, 0, 11)).await;
    assert!(market.boxes().await.RequesterItems.is_empty());
    market.alice.send(add(id, 0, 4)).await;
    let link = format!("@item:{HERBS}");
    let herbs = [("ItemAmount", "4"), ("ItemName", link.as_str())];
    says(&mut market.alice, "SMT_TRADE_ADD_ITEM", &herbs).await;
    let herbs = [("Opponent", "Alice"), herbs[0], herbs[1]];
    says(&mut market.boris, "SMT_TRADE_ADD_ITEM_OPPONENT", &herbs).await;
    assert_eq!(records(&market.boxes().await.RequesterItems), [(HERBS, 4)]);
    market.alice.send(add(id, 3, 1)).await;
    market.boxes().await;
    // The sword is in the box already.
    market.alice.send(add(id, 3, 1)).await;
    let shown = market.boxes().await;
    assert_eq!(records(&shown.RequesterItems), [(HERBS, 4), (SWORD, 1)]);
    assert_eq!(shown.RequesterItems[56..60], [3, 0, 0, 0]);

    // Money replaces the earlier amount and never exceeds the purse.
    market.boris.send(pay(id, 1001)).await;
    says(&mut market.boris, "SMT_INVALID_MONEY", &[]).await;
    market.boris.send(pay(id, 700)).await;
    assert_eq!(market.boxes().await.TargetMoney, 700);
    market.boris.send(pay(id, 250)).await;
    assert_eq!(market.boxes().await.TargetMoney, 250);
    assert_eq!(market.total(), before);

    // A confirmed side cannot change its offer. A change by the other side voids the
    // confirmation.
    market.alice.send(done(id, 1)).await;
    let shown = market.boxes().await;
    assert_eq!((shown.RequesterReady, shown.TargetReady), (1, 0));
    market.alice.send(pay(id, 5)).await;
    market.alice.send(done(id, 1)).await;
    ping_through(&mut market.alice).await;
    market.boris.send(add(id, 0, 5)).await;
    let shown = market.boxes().await;
    assert_eq!((shown.RequesterReady, shown.RequesterMoney), (0, 0));
    assert_eq!(records(&market.boxes().await.TargetItems), [(ORE, 5)]);

    market.boris.send(done(id, 2)).await;
    let shown = market.boxes().await;
    assert_eq!((shown.RequesterReady, shown.TargetReady), (0, 1));
    // A player confirms only for itself.
    market.alice.send(done(id, 2)).await;
    market.alice.send(done(id, 1)).await;
    market.alice.send(done(id, 1)).await;
    market.boris.send(done(id, 2)).await;
    for client in [&mut market.alice, &mut market.boris] {
        let result = client.receive_next::<S_TRADE_ACCEPT>().await;
        assert_eq!((result.Contract, result.Result), (id, 1));
    }
    let bag = market.alice.receive_next::<S_ITEMLIST>().await;
    assert_eq!(bag.Money, 1250);
    assert!(bag.Items.iter().any(|item| item.Id == ORE as i32));
    assert_eq!(market.boris.receive_next::<S_ITEMLIST>().await.Money, 750);
    let (mut alice, money) = market.owned(1);
    alice.sort_unstable();
    assert_eq!(money, 1250);
    assert_eq!(
        alice,
        [(ORE, 5, 0), (HERBS, 6, 0), (KEEPSAKE, 1, 0), (SWORD, 1, 0)]
    );
    // The herbs joined Boris's own; the ore left its slot free for the sword.
    assert_eq!(market.owned(2), (vec![(SWORD, 1, 3), (HERBS, 6, 0)], 750));
    assert_eq!(market.total(), before);

    // Both are free again.
    market.invite().await;
    market.close().await;
}

#[tokio::test]
async fn an_offered_item_shows_its_options_to_the_other_side_only_while_offered() {
    let mut market = Market::open("").await;
    let sword = {
        let mut store = market.db.lock();
        let bag = store.items(1, Container::Inventory).unwrap();
        for (item, line) in [(&bag[2], 41), (&bag[3], 42)] {
            let mut state = item.state.clone();
            state.options = [vec![line], vec![line + 10]];
            assert!(store.set_item_state(1, item.db_id, &state).unwrap());
        }
        bag[3].db_id as u64
    };
    let herbs = market.db.lock().items(2, Container::Inventory).unwrap()[1].db_id as u64;
    let show = |item| C_SHOW_ITEM_TOOLTIP_EX {
        Type: 20,
        DbId: item,
        ..Default::default()
    };
    // Boris asks for the sword of Alice, then for his own herbs: only those are described.
    let id = market.begin().await;
    for item in [sword, sword - 1, herbs] {
        market.boris.send(show(item)).await;
    }
    let shown = market.boris.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!((shown.DbId, shown.OwnerId), (herbs, player_game_id(2)));

    market.alice.send(add(id, 3, 1)).await;
    market.boxes().await;
    // The bound sword beside it is not offered.
    for item in [sword - 1, sword] {
        market.boris.send(show(item)).await;
    }
    let shown = market.boris.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!((shown.DbId, shown.OwnerId), (sword, player_game_id(1)));
    assert_eq!((shown.Id, shown.Enchant, shown.Amount), (SWORD, 3, 1));
    let lines: Vec<_> = shown.PassivitySets[0].Passivities.iter().collect();
    assert_eq!((shown.PassivitySets.len(), lines.len()), (2, 1));
    assert_eq!(lines[0].Id, 42);
    // Of a stack only the offered part is told.
    market.boris.send(add(id, 1, 1)).await;
    market.boxes().await;
    market.alice.send(show(herbs)).await;
    let shown = market.alice.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!((shown.Amount, shown.AmountTotal), (1, 1));

    // Nothing more once the trade is over.
    market
        .alice
        .send(C_TRADE_BAG_CLOSE {
            Requester: player_game_id(1),
            Target: player_game_id(2),
            Contract: id,
        })
        .await;
    market.boris.receive_next::<S_CANCEL_CONTRACT>().await;
    for item in [sword, herbs] {
        market.boris.send(show(item)).await;
    }
    let shown = market.boris.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    assert_eq!((shown.DbId, shown.Amount), (herbs, 2));
    market.close().await;
}

#[tokio::test]
async fn trades_can_be_refused_withdrawn_and_closed() {
    let mut market = Market::open("").await;
    let before = (market.owned(1), market.owned(2));

    for (name, answer) in [
        ("Nobody", "SMT_OPPONENT_NO_EXIST"),
        ("Alice", "SMT_CHOOSE_DIF_CHAR"),
    ] {
        market.alice.send(ask(name)).await;
        told(&mut market.alice, answer, &[]).await;
    }
    let id = market.invite().await;
    market.alice.send(ask("Boris")).await;
    told(&mut market.alice, "SMT_YOU_ARE_BUSY", &[]).await;
    // Only the target may accept.
    market
        .alice
        .send(C_ACCEPT_CONTRACT {
            Type: TRADE,
            Id: id,
        })
        .await;
    market
        .boris
        .send(C_REJECT_CONTRACT {
            Type: TRADE,
            Id: id,
        })
        .await;
    says(&mut market.boris, "SMT_TRADE_CANCEL", &[]).await;
    let opponent = [("Opponent", "Boris")];
    says(&mut market.alice, "SMT_REJECT_TRADE_OPPONENT", &opponent).await;
    for client in [&mut market.alice, &mut market.boris] {
        assert_eq!(client.receive_next::<S_REJECT_CONTRACT>().await.Id, id);
    }

    let id = market.invite().await;
    market
        .alice
        .send(C_CANCEL_CONTRACT {
            Type: TRADE,
            Id: id,
        })
        .await;
    for client in [&mut market.alice, &mut market.boris] {
        assert_eq!(client.receive_next::<S_CANCEL_CONTRACT>().await.Id, id);
    }

    let id = market.begin().await;
    market.alice.send(add(id, 0, 10)).await;
    market.boris.send(pay(id, 1000)).await;
    market.boxes().await;
    market.boxes().await;
    market.alice.send(done(id, 1)).await;
    market.boxes().await;
    market
        .boris
        .send(C_TRADE_BAG_CLOSE {
            Requester: player_game_id(1),
            Target: player_game_id(2),
            Contract: id,
        })
        .await;
    told(&mut market.boris, "SMT_TRADE_CANCEL", &[]).await;
    told(&mut market.alice, "SMT_TRADE_CANCEL_OPPONENT", &opponent).await;
    for client in [&mut market.alice, &mut market.boris] {
        assert_eq!(client.receive_next::<S_CANCEL_CONTRACT>().await.Id, id);
    }
    // A confirmation that comes too late settles nothing.
    market.boris.send(done(id, 2)).await;
    ping_through(&mut market.boris).await;
    assert_eq!((market.owned(1), market.owned(2)), before);

    // Someone at a service window is busy.
    market
        .boris
        .send(C_REQUEST_CONTRACT {
            Type: 8,
            ..Default::default()
        })
        .await;
    market.boris.receive_next::<S_REQUEST_CONTRACT>().await;
    ping_through(&mut market.boris).await;
    market.alice.send(ask("Boris")).await;
    told(&mut market.alice, "SMT_OPPONENT_IS_BUSY", &[]).await;
    market.close().await;
}

#[tokio::test]
async fn a_full_bag_or_a_changed_stack_opens_the_trade_again() {
    // Boris has no free slot.
    let mut market = Market::open(
        "INSERT INTO inventory_sizes(owner,container,slots) VALUES (2,0,8);
         WITH RECURSIVE n(slot) AS (SELECT 2 UNION ALL SELECT slot+1 FROM n WHERE slot<7)
         INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
         SELECT 2,900+slot,0,slot,1 FROM n;",
    )
    .await;
    let before = (market.owned(1), market.owned(2));
    let id = market.begin().await;
    market.alice.send(add(id, 3, 1)).await;
    market.boxes().await;
    market.boris.send(pay(id, 100)).await;
    market.boxes().await;
    market.alice.send(done(id, 1)).await;
    market.boxes().await;
    market.boris.send(done(id, 2)).await;
    for client in [&mut market.alice, &mut market.boris] {
        assert_eq!(client.receive_next::<S_TRADE_ACCEPT>().await.Result, 0);
    }
    let shown = market.boxes().await;
    assert_eq!((shown.RequesterReady, shown.TargetReady), (0, 0));
    assert_eq!(records(&shown.RequesterItems), [(SWORD, 1)]);
    assert_eq!((market.owned(1), market.owned(2)), before);

    // Giving something away makes room, but by then Alice has thrown most herbs away.
    market.boris.send(add(id, 7, 1)).await;
    market.boxes().await;
    market.alice.send(add(id, 0, 10)).await;
    market.boxes().await;
    market
        .alice
        .send(C_DEL_ITEM {
            GameId: player_game_id(1),
            Slot: 0,
            Amount: 9,
            ..Default::default()
        })
        .await;
    market.alice.receive_next::<S_ITEMLIST>().await;
    let before = (market.owned(1), market.owned(2), market.total());
    market.boris.send(done(id, 2)).await;
    says_until(&mut market.boris, "SMT_TRADE_CONFIRM").await;
    market.alice.send(done(id, 1)).await;
    for client in [&mut market.alice, &mut market.boris] {
        says_until(client, "SMT_NO_ITEM").await;
        assert_eq!(client.receive_next::<S_TRADE_ACCEPT>().await.Result, 0);
    }
    assert_eq!((market.owned(1), market.owned(2), market.total()), before);
    market.close().await;
}

/// Reads trade lines until the parameterless `name`.
async fn says_until(client: &mut TestClient, name: &str) {
    let expected = sysmsg::format(name, &[]);
    while client.receive_next::<S_TRADE_MESSAGE>().await.Message != expected {}
}

#[tokio::test]
async fn leaving_before_the_exchange_ends_the_trade() {
    let mut market = Market::open("").await;
    let before = (market.owned(1), market.owned(2));

    // A teleport leaves the place even inside the same zone.
    let id = market.begin().await;
    market.alice.send(add(id, 0, 10)).await;
    market.boxes().await;
    market.boris.send(done(id, 2)).await;
    market.boxes().await;
    market
        .alice
        .send(C_CHAT {
            Channel: 0,
            Message: "/@teleport 5 0 0 0".into(),
        })
        .await;
    assert_eq!(
        market.boris.receive_next::<S_CANCEL_CONTRACT>().await.Id,
        id
    );
    market.alice.receive_next::<S_LOAD_TOPO>().await;
    market
        .alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    ping_through(&mut market.alice).await;
    market.alice.send(done(id, 1)).await;
    ping_through(&mut market.alice).await;
    assert_eq!((market.owned(1), market.owned(2)), before);
    market.close().await;

    let mut market = Market::open("").await;
    let id = market.begin().await;
    market.alice.send(add(id, 0, 10)).await;
    market.boxes().await;
    market.boris.send(pay(id, 1000)).await;
    market.boxes().await;
    market.alice.send(done(id, 1)).await;
    market.boxes().await;
    let Market {
        mut alice,
        boris,
        db,
        server,
        temp,
    } = market;
    drop(boris);
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, id);
    alice.send(done(id, 1)).await;
    ping_through(&mut alice).await;
    let holdings = |owner| {
        let store = db.lock();
        let items = store.items(owner, Container::Inventory).unwrap();
        let rows = items.iter();
        (
            rows.map(|item| (item.template, item.amount, item.enchant))
                .collect::<Vec<_>>(),
            store.money(owner).unwrap(),
        )
    };
    assert_eq!((holdings(1), holdings(2)), before);
    drop(alice);
    server.await.unwrap();
    drop(temp);
}

#[tokio::test]
async fn an_item_that_ends_soon_cannot_be_offered() {
    // 11 hours are left of the sword, 13 of the herbs, and two of the ore, which needs one.
    let ends = |item: u32, hours: i64| {
        format!(
            "INSERT INTO item_ends SELECT db_id,unixepoch()+{hours}*3600 FROM inventory_items
             WHERE item_id={item} AND soulbound=0;"
        )
    };
    let extra = [ends(SWORD, 11), ends(HERBS, 13), ends(ORE, 2)].concat();
    let mut market = Market::open(&extra).await;
    let id = market.begin().await;
    market.alice.send(add(id, 3, 1)).await;
    let refusal = "SMT_TRADE_CANNOT_TRADE_PERIOD_ITEM";
    told(&mut market.alice, refusal, &[("hour", "12")]).await;
    market.alice.send(add(id, 0, 4)).await;
    market.boxes().await;
    market.boris.send(add(id, 0, 5)).await;
    let offered = market.boxes().await;
    assert_eq!(records(&offered.RequesterItems), [(HERBS, 4)]);
    assert_eq!(records(&offered.TargetItems), [(ORE, 5)]);
    // Time goes on while both think about it; whoever offers what ends too soon by now cannot
    // agree any more.
    let clock = market.db.lock().clock();
    let offered_at = clock.now();
    clock.set(offered_at + 3_700);
    market.alice.send(done(id, 1)).await;
    let refusal = "SMT_TRADE_CANNOT_TRADE_COMPLETE_PERIOD_ITEM";
    told(&mut market.alice, refusal, &[("hour", "12")]).await;
    clock.set(offered_at);
    market.alice.send(done(id, 1)).await;
    market.boxes().await;
    market.boris.send(done(id, 2)).await;
    market.alice.receive_next::<S_TRADE_ACCEPT>().await;
    // A part of a stack ends with the rest of it.
    let herbs = |owner: i32| {
        let items = market.db.lock().items(owner, Container::Inventory).unwrap();
        let herbs = items.into_iter().filter(|item| item.template == HERBS);
        herbs
            .map(|item| (item.amount, item.ends_at.unwrap()))
            .collect::<Vec<_>>()
    };
    let (kept, given) = (herbs(1), herbs(2));
    assert_eq!(kept[0].0, 6);
    assert!(given.contains(&(4, kept[0].1)), "{given:?}");
    market.close().await;
}

#[tokio::test]
async fn a_box_on_offer_cannot_be_opened() {
    let mut market = Market::open(&format!(
        "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
         VALUES (1,{CRATE},0,4,1);"
    ))
    .await;
    let using = || C_USE_ITEM {
        ItemId: CRATE,
        ..Default::default()
    };
    // While its window is open, the box cannot be offered.
    let trade = market.begin().await;
    market.alice.send(using()).await;
    let window = market.alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    market.alice.send(add(trade, 4, 1)).await;
    let in_use = "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT";
    told(&mut market.alice, in_use, &[]).await;
    let cancel = C_GACHA_CANCEL { ContractId: window };
    market.alice.send(cancel).await;
    market.alice.receive_next::<S_CANCEL_CONTRACT>().await;
    // Once it is offered, it cannot be opened.
    market.alice.send(add(trade, 4, 1)).await;
    assert_eq!(records(&market.boxes().await.RequesterItems), [(CRATE, 1)]);
    market.alice.send(using()).await;
    told(&mut market.alice, in_use, &[]).await;
    let owned = market.owned(1).0;
    assert!(owned.contains(&(CRATE, 1, 0)) && owned.iter().all(|item| item.0 != ORE));
    market.close().await;
}

#[tokio::test]
async fn both_look_at_a_trade_of_the_past_and_nobody_else_does() {
    let mut market = Market::open("").await;
    let id = market.begin().await;
    market.alice.send(add(id, 3, 1)).await;
    market.boxes().await;
    market.boris.send(add(id, 0, 5)).await;
    market.boxes().await;
    market.boris.send(pay(id, 250)).await;
    market.boxes().await;
    market.alice.send(done(id, 1)).await;
    market.boxes().await;
    market.boris.send(done(id, 2)).await;
    market.boris.receive_next::<S_TRADE_ACCEPT>().await;

    let page = |page| C_SHOW_TRADE_LOG { Page: page };
    let mut number = 0;
    for client in [&mut market.alice, &mut market.boris] {
        client.send(page(1)).await;
        let log = client.receive_next::<S_SHOW_TRADE_LOG>().await;
        assert_eq!((log.Trades.len(), log.Pages, log.Page), (1, 1, 1));
        let entry = &log.Trades[0];
        let names = (entry.Requester.as_str(), entry.Recipient.as_str());
        assert_eq!(names, ("Alice", "Boris"));
        assert!((entry.Time - market.db.lock().clock().now()).abs() < 60);
        number = entry.Id;
        client.send(C_SHOW_TRADE_ITEM { Id: number }).await;
        let trade = client.receive_next::<S_SHOW_TRADE_ITEM>().await;
        assert_eq!((trade.RequesterMoney, trade.RecipientMoney), (0, 250));
        let kinds = |items: &[TradeLogItem]| -> Vec<_> {
            let items = items.iter();
            items.map(|it| (it.Item, it.Amount, it.Enchant)).collect()
        };
        assert_eq!(kinds(&trade.RequesterItems), [(SWORD, 1, 3)]);
        assert_eq!(kinds(&trade.RecipientItems), [(ORE, 5, 0)]);
    }
    // One entry is as long as the client reads.
    let bytes = TradeLogItem::default();
    let lists = [0, 1].map(|count| {
        let shown = S_SHOW_TRADE_ITEM {
            RequesterItems: vec![bytes.clone(); count],
            ..Default::default()
        };
        shown.encode().unwrap().len()
    });
    assert_eq!(lists, [0x24, 0x24 + 0x2e]);

    // Forty more trades of Boris with somebody else: three pages, the newest first.
    let sql = rusqlite::Connection::open(market.temp.path().join("test.db")).unwrap();
    for other in 100..140 {
        sql.execute(
            "INSERT INTO trades(requester,requester_name,recipient,recipient_name,
                                requester_money,recipient_money,traded_at)
             VALUES (?1,'Clara',2,'Boris',0,0,?1)",
            [other],
        )
        .unwrap();
    }
    for (asked, shown, rows) in [
        (1, 1, 17),
        (3, 3, 7),
        (0, 1, 17),
        (99, 3, 7),
        (i32::MIN, 1, 17),
    ] {
        market.boris.send(page(asked)).await;
        let log = market.boris.receive_next::<S_SHOW_TRADE_LOG>().await;
        assert_eq!((log.Page, log.Pages, log.Trades.len()), (shown, 3, rows));
        assert!(log.Trades.is_sorted_by(|one, next| one.Id > next.Id));
    }
    // Alice took part in none of them.
    let foreign = C_SHOW_TRADE_ITEM { Id: number + 1 };
    market.alice.send(foreign).await;
    ping_through(&mut market.alice).await;
    market.alice.send(page(1)).await;
    let log = market.alice.receive_next::<S_SHOW_TRADE_LOG>().await;
    assert_eq!((log.Trades.len(), log.Pages), (1, 1));
    let Market {
        alice,
        boris,
        db,
        server,
        temp,
    } = market;
    drop((alice, boris));
    server.await.unwrap();

    // Who comes after a deleted character does not see its trades; the other side still does.
    assert!(db.lock().delete("first", 1).unwrap());
    let store = db.lock();
    assert!(store.trade_log(1, 1, 17).unwrap().0.is_empty());
    assert!(
        store
            .trade_log(0, 1, 17)
            .unwrap()
            .0
            .iter()
            .all(|it| it.names[0] == "Alice")
    );
    assert!(store.past_trade(2, number).unwrap().is_some());
    drop((store, temp));
}
