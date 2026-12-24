// SPDX-License-Identifier: AGPL-3.0-only

//! Merchants that take the points of a reputation. The crystal merchant of Highwatch
//! (183:2059) sells crystals for Vanguard points.

use super::*;
use tera_database::Container;

const VANGUARD: i32 = 609;
const MERCHANT: (u16, u32) = (183, 2059);
const MENU: i32 = 6090;
const POINT_SHOP: i32 = 49;
/// Stack to ten; 300 points each.
const NIVEOTS: u32 = 8626;
/// Does not stack; 2,000 points.
const ZYRK: u32 = 8912;
/// Takes a higher grade than anybody has.
const HIGH_RANK: u32 = 8633;
/// Belongs to an event.
const EVENT: u32 = 8127;
/// The client data has no price for it.
const UNPRICED: u32 = 8113;
/// Nothing can use it yet.
const HELD_BACK: u32 = 96_107;
const DOOR: [f32; 3] = [16_260.0, 1_253.0, -4_410.0];

struct World {
    db: Database,
    sql: rusqlite::Connection,
    address: std::net::SocketAddr,
    server: tokio::task::JoinHandle<()>,
    _temp: tempfile::TempDir,
}

impl World {
    /// Alice with `points` next to the merchant.
    async fn new(points: i32) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = empty_inventory_fixture(&path);
        let sql = rusqlite::Connection::open(&path).unwrap();
        sql.busy_timeout(Duration::from_secs(5)).unwrap();
        db.lock().set_reputation(1, VANGUARD, points).unwrap();
        let write = |name: &str, text: &str| {
            put(&temp, name, text);
        };
        write(
            "item_metadata.json",
            r#"{"equipment":{},"categories":{},"cooldowns":{},
                "max_stacks":{"8626":10,"9351":100},"event_items":[8127]}"#,
        );
        write(
            "reputations.json",
            r#"[{"Id":609,"Group":3,"Grade":6,"MostPoints":20000,"Goods":{
                "8626":{"Price":300,"Grade":6},"8633":{"Price":300,"Grade":7},
                "8127":{"Price":300,"Grade":6},"8912":{"Price":2000,"Grade":5},
                "96107":{"Price":2250,"Grade":6}}},
                {"Id":901,"Group":5,"Grade":5,"MostPoints":2000000,"Goods":{
                "9351":{"Price":3125,"Grade":5},"90201":{"Price":135000,"Grade":5},
                "208050":{"Price":200000,"Grade":5}}}]"#,
        );
        let (zone, template) = MERCHANT;
        write(
            "villager_services.json",
            &format!(
                r#"[{{"HuntingZoneId":{zone},"TemplateId":{template},"Services":1,
                    "Title":"Crystal Merchant"}}]"#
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

fn said(frames: &[Vec<u8>]) -> Vec<String> {
    let messages = all::<S_SYSTEM_MESSAGE>(frames).into_iter();
    messages.map(|said| said.Message).collect()
}

fn message(name: &str, values: &[(&str, &str)]) -> Vec<String> {
    vec![tera_protocol::sysmsg::format(name, values)]
}

/// Credits of battlegrounds, and the shop for them.
const CREDITS: i32 = 901;
const CREDIT_MENU: i32 = 141;
const CREDIT_SHOP: i32 = 50;
/// 3,125 credits each.
const PARTICLE: u32 = 9351;
/// A weapon for 135,000 credits.
const SWORDS: u32 = 90_201;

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
    assert_eq!((i32_at(&list, 16), i32_at(&list, 20)), (contract.Id, MENU));
    assert_eq!((i32_at(&list, 24), i32_at(&list, 28)), (3_000, 6));
    assert_eq!((list[32], i32_at(&list, 33)), (0, VANGUARD));
    let first = field_u16(&list, 43).unwrap() as usize;
    assert_eq!(field_u16(&list, first).unwrap() as usize, first);
    assert_eq!(field_u16(&list, first + 2).unwrap() as usize, first + 30);
    let offer = [4, 8, 12].map(|offset| i32_at(&list, first + offset));
    assert_eq!(offer, [NIVEOTS as i32, 300, 6]);
    let no_limits = [0, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0];
    assert_eq!(list[first + 16..first + 30], no_limits);
    let list = S_POINT_STORE_SELL_LIST::decode(&list).unwrap();
    let goods: Vec<_> = list.Tabs.iter().flat_map(|tab| &tab.Items).collect();
    let goods: Vec<_> = goods.iter().map(|good| (good.ItemId, good.Price)).collect();
    assert_eq!(goods, [(NIVEOTS, 300), (HIGH_RANK, 300), (ZYRK, 2_000)]);

    alice.send(add(contract.Id, NIVEOTS, 3)).await;
    let basket = raw(&mut alice, opcode::S_POINT_STORE_BASKET).await;
    assert_eq!(basket.len(), 32 + 12);
    assert_eq!(
        (&basket[8..16], i32_at(&basket, 16)),
        (&user[..], contract.Id)
    );
    let money = [20, 24, 28, 36, 40].map(|offset| i32_at(&basket, offset));
    assert_eq!(money, [3_000, 6, 900, NIVEOTS as i32, 3]);
    alice.send(add(contract.Id, ZYRK, 1)).await;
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
    assert_eq!(world.bag(), [(NIVEOTS, 3), (ZYRK, 1)]);

    // The client asks for the next contract on the same menu. A hundred points are too few, and
    // the basket stays for another try.
    alice.send(add(contract.Id, NIVEOTS, 1)).await;
    alice.send(ask_again(MENU)).await;
    let next = alice.receive_next::<S_POINT_STORE_SELL_LIST>().await;
    assert_ne!(next.ContractId, contract.Id);
    assert_eq!(next.Points, 100);
    alice.send(add(next.ContractId, NIVEOTS, 1)).await;
    alice.send(commit(next.ContractId)).await;
    let lacks = [("NPCGuildName", "@npcguild:609")];
    let lacks = message("SMT_POINTSTORE_LACK_REPUTATION", &lacks);
    assert_eq!(said(&alice.frames_so_far().await), lacks);
    assert_eq!(world.points(), 100);
    world.db.lock().set_reputation(1, VANGUARD, 300).unwrap();
    alice.send(commit(next.ContractId)).await;
    alice.receive_next::<S_ACCEPT_CONTRACT>().await;
    alice.frames_so_far().await;
    assert_eq!((world.points(), world.bag()[0]), (0, (NIVEOTS, 4)));

    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_point_shop_gives_nothing_to_forged_requests() {
    let world = World::new(20_000).await;
    let (mut alice, merchant) = world.alice().await;
    // Nothing is open yet.
    alice.send(ask_again(MENU)).await;
    alice.send(add(80_000, NIVEOTS, 1)).await;
    let (contract, list) = open(&mut alice, merchant).await;
    assert_eq!(list.ContractId, contract);
    alice.frames_so_far().await;

    // What is not on offer, other contracts, other players, and the requests of token shops.
    for item in [EVENT, UNPRICED, HELD_BACK, 98_309] {
        alice.send(add(contract, item, 1)).await;
    }
    alice.send(add(contract + 1, NIVEOTS, 1)).await;
    let stranger = player_game_id(2);
    alice
        .send(C_POINT_STORE_BUY_ADD_BASKET {
            GameId: stranger,
            ..add(contract, NIVEOTS, 1)
        })
        .await;
    alice
        .send(C_MEDAL_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(1),
            ContractId: contract,
            ItemId: NIVEOTS,
            Amount: 1,
        })
        .await;
    alice.send(remove(contract, NIVEOTS, 1)).await;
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
        (NIVEOTS, 0),
        (NIVEOTS, -1),
        (NIVEOTS, 181),
        (NIVEOTS, i32::MAX),
        (ZYRK, 2),
    ] {
        alice.send(add(contract, item, amount)).await;
        assert_eq!(said(&alice.frames_so_far().await), full, "{item} {amount}");
    }
    alice.send(add(contract, NIVEOTS, 180)).await;
    let basket = alice.receive_next::<S_POINT_STORE_BASKET>().await;
    assert_eq!((basket.Items.len(), basket.Cost), (18, 54_000));
    alice.send(commit(contract)).await;
    assert_eq!(said(&alice.frames_so_far().await).len(), 1);
    alice.send(remove(contract, NIVEOTS, 180)).await;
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
    alice.send(add(contract, NIVEOTS, 1)).await;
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
async fn whoever_talks_stands_near() {
    let world = World::new(1_000).await;
    let (mut alice, merchant) = world.alice().await;
    let place = 16_290.0;
    // Over the ground, and up or down.
    for (away, above, answers) in [
        (185.0, 0.0, false),
        (178.0, 0.0, true),
        (100.0, 155.0, false),
        (100.0, 145.0, true),
        (100.0, -155.0, false),
    ] {
        let mut step = walk(place - away);
        (step.Z, step.DestZ) = (step.Z + above, step.DestZ + above);
        ask(&mut alice, step).await;
        let frames = ask(&mut alice, C_NPC_CONTACT { GameId: merchant }).await;
        let talks = !all::<S_DIALOG>(&frames).is_empty();
        assert_eq!(talks, answers, "{away} away and {above} above");
    }
    drop(alice);
    world.server.await.unwrap();
}

/// Saleron stands far below the platform where players meet him.
#[tokio::test]
async fn a_giant_talks_to_whoever_stands_before_its_face() {
    let world = Setup::new()
        .file(
            "gameplay.json",
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":237,"TemplateId":1102},"Name":"Saleron",
                "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
                "Spawns":[{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
        )
        .host(1)
        .await;
    let mut alice = world.alice().await;
    let giant = alice.receive_next::<S_SPAWN_NPC>().await.GameId;
    let platform = [16_290.0 + 633.0, 1_253.0 - 478.0, -4_410.0 + 1_241.0];
    for (place, answers) in [(platform, true), (DOOR, false)] {
        let [x, y, z] = place;
        let step = C_PLAYER_LOCATION {
            X: x,
            Y: y,
            Z: z,
            DestX: x,
            DestY: y,
            DestZ: z,
            ..Default::default()
        };
        ask(&mut alice, step).await;
        let frames = ask(&mut alice, C_NPC_CONTACT { GameId: giant }).await;
        assert_eq!(!all::<S_DIALOG>(&frames).is_empty(), answers, "{place:?}");
    }
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn the_battleground_window_opens_the_shop_for_its_credits() {
    let world = World::new(20_000).await;
    world.db.lock().set_reputation(1, CREDITS, 13_500).unwrap();
    let credits = || {
        let known = world.db.lock().reputations(1).unwrap();
        known.iter().find(|row| row.0 == CREDITS).unwrap().1
    };
    let (mut alice, _) = world.alice().await;
    let user = player_game_id(1);
    // The points of merchants, and those of nothing, open no shop here.
    for forged in [VANGUARD, 0, -1, 902] {
        alice
            .send(C_VIEW_BATTLEFIELD_STORE { Reputation: forged })
            .await;
    }
    let frames = alice.frames_so_far().await;
    assert!(all::<S_REQUEST_CONTRACT>(&frames).is_empty());

    let view = C_VIEW_BATTLEFIELD_STORE {
        Reputation: CREDITS,
    };
    alice.send(view.clone()).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!(contract.Type, CREDIT_SHOP);
    // The offsets the client reads.
    let list = raw(&mut alice, opcode::S_BATTLE_FIELD_POINT_STORE_SELL_LIST).await;
    assert_eq!(list[8..16], user.to_le_bytes());
    let header = [16, 20, 24, 28, 32].map(|offset| i32_at(&list, offset));
    assert_eq!(header, [contract.Id, CREDIT_MENU, 13_500, 5, CREDITS]);
    let tab = field_u16(&list, 6).unwrap() as usize;
    assert_eq!((tab, i32_at(&list, tab + 8)), (36, 1411));
    let swords = field_u16(&list, tab + 6).unwrap() as usize;
    let offer = [4, 8, 12].map(|offset| i32_at(&list, swords + offset));
    assert_eq!(offer, [SWORDS as i32, 135_000, 5]);
    let list = S_BATTLE_FIELD_POINT_STORE_SELL_LIST::decode(&list).unwrap();
    let goods: Vec<_> = list.Tabs.iter().flat_map(|tab| &tab.Items).collect();
    let goods: Vec<_> = goods.iter().map(|good| good.ItemId).collect();
    assert_eq!(goods, [SWORDS, PARTICLE], "without what is held back");

    let add = |contract, item, amount| C_BATTLE_FIELD_POINT_STORE_BUY_ADD_BASKET {
        GameId: user,
        ContractId: contract,
        ItemId: item,
        Amount: amount,
    };
    let commit = |contract| C_BATTLE_FIELD_POINT_STORE_COMMIT {
        GameId: user,
        ContractId: contract,
    };
    alice.send(add(contract.Id, PARTICLE, 5)).await;
    let basket = raw(&mut alice, opcode::S_BATTLE_FIELD_POINT_STORE_BASKET).await;
    assert_eq!(basket.len(), 32 + 12);
    let money = [16, 20, 24, 28, 36, 40].map(|offset| i32_at(&basket, offset));
    assert_eq!(money, [contract.Id, 13_500, 5, 15_625, PARTICLE as i32, 5]);
    // Too few credits, and the requests of merchants do not reach this shop.
    alice.send(commit(contract.Id)).await;
    let lacks = [("NPCGuildName", "@npcguild:901")];
    let lacks = message("SMT_POINTSTORE_LACK_REPUTATION", &lacks);
    assert_eq!(said(&alice.frames_so_far().await), lacks);
    alice
        .send(C_BATTLE_FIELD_POINT_STORE_BUY_DEL_BASKET {
            GameId: user,
            ContractId: contract.Id,
            ItemId: PARTICLE,
            Amount: 1,
        })
        .await;
    alice.send(add(contract.Id, 208_050, 1)).await;
    alice.send(add(contract.Id, NIVEOTS, 1)).await;
    alice.send(self::commit(contract.Id)).await;
    let frames = alice.frames_so_far().await;
    let baskets = all::<S_BATTLE_FIELD_POINT_STORE_BASKET>(&frames);
    assert_eq!((baskets.len(), baskets[0].Cost), (1, 12_500));
    assert!(all::<S_ACCEPT_CONTRACT>(&frames).is_empty());
    assert_eq!((credits(), world.bag()), (13_500, vec![]));

    // Two commits in a row buy once.
    alice.send(commit(contract.Id)).await;
    alice.send(commit(contract.Id)).await;
    let frames = alice.frames_so_far().await;
    let accepted = all::<S_ACCEPT_CONTRACT>(&frames);
    assert_eq!((accepted.len(), accepted[0].Type), (1, CREDIT_SHOP));
    let left = &all::<S_UPDATE_NPCGUILD>(&frames)[0];
    assert_eq!((left.Reputation, left.Points), (CREDITS, 1_000));
    assert_eq!((credits(), world.bag()), (1_000, vec![(PARTICLE, 4)]));
    assert_eq!(world.points(), 20_000);

    // The client asks for the next contract as at a merchant.
    let again = C_REQUEST_CONTRACT {
        Type: CREDIT_SHOP,
        ..ask_again(CREDIT_MENU)
    };
    alice.send(again).await;
    let next = alice
        .receive_next::<S_BATTLE_FIELD_POINT_STORE_SELL_LIST>()
        .await;
    assert_ne!(next.ContractId, contract.Id);
    assert_eq!(next.Points, 1_000);
    alice
        .send(C_CANCEL_CONTRACT {
            Type: CREDIT_SHOP,
            Id: next.ContractId,
        })
        .await;
    let ended = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((ended.Type, ended.Id), (CREDIT_SHOP, next.ContractId));

    drop(alice);
    world.server.await.unwrap();
}

#[tokio::test]
async fn a_point_shop_stays_where_it_was_opened() {
    let world = World::new(1_000).await;
    let (mut alice, merchant) = world.alice().await;
    let (contract, _) = open(&mut alice, merchant).await;
    // Bought from the edge of its range, the next contract is still there and not here.
    let edge = DOOR[0] - 190.0;
    alice.send(walk(edge)).await;
    alice.send(add(contract, NIVEOTS, 1)).await;
    alice.send(commit(contract)).await;
    alice.receive_next::<S_ACCEPT_CONTRACT>().await;
    alice.send(ask_again(MENU)).await;
    let next = alice
        .receive_next::<S_POINT_STORE_SELL_LIST>()
        .await
        .ContractId;
    alice.send(add(next, NIVEOTS, 1)).await;
    alice.receive_next::<S_POINT_STORE_BASKET>().await;
    alice.send(walk(edge - 20.0)).await;
    let ended = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((ended.Type, ended.Id), (POINT_SHOP, next));
    alice.send(commit(next)).await;
    alice.send(ask_again(MENU)).await;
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
