// SPDX-License-Identifier: AGPL-3.0-only

//! Merchants that take the points of a reputation. The Vanguard quartermaster of Highwatch
//! (183:2058) sells glyph tokens and scrolls.

use super::*;
use tera_database::Container;

const VANGUARD: i32 = 609;
const QUARTERMASTER: (u16, u32) = (183, 2058);
const POINT_SHOP: i32 = 49;
/// Stack to ten; 300 points each.
const GLYPHS: u32 = 97000;
/// Does not stack; 2,000 points.
const SCROLL: u32 = 4903;
/// Takes a higher grade than anybody has.
const HIGH_RANK: u32 = 97001;
/// Belongs to an event.
const EVENT: u32 = 97002;
/// The client data has no price for it.
const UNPRICED: u32 = 97003;
/// Nothing can use it yet.
const HELD_BACK: u32 = 340_006;
const DOOR: [f32; 3] = [16_260.0, 1_253.0, -4_410.0];

struct World {
    db: Database,
    sql: rusqlite::Connection,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

impl World {
    /// Alice with `points` next to the quartermaster.
    async fn new(points: i32) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        let sql = rusqlite::Connection::open(&path).unwrap();
        sql.busy_timeout(Duration::from_secs(5)).unwrap();
        db.lock().set_reputation(1, VANGUARD, points).unwrap();
        let write = |name: &str, text: &str| {
            std::fs::write(temp.path().join(name), text).unwrap();
        };
        write(
            "item_metadata.json",
            r#"{"equipment":{},"categories":{},"cooldowns":{},
                "max_stacks":{"97000":10},"event_items":[97002]}"#,
        );
        write(
            "reputations.json",
            r#"[{"Id":609,"Group":3,"Grade":6,"MostPoints":20000,"Goods":{
                "97000":{"Price":300,"Grade":6},"97001":{"Price":300,"Grade":7},
                "97002":{"Price":300,"Grade":6},"4903":{"Price":2000,"Grade":5},
                "340006":{"Price":2250,"Grade":6}}}]"#,
        );
        let (zone, template) = QUARTERMASTER;
        write(
            "villager_services.json",
            &format!(
                r#"[{{"HuntingZoneId":{zone},"TemplateId":{template},"Services":1,
                    "Title":"Vanguard Initiative Quartermaster"}}]"#
            ),
        );
        write(
            "gameplay.json",
            &format!(
                r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":{zone},"TemplateId":{template}}},
                    "Name":"Sionne","Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
                    "Spawns":[{{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}}]}}]}}"#
            ),
        );
        let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        catalog
            .load_gameplay_rules(&temp.path().join("gameplay.json"))
            .unwrap();
        let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
        Self {
            db,
            sql,
            address,
            server,
            _temp: temp,
        }
    }

    fn points(&self) -> i32 {
        self.db.lock().reputations(1).unwrap()[0].1
    }

    fn bag(&self) -> Vec<(u32, u32)> {
        let items = self.db.lock().items(1, Container::Inventory).unwrap();
        items.iter().map(|row| (row.template, row.amount)).collect()
    }

    /// Alice in the world, and the merchant she sees.
    async fn alice(&self) -> (TestClient, u64) {
        let mut alice = TestClient::connect(self.address, "first", 1).await;
        let merchant = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
        (alice, merchant)
    }
}

fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
    let kind = |frame: &&Vec<u8>| field_u16(frame, 2).unwrap() == P::OPCODE;
    let packets = frames.iter().filter(kind);
    packets.map(|frame| P::decode(frame).unwrap()).collect()
}

fn said(frames: &[Vec<u8>]) -> Vec<String> {
    let messages = all::<S_SYSTEM_MESSAGE>(frames).into_iter();
    messages.map(|said| said.Message).collect()
}

fn message(name: &str, values: &[(&str, &str)]) -> Vec<String> {
    vec![tera_protocol::sysmsg::format(name, values)]
}

/// The next frame with this opcode, as it came.
async fn raw(alice: &mut TestClient, opcode: u16) -> Vec<u8> {
    loop {
        let frame = alice.read().await;
        if field_u16(&frame, 2).unwrap() == opcode {
            return frame;
        }
    }
}

/// Talks to the merchant and chooses the only entry of its menu.
async fn talk(alice: &mut TestClient, merchant: u64) {
    alice.send(C_NPC_CONTACT { GameId: merchant }).await;
    let menu = alice.receive_next::<S_DIALOG>().await;
    // Not the general goods of a merchant without a list of its own.
    let entries: Vec<_> = menu
        .Buttons
        .iter()
        .filter(|button| button.Text == "Open Shop")
        .collect();
    assert_eq!(entries.len(), 1);
    alice
        .send(C_DIALOG {
            Id: menu.Id,
            Index: entries[0].Index,
            ..Default::default()
        })
        .await;
}

async fn open(alice: &mut TestClient, merchant: u64) -> (i32, S_POINT_STORE_SELL_LIST) {
    talk(alice, merchant).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, POINT_SHOP);
    (contract.Id, alice.receive_next().await)
}

fn add(contract: i32, item: u32, amount: i32) -> C_POINT_STORE_BUY_ADD_BASKET {
    C_POINT_STORE_BUY_ADD_BASKET {
        GameId: player_game_id(1),
        ContractId: contract,
        ItemId: item,
        Amount: amount,
    }
}

fn remove(contract: i32, item: u32, amount: i32) -> C_POINT_STORE_BUY_DEL_BASKET {
    C_POINT_STORE_BUY_DEL_BASKET {
        GameId: player_game_id(1),
        ContractId: contract,
        ItemId: item,
        Amount: amount,
    }
}

fn commit(contract: i32) -> C_POINT_STORE_COMMIT {
    C_POINT_STORE_COMMIT {
        GameId: player_game_id(1),
        ContractId: contract,
    }
}

/// What the client sends by itself after a purchase.
fn ask_again(menu: i32) -> C_REQUEST_CONTRACT {
    C_REQUEST_CONTRACT {
        Type: POINT_SHOP,
        Data: menu.to_le_bytes().to_vec(),
        Param: menu,
        ..Default::default()
    }
}

fn walk(x: f32) -> C_PLAYER_LOCATION {
    let [_, y, z] = DOOR;
    C_PLAYER_LOCATION {
        X: x,
        Y: y,
        Z: z,
        DestX: x,
        DestY: y,
        DestZ: z,
        ..Default::default()
    }
}

fn at(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[tokio::test]
async fn a_merchant_takes_points_and_gives_the_goods_once() {
    let world = World::new(3_000).await;
    let (mut alice, merchant) = world.alice().await;
    let user = player_game_id(1).to_le_bytes();
    talk(&mut alice, merchant).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, POINT_SHOP);

    // The offsets the client reads.
    let list = raw(&mut alice, opcode::S_POINT_STORE_SELL_LIST).await;
    assert_eq!(
        (field_u16(&list, 6).unwrap(), &list[8..16]),
        (37, &user[..])
    );
    assert_eq!((at(&list, 16), at(&list, 20)), (contract.Id, 609));
    assert_eq!((at(&list, 24), at(&list, 28)), (3_000, 6));
    assert_eq!((list[32], at(&list, 33)), (0, VANGUARD));
    let first = field_u16(&list, 43).unwrap() as usize;
    assert_eq!(field_u16(&list, first).unwrap() as usize, first);
    assert_eq!(field_u16(&list, first + 2).unwrap() as usize, first + 30);
    let offer = [4, 8, 12].map(|offset| at(&list, first + offset));
    assert_eq!(offer, [GLYPHS as i32, 300, 6]);
    let no_limits = [0, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0];
    assert_eq!(list[first + 16..first + 30], no_limits);
    let list = S_POINT_STORE_SELL_LIST::decode(&list).unwrap();
    let goods: Vec<_> = list.Tabs.iter().flat_map(|tab| &tab.Items).collect();
    let goods: Vec<_> = goods.iter().map(|good| (good.ItemId, good.Price)).collect();
    assert_eq!(goods, [(GLYPHS, 300), (HIGH_RANK, 300), (SCROLL, 2_000)]);

    alice.send(add(contract.Id, GLYPHS, 3)).await;
    let basket = raw(&mut alice, opcode::S_POINT_STORE_BASKET).await;
    assert_eq!(basket.len(), 32 + 12);
    assert_eq!((&basket[8..16], at(&basket, 16)), (&user[..], contract.Id));
    let money = [20, 24, 28, 36, 40].map(|offset| at(&basket, offset));
    assert_eq!(money, [3_000, 6, 900, GLYPHS as i32, 3]);
    alice.send(add(contract.Id, SCROLL, 1)).await;
    raw(&mut alice, opcode::S_POINT_STORE_BASKET).await;
    assert_eq!((world.points(), world.bag()), (3_000, vec![]));

    // Two commits in a row buy once.
    alice.send(commit(contract.Id)).await;
    alice.send(commit(contract.Id)).await;
    let frames = alice.frames_so_far().await;
    let accepted = all::<S_ACCEPT_CONTRACT>(&frames);
    assert_eq!(accepted.len(), 1);
    assert_eq!(
        (accepted[0].Type, accepted[0].Id),
        (POINT_SHOP, contract.Id)
    );
    let left = &all::<S_UPDATE_NPCGUILD>(&frames)[0];
    assert_eq!(
        (left.Reputation, left.Points, left.Grade),
        (VANGUARD, 100, 6)
    );
    assert!(!all::<S_ITEMLIST>(&frames).is_empty());
    assert_eq!(world.points(), 100);
    assert_eq!(world.bag(), [(GLYPHS, 3), (SCROLL, 1)]);

    // The client asks for the next contract on the same menu. A hundred points are too few, and
    // the basket stays for another try.
    alice.send(add(contract.Id, GLYPHS, 1)).await;
    alice.send(ask_again(609)).await;
    let next = alice.receive_next::<S_POINT_STORE_SELL_LIST>().await;
    assert_ne!(next.ContractId, contract.Id);
    assert_eq!(next.Points, 100);
    alice.send(add(next.ContractId, GLYPHS, 1)).await;
    alice.send(commit(next.ContractId)).await;
    let lacks = [("NPCGuildName", "@npcguild:609")];
    let lacks = message("SMT_POINTSTORE_LACK_REPUTATION", &lacks);
    assert_eq!(said(&alice.frames_so_far().await), lacks);
    assert_eq!(world.points(), 100);
    world.db.lock().set_reputation(1, VANGUARD, 300).unwrap();
    alice.send(commit(next.ContractId)).await;
    alice.receive_next::<S_ACCEPT_CONTRACT>().await;
    alice.frames_so_far().await;
    assert_eq!((world.points(), world.bag()[0]), (0, (GLYPHS, 4)));

    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_point_shop_gives_nothing_to_forged_requests() {
    let world = World::new(20_000).await;
    let (mut alice, merchant) = world.alice().await;
    // Nothing is open yet.
    alice.send(ask_again(609)).await;
    alice.send(add(80_000, GLYPHS, 1)).await;
    let (contract, list) = open(&mut alice, merchant).await;
    assert_eq!(list.ContractId, contract);
    alice.frames_so_far().await;

    // What is not on offer, other contracts, other players, and the requests of token shops.
    for item in [EVENT, UNPRICED, HELD_BACK, 98_309] {
        alice.send(add(contract, item, 1)).await;
    }
    alice.send(add(contract + 1, GLYPHS, 1)).await;
    let stranger = player_game_id(2);
    alice
        .send(C_POINT_STORE_BUY_ADD_BASKET {
            GameId: stranger,
            ..add(contract, GLYPHS, 1)
        })
        .await;
    alice
        .send(C_MEDAL_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(1),
            ContractId: contract,
            ItemId: GLYPHS,
            Amount: 1,
        })
        .await;
    alice.send(remove(contract, GLYPHS, 1)).await;
    alice.send(commit(contract)).await;
    let frames = alice.frames_so_far().await;
    assert!(all::<S_POINT_STORE_BASKET>(&frames).is_empty());
    assert!(all::<S_ACCEPT_CONTRACT>(&frames).is_empty());
    assert!(said(&frames).is_empty());

    // The grade counts, and so do amounts and the room in the basket.
    alice.send(add(contract, HIGH_RANK, 1)).await;
    let frames = alice.frames_so_far().await;
    assert_eq!(
        said(&frames),
        message("SMT_CANNOT_BUY_REPUTATION_ITEM", &[])
    );
    let full = message("SMT_MERCHANT_CANNOT_INSERT_BASKET_FULL", &[]);
    for (item, amount) in [
        (GLYPHS, 0),
        (GLYPHS, -1),
        (GLYPHS, 181),
        (GLYPHS, i32::MAX),
        (SCROLL, 2),
    ] {
        alice.send(add(contract, item, amount)).await;
        assert_eq!(said(&alice.frames_so_far().await), full, "{item} {amount}");
    }
    alice.send(add(contract, GLYPHS, 180)).await;
    let basket = alice.receive_next::<S_POINT_STORE_BASKET>().await;
    assert_eq!((basket.Items.len(), basket.Cost), (18, 54_000));
    alice.send(commit(contract)).await;
    assert_eq!(said(&alice.frames_so_far().await).len(), 1);
    alice.send(remove(contract, GLYPHS, 180)).await;
    let basket = alice.receive_next::<S_POINT_STORE_BASKET>().await;
    assert_eq!((basket.Items.len(), basket.Cost), (0, 0));

    // A full bag leaves everything as it was.
    let slots = world
        .db
        .lock()
        .container_slots(1, Container::Inventory)
        .unwrap();
    for slot in 0..slots {
        let sql = "INSERT INTO inventory_items (character_id,item_id,container,slot,amount)
                   VALUES (1,299001,0,?1,1)";
        world.sql.execute(sql, [slot]).unwrap();
    }
    alice.send(add(contract, GLYPHS, 1)).await;
    alice.send(commit(contract)).await;
    let frames = alice.frames_so_far().await;
    assert_eq!(said(&frames), message("SMT_INVEN_FULL", &[]));
    assert_eq!(all::<S_POINT_STORE_BASKET>(&frames).len(), 2);
    assert_eq!(
        (world.points(), world.bag().len()),
        (20_000, slots as usize)
    );

    alice
        .send(C_CANCEL_CONTRACT {
            Type: POINT_SHOP,
            Id: contract,
        })
        .await;
    assert_eq!(alice.receive_next::<S_CANCEL_CONTRACT>().await.Id, contract);
    alice.send(commit(contract)).await;
    let frames = alice.frames_so_far().await;
    assert!(all::<S_ACCEPT_CONTRACT>(&frames).is_empty());
    assert_eq!(world.points(), 20_000);

    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_point_shop_stays_with_its_merchant() {
    let world = World::new(1_000).await;
    let (mut alice, merchant) = world.alice().await;
    let (contract, _) = open(&mut alice, merchant).await;
    // Bought from the edge of its range, the next contract is still there and not here.
    let edge = 16_290.0 - 340.0;
    alice.send(walk(edge)).await;
    alice.send(add(contract, GLYPHS, 1)).await;
    alice.send(commit(contract)).await;
    alice.receive_next::<S_ACCEPT_CONTRACT>().await;
    alice.send(ask_again(609)).await;
    let next = alice
        .receive_next::<S_POINT_STORE_SELL_LIST>()
        .await
        .ContractId;
    alice.send(add(next, GLYPHS, 1)).await;
    alice.receive_next::<S_POINT_STORE_BASKET>().await;
    alice.send(walk(edge - 20.0)).await;
    let ended = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((ended.Type, ended.Id), (POINT_SHOP, next));
    alice.send(commit(next)).await;
    alice.send(ask_again(609)).await;
    let frames = alice.frames_so_far().await;
    assert!(all::<S_ACCEPT_CONTRACT>(&frames).is_empty());
    assert!(all::<S_POINT_STORE_SELL_LIST>(&frames).is_empty());
    assert_eq!(world.points(), 700);

    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn the_request_window_leads_to_the_merchants_from_level_65_on() {
    for (level, leads) in [(64, false), (65, true)] {
        let world = World::new(0).await;
        let sql = "UPDATE characters SET level=?1";
        world.sql.execute(sql, [level]).unwrap();
        let (mut alice, _) = world.alice().await;
        alice.send(C_REQUEST_REPUTATION_STORE_TELEPORT {}).await;
        if leads {
            assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, 7031);
        } else {
            assert!(all::<S_LOAD_TOPO>(&alice.frames_so_far().await).is_empty());
        }
        drop(alice);
        world.server.await.unwrap();
    }
}
