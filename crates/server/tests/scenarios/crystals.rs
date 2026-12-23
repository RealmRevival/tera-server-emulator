// SPDX-License-Identifier: AGPL-3.0-only
//! Crystals: into and out of worn gear, their effects, binding (contract 32) and the loss when
//! their owner dies.
use super::*;
use tera_database::{Container, Item};
use tera_protocol::sysmsg;

const SWORD: u32 = 299101;
const OTHER_SWORD: u32 = 299102;
const ARMOUR: u32 = 299103;
const RING: u32 = 299104;
const LOW_SWORD: u32 = 299105;
/// Power 10 of kind 0, and power 100 of kind 50.
const POWER: u32 = 299110;
const FIRST_ONLY: u32 = 299111;
/// 1,000 HP.
const HEALTH: u32 = 299112;
/// 1,000 HP, always breaks.
const FRAGILE: u32 = 299113;
/// Binds to its gear.
const NIVEOT: u32 = 299114;
const LEVEL_60: u32 = 299115;
const LEVEL_70: u32 = 299116;
const NO_DATA: u32 = 299117;

const ITEMS: &str = r#"{"equipment":{},"cooldowns":{},
    "categories":{"299101":"dual","299102":"dual","299103":"bodyLeather","299104":"ring",
        "299105":"dual","299110":"customize_weapon","299111":"customize_weapon",
        "299112":"customize_armor","299113":"customize_accessory","299114":"customize_weapon",
        "299115":"customize_weapon","299116":"customize_weapon","299117":"customize_weapon"},
    "sockets":{"299101":4,"299102":4,"299103":2,"299104":1,"299105":4},
    "wearers":{"299101":[0,0,0,65],"299102":[0,0,0,65],"299105":[0,0,0,50],
        "299115":[0,0,0,60],"299116":[0,0,0,70]},
    "crystals":{"299110":{"Part":"Weapon","Passivities":[1]},
        "299111":{"Part":"Weapon","Passivities":[2]},
        "299112":{"Part":"Body","Passivities":[3]},
        "299113":{"Part":"Accessory","Passivities":[3],"DeathChance":1.0},
        "299114":{"Part":"Weapon","Passivities":[1],"Binds":true},
        "299115":{"Part":"Weapon","Passivities":[1]},
        "299116":{"Part":"Weapon","Passivities":[1]}}}"#;

const PASSIVITIES: &str = r#"[{"Id":1,"Type":3,"Method":2,"Value":10.0,"Condition":0},
    {"Id":2,"Type":3,"Method":2,"Value":100.0,"Condition":0,"Kind":50},
    {"Id":3,"Type":1,"Method":2,"Value":1000.0,"Condition":0}]"#;

/// A world with the characters at level 65 and the rows `items` (instance, owner, template,
/// container, slot, amount), whose catalog also holds `files`.
async fn world(
    temp: &tempfile::TempDir,
    items: &[(i64, i32, u32, u32, u32, u32)],
    files: &[(&str, &str)],
    connections: usize,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute_batch("UPDATE characters SET level=65").unwrap();
    for &(id, owner, item, container, slot, amount) in items {
        sql.execute(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount)
             VALUES (?1,?2,?3,?4,?5,?6)",
            rusqlite::params![id, owner, item, container, slot, amount],
        )
        .unwrap();
    }
    let base = [
        ("item_metadata.json", ITEMS),
        ("passivities.json", PASSIVITIES),
    ];
    for (name, text) in base.iter().chain(files) {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let rules = temp.path().join("gameplay.json");
    if rules.exists() {
        catalog.load_gameplay_rules(&rules).unwrap();
    }
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, connections).await;
    (db, address, server)
}

fn text(name: &str) -> String {
    sysmsg::format(name, &[])
}

fn named(name: &str, item: u32) -> String {
    sysmsg::format(name, &[("ItemName", &format!("@item:{item}"))])
}

/// The request that moves the item in bag slot `from` to the paperdoll slot `to`.
fn attach(from: u32, to: u32) -> C_MOVE_ITEM {
    C_MOVE_ITEM {
        GameId: player_game_id(1),
        FromSlot: from,
        ToContainer: 14,
        ToSlot: to,
        ..Default::default()
    }
}

fn detach(slot: u32, crystal: u32) -> C_UNEQUIP_ITEM {
    C_UNEQUIP_ITEM {
        GameId: player_game_id(1),
        ProfileSlot: slot,
        ItemId: crystal,
        ..Default::default()
    }
}

async fn message(client: &mut TestClient) -> String {
    client.receive_next::<S_SYSTEM_MESSAGE>().await.Message
}

async fn stats(client: &mut TestClient) -> S_PLAYER_STAT_UPDATE {
    client.receive_next().await
}

fn power(stats: &S_PLAYER_STAT_UPDATE) -> i32 {
    stats.Power + stats.PowerBonus
}

fn item(db: &Database, id: i64) -> Option<Item> {
    db.lock().item(1, id).unwrap()
}

/// Templates of the crystals in item `id`.
fn crystals(db: &Database, id: i64) -> Vec<u32> {
    let state = item(db, id).unwrap().state;
    state.crystals.iter().map(|crystal| crystal.item).collect()
}

async fn command(client: &mut TestClient, line: &str) {
    client
        .send(C_CHAT {
            Message: line.into(),
            ..Default::default()
        })
        .await;
}

#[tokio::test]
async fn the_level_command_fills_hp_with_what_a_crystal_gives() {
    let temp = tempfile::tempdir().unwrap();
    let items = [(104, 1, ARMOUR, 14, 3, 1), (105, 1, HEALTH, 0, 3, 1)];
    let (_, address, server) = world(&temp, &items, &[], 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(attach(3, 1)).await;
    assert_eq!(stats(&mut alice).await.MaxHp, alice.stats.MaxHp + 1_000);
    {
        let level = 20;
        command(&mut alice, &format!("/@level {level}")).await;
        // Its answer comes last.
        let (mut hp, mut max) = (0, 1);
        loop {
            let frame = alice.read().await;
            match field_u16(&frame, 2).unwrap() {
                opcode::S_CREATURE_CHANGE_HP => {
                    let change = S_CREATURE_CHANGE_HP::decode(&frame).unwrap();
                    (hp, max) = (change.CurHp, change.MaxHp);
                }
                opcode::S_CHAT => break,
                _ => {}
            }
        }
        assert_eq!(hp, max, "level {level}");
    }
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn crystals_fill_the_sockets_of_worn_gear_and_count_by_kind() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(
        &temp,
        &[
            (100, 1, SWORD, 14, 1, 1),
            (101, 1, POWER, 0, 0, 9),
            (102, 1, FIRST_ONLY, 0, 1, 2),
            (103, 1, OTHER_SWORD, 0, 2, 1),
            (104, 1, ARMOUR, 14, 3, 1),
            (105, 1, HEALTH, 0, 3, 1),
        ],
        &[],
        3,
    )
    .await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let bare = power(&alice.stats);

    // Onto the weapon, but it belongs into armour.
    alice.send(attach(3, 1)).await;
    let healthy = stats(&mut alice).await.MaxHp;
    assert_eq!(healthy, alice.stats.MaxHp + 1_000);
    assert_eq!(crystals(&db, 104), [HEALTH]);

    // Kind 0 adds up; of kind 50 only the first counts. The slot the request names is ignored.
    for (from, to, gained) in [(0, 0, 10), (0, 9, 20), (1, 1, 120), (1, 3, 120)] {
        alice.send(attach(from, to)).await;
        let bag = alice.receive_next::<S_ITEMLIST>().await;
        assert_eq!(bag.Container, 0);
        assert_eq!(power(&stats(&mut alice).await) - bare, gained);
    }
    assert_eq!(
        crystals(&db, 100),
        [POWER, POWER, FIRST_ONLY, FIRST_ONLY],
        "in the order they came"
    );
    alice.send(attach(0, 1)).await;
    assert_eq!(
        message(&mut alice).await,
        text("SMT_CUSTOMIZING_NOT_ENOUGH_CUSTOMIZING_SLOT")
    );
    assert_eq!(item(&db, 101).unwrap().amount, 7);
    assert!(item(&db, 102).is_none());

    // Another player sees them, and so do the tooltip and the list.
    boris
        .send(C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID {
            GameId: player_game_id(1),
            Zoom: false,
        })
        .await;
    let seen = boris.receive_next::<S_USER_PAPERDOLL_INFO>().await;
    let sword = &seen.Items[0];
    assert_eq!(
        [
            sword.Crystal1,
            sword.Crystal2,
            sword.Crystal3,
            sword.Crystal4,
            sword.Crystal5
        ],
        [POWER, POWER, FIRST_ONLY, FIRST_ONLY, 0].map(|id| id as i32)
    );
    alice
        .send(C_SHOW_ITEM_TOOLTIP_EX {
            Type: 20,
            DbId: 100,
            ..Default::default()
        })
        .await;
    let shown = alice.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    let ids = |list: &[ItemCrystalEntry]| list.iter().map(|one| one.Id).collect::<Vec<_>>();
    assert_eq!(ids(&shown.Crystals), [POWER, POWER, FIRST_ONLY, FIRST_ONLY]);

    // The first of two equal ones comes out, back onto its stack, and leaves socket 0 empty.
    alice.send(detach(1, POWER)).await;
    assert_eq!(power(&stats(&mut alice).await) - bare, 110);
    let left = item(&db, 100).unwrap().state.crystals;
    assert_eq!(
        left.iter().map(|one| one.socket).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(item(&db, 101).unwrap().amount, 8);
    // One of kind 50 leaves the other working.
    alice.send(detach(1, FIRST_ONLY)).await;
    assert_eq!(power(&stats(&mut alice).await) - bare, 110);
    alice.send(detach(1, HEALTH)).await;
    assert_eq!(
        message(&mut alice).await,
        text("SMT_CUSTOMIZING_NOT_EXIST_DETACH_ITEM")
    );

    // They stay in the sword when it comes off, and give nothing in the bag.
    alice.send(attach(2, 1)).await;
    assert_eq!(power(&stats(&mut alice).await), bare);
    assert_eq!(crystals(&db, 100), [POWER, FIRST_ONLY]);
    // The bank shows them too.
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 26,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_VIEW_WARE_EX>().await;
    alice
        .send(C_PUT_WARE_ITEM {
            FromSlot: 2,
            DbId: 100,
            ItemId: SWORD,
            Amount: 1,
            ToSlot: 0,
            ..Default::default()
        })
        .await;
    let bank = alice.receive_next::<S_VIEW_WARE_EX>().await;
    assert_eq!(ids(&bank.Items[0].Crystals), [POWER, FIRST_ONLY]);
    alice
        .send(C_GET_WARE_ITEM {
            DbId: 100,
            Amount: 1,
            ToSlot: 2,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_VIEW_WARE_EX>().await;
    alice.send(attach(2, 1)).await;
    assert_eq!(power(&stats(&mut alice).await) - bare, 110);

    drop(alice);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let alice = TestClient::connect(address, "first", 1).await;
    assert_eq!(power(&alice.stats) - bare, 110, "after a new login");
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn crystals_refuse_what_does_not_fit_and_forged_requests() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(
        &temp,
        &[
            (100, 1, LOW_SWORD, 14, 1, 1),
            (101, 1, LEVEL_60, 0, 0, 1),
            (102, 1, LEVEL_70, 0, 1, 1),
            (103, 1, NO_DATA, 0, 2, 1),
            (104, 1, HEALTH, 0, 3, 1),
            (105, 1, FRAGILE, 0, 4, 4),
            (106, 1, NIVEOT, 0, 5, 1),
            (107, 1, POWER, 0, 6, 2),
            (108, 1, RING, 14, 9, 1),
            (200, 2, SWORD, 14, 1, 1),
            (201, 2, POWER, 0, 7, 1),
        ],
        &[],
        1,
    )
    .await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    for (from, refusal) in [
        (0, text("SMT_CUSTOMIZING_NOT_THIS_ITEM")),
        (1, named("SMT_BATTLE_USE_ITEM_DISABLE_LEVEL", LEVEL_70)),
        (2, text("SMT_CUSTOMIZING_INVALID_CUSTOMIZING_ITEM")),
        (5, text("SMT_CANT_UNBIND_NOT_BOUND")),
    ] {
        alice.send(attach(from, 1)).await;
        assert_eq!(message(&mut alice).await, refusal, "from slot {from}");
    }
    // No armour is worn, slot 8 is empty, slot 7 holds nothing of Alice's, and these places do
    // not exist or belong to somebody else.
    for (from, to) in [(3, 3), (3, 1), (4, 8), (7, 1), (900, 1), (u32::MAX, 1)] {
        alice.send(attach(from, to)).await;
    }
    alice
        .send(C_MOVE_ITEM {
            GameId: player_game_id(2),
            ..attach(6, 1)
        })
        .await;
    alice
        .send(C_MOVE_ITEM {
            FromContainer: 100,
            ..attach(6, 1)
        })
        .await;
    // Crystals named where none is asked for take nothing off, nor does another gear's name.
    alice
        .send(C_UNEQUIP_ITEM {
            GameId: player_game_id(2),
            ..detach(1, POWER)
        })
        .await;
    alice.send(detach(1, SWORD)).await;
    alice.send(detach(1, 4)).await;
    ping(&mut alice).await;
    for (slot, item) in [(1, POWER), (14, POWER), (u32::MAX, POWER)] {
        alice.send(detach(slot, item)).await;
        assert_eq!(
            message(&mut alice).await,
            text("SMT_CUSTOMIZING_NOT_EXIST_DETACH_ITEM")
        );
    }
    // Without a named slot the ring with room is found; then there is none.
    alice.send(attach(4, 0)).await;
    stats(&mut alice).await;
    assert_eq!(crystals(&db, 108), [FRAGILE]);
    for to in [0, 9] {
        alice.send(attach(4, to)).await;
        assert_eq!(
            message(&mut alice).await,
            text("SMT_CUSTOMIZING_NOT_ENOUGH_CUSTOMIZING_SLOT")
        );
    }
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!(
        bag.iter().map(|item| item.amount).collect::<Vec<_>>(),
        [1, 1, 1, 1, 3, 1, 2]
    );
    assert!(crystals(&db, 100).is_empty());
    let boris = db.lock().items(2, Container::Inventory).unwrap();
    assert_eq!((boris[0].template, boris[0].amount), (POWER, 1));

    // Requests that do not wait for an answer: the last socket is filled once, and one crystal
    // comes out once.
    for _ in 0..3 {
        alice.send(detach(9, FRAGILE)).await;
    }
    stats(&mut alice).await;
    for _ in 0..2 {
        assert_eq!(
            message(&mut alice).await,
            text("SMT_CUSTOMIZING_NOT_EXIST_DETACH_ITEM")
        );
    }
    assert_eq!(item(&db, 105).unwrap().amount, 4);
    for _ in 0..3 {
        alice.send(attach(4, 9)).await;
    }
    stats(&mut alice).await;
    for _ in 0..2 {
        message(&mut alice).await;
    }
    assert_eq!(item(&db, 105).unwrap().amount, 3);

    // With a full bag the crystal stays where it is.
    {
        let sql = rusqlite::Connection::open(temp.path().join("test.db")).unwrap();
        sql.execute("DELETE FROM inventory_items WHERE db_id=105", [])
            .unwrap();
        for slot in (0..72).filter(|slot| ![0, 1, 2, 3, 5, 6].contains(slot)) {
            sql.execute(
                "INSERT INTO inventory_items(character_id,item_id,container,slot,amount)
                 VALUES (1,1,0,?1,1)",
                [slot],
            )
            .unwrap();
        }
    }
    alice.send(detach(9, FRAGILE)).await;
    assert_eq!(message(&mut alice).await, text("SMT_INVEN_FULL"));
    assert_eq!(crystals(&db, 108), [FRAGILE]);
    drop(alice);
    server.await.unwrap();
}

/// The data the client sends with contract 32 for the item `id`, with junk in the unset bytes.
fn binding(id: u64, slot: i32) -> C_REQUEST_CONTRACT {
    let mut data = id.to_le_bytes().to_vec();
    for field in [0, 0, slot, 0x5EED] {
        data.extend(i32::to_le_bytes(field));
    }
    C_REQUEST_CONTRACT {
        Type: 32,
        Data: data,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_crystal_that_binds_belongs_to_the_gear_it_went_into() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(
        &temp,
        &[
            (100, 1, SWORD, 14, 1, 1),
            (101, 1, OTHER_SWORD, 0, 0, 1),
            (102, 1, NIVEOT, 0, 1, 1),
            (103, 1, HEALTH, 0, 2, 1),
            (104, 1, NIVEOT, 0, 3, 1),
            (200, 2, NIVEOT, 0, 0, 1),
        ],
        &[],
        1,
    )
    .await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let bare = power(&alice.stats);
    // Another player's crystal, one that is not there, a sword, and data of a wrong length.
    for id in [200, 999, 101, u64::MAX] {
        alice.send(binding(id, 1)).await;
        alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    }
    let mut short = binding(102, 1);
    short.Data.pop();
    alice.send(short).await;
    alice.expect(opcode::S_REPLY_REQUEST_CONTRACT).await;
    ping(&mut alice).await;
    // No armour is worn.
    alice.send(binding(103, 3)).await;
    assert_eq!(
        message(&mut alice).await,
        text("SMT_SEAL_PROGRESS_CANCEL_MESSAGE")
    );

    // The answer repeats the data byte for byte. A cancelled contract does nothing.
    let request = binding(102, 1);
    alice.send(request.clone()).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!((contract.Type, &contract.Data), (32, &request.Data));
    alice
        .send(C_CANCEL_CONTRACT {
            Type: 32,
            Id: contract.Id,
        })
        .await;
    assert_eq!(
        alice.receive_next::<S_CANCEL_CONTRACT>().await.Id,
        contract.Id
    );
    alice
        .send(C_BIND_ITEM_EXECUTE {
            ContractId: contract.Id,
        })
        .await;
    ping(&mut alice).await;
    assert!(crystals(&db, 100).is_empty());

    alice.send(request).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    alice
        .send(C_BIND_ITEM_BEGIN_PROGRESS {
            ContractId: contract.Id,
        })
        .await;
    // Another contract's number, then the right one twice at once.
    for id in [contract.Id + 1, contract.Id, contract.Id] {
        alice.send(C_BIND_ITEM_EXECUTE { ContractId: id }).await;
    }
    assert_eq!(power(&stats(&mut alice).await) - bare, 10);
    let closed = alice.receive::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (32, contract.Id));
    ping(&mut alice).await;
    assert_eq!(crystals(&db, 100), [NIVEOT]);
    assert!(item(&db, 102).is_none());
    assert!(item(&db, 104).is_some(), "the other one stays loose");

    // It comes back bound to the sword's kind and goes in there again without a question, but
    // into nothing else.
    alice.send(detach(1, NIVEOT)).await;
    let bag = alice.receive_next::<S_ITEMLIST>().await;
    let bound = bag.Items.iter().find(|item| item.Slot == 1).unwrap();
    assert_eq!(
        (bound.Id as u32, bound.SoulboundStatus, bound.BoundToItem),
        (NIVEOT, 1, SWORD as i32)
    );
    stats(&mut alice).await;
    alice.send(attach(0, 1)).await;
    stats(&mut alice).await;
    alice.send(attach(1, 1)).await;
    assert_eq!(message(&mut alice).await, text("SMT_BOUND_ITEM"));
    alice.send(binding(bound.DbId, 1)).await;
    assert_eq!(message(&mut alice).await, text("SMT_BOUND_ITEM"));
    alice.send(attach(0, 1)).await;
    stats(&mut alice).await;
    alice.send(attach(1, 0)).await;
    assert_eq!(power(&stats(&mut alice).await) - bare, 10);
    assert_eq!(crystals(&db, 100), [NIVEOT]);

    // Another sword worn meanwhile, or none, is not what the player agreed to.
    alice.send(detach(1, NIVEOT)).await;
    stats(&mut alice).await;
    for change in [
        attach(0, 1).encode().unwrap(),
        detach(1, OTHER_SWORD).encode().unwrap(),
    ] {
        alice.send(binding(104, 1)).await;
        let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
        alice.write(change).await;
        stats(&mut alice).await;
        alice
            .send(C_BIND_ITEM_EXECUTE {
                ContractId: contract.Id,
            })
            .await;
        assert_eq!(
            message(&mut alice).await,
            text("SMT_CANNOT_CONTINUE_CONTRACT")
        );
        alice.expect(opcode::S_CANCEL_CONTRACT).await;
    }
    assert!(crystals(&db, 100).is_empty() && crystals(&db, 101).is_empty());
    let place = item(&db, 100).unwrap().position.slot;
    alice.send(attach(place, 1)).await;
    stats(&mut alice).await;
    let place = db
        .lock()
        .items(1, Container::Inventory)
        .unwrap()
        .into_iter()
        .find(|item| item.soulbound)
        .unwrap()
        .position
        .slot;
    alice.send(attach(place, 1)).await;
    stats(&mut alice).await;

    // Death closes an open contract.
    alice.send(binding(104, 1)).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    command(&mut alice, "/@killme").await;
    let closed = alice.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!(closed.Id, contract.Id);
    alice
        .send(C_BIND_ITEM_EXECUTE {
            ContractId: contract.Id,
        })
        .await;
    alice.send(detach(1, NIVEOT)).await;
    ping(&mut alice).await;
    assert_eq!(crystals(&db, 100), [NIVEOT]);
    drop(alice);
    server.await.unwrap();
}

/// Two rings with a crystal that always breaks, one with crystalbind in two stacks.
#[tokio::test]
async fn a_death_breaks_one_crystal_unless_crystalbind_or_a_fall() {
    const BIND: u32 = 4600;
    const GUARD: u32 = 4610;
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(
        &temp,
        &[
            (100, 1, RING, 14, 8, 1),
            (101, 1, RING, 14, 9, 1),
            (102, 1, FRAGILE, 0, 0, 2),
            (103, 1, SWORD, 14, 1, 1),
            (104, 1, POWER, 0, 1, 1),
        ],
        &[(
            "abnormalities.json",
            r#"[{"Id":4600,"DurationMs":3600000,"IsBuff":true,"KeptOnDeath":true,
                 "TooltipValues":[{"EffectType":237,"Value":1.0}]},
                {"Id":4610,"DurationMs":3600000,"IsBuff":true,"KeptOnDeath":true,
                 "TooltipValues":[{"EffectType":249,"Value":1.0}]}]"#,
        )],
        2,
    )
    .await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let bare = alice.stats.MaxHp;
    for (from, to) in [(0, 8), (0, 9), (1, 1)] {
        alice.send(attach(from, to)).await;
        stats(&mut alice).await;
    }
    let held = |db: &Database| {
        [100, 101]
            .map(|id| crystals(db, id).len())
            .iter()
            .sum::<usize>()
    };
    let bind = |id| format!("/@abnormality {id} 600000");

    // One that protects everything is not used up.
    command(&mut alice, &bind(GUARD)).await;
    alice.receive_next::<S_ABNORMALITY_BEGIN>().await;
    // Two stacks of the other: each death takes one, although the first would do.
    for _ in 0..2 {
        command(&mut alice, &bind(BIND)).await;
        ping_after_chat(&mut alice).await;
    }
    for (stacks, shown) in [
        (1, "SMT_SUBTRACTION_CRYSTAL_PROTECTION"),
        (0, "SMT_DISAPPEAR_CRYSTAL_PROTECTION"),
    ] {
        command(&mut alice, "/@killme").await;
        alice.receive_next::<S_SHOW_DEAD_UI>().await;
        assert_eq!(message(&mut alice).await, text(shown));
        if stacks > 0 {
            let left = alice.receive_next::<S_ABNORMALITY_REFRESH>().await;
            assert_eq!((left.Id, left.Stacks), (BIND, stacks));
        } else {
            assert_eq!(alice.receive_next::<S_ABNORMALITY_END>().await.Id, BIND);
        }
        revive(&mut alice).await;
        assert_eq!(held(&db), 2);
    }
    command(&mut alice, "/@killme").await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    no_message(&mut alice).await;
    revive(&mut alice).await;
    assert_eq!(held(&db), 2, "protected");
    command(&mut alice, "/@clearbuff").await;
    ping_after_chat(&mut alice).await;

    // A deadly fall costs none.
    let report = |z: f32, kind: i32| C_PLAYER_LOCATION {
        X: 16_260.0,
        Y: 1_253.0,
        Z: z,
        DestX: 16_260.0,
        DestY: 1_253.0,
        DestZ: z,
        MoveType: kind,
        ..Default::default()
    };
    alice.send(report(9_000.0, 2)).await;
    alice.send(report(300.0, 7)).await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    no_message(&mut alice).await;
    revive(&mut alice).await;
    assert_eq!(held(&db), 2, "after a fall");

    // Any other death breaks one, never the weapon's, and only once.
    for left in [1, 0] {
        command(&mut alice, "/@killme").await;
        alice.receive_next::<S_SHOW_DEAD_UI>().await;
        assert_eq!(
            message(&mut alice).await,
            named("SMT_CUSTOMIZING_ONDEAD_DESTROYED", FRAGILE)
        );
        assert_eq!(stats(&mut alice).await.MaxHp, bare + 1000 * left);
        no_message(&mut alice).await;
        assert_eq!(held(&db), left as usize);
        if left == 1 {
            // Nor does the next login, which finds the character alive.
            drop(alice);
            tokio::time::sleep(Duration::from_millis(300)).await;
            alice = TestClient::connect(address, "first", 1).await;
            no_message(&mut alice).await;
            assert_eq!(held(&db), 1);
        }
    }
    assert_eq!(crystals(&db, 103), [POWER]);
    assert!(item(&db, 102).is_none(), "nothing came back");
    drop(alice);
    server.await.unwrap();
}

/// Nothing sent until now tells the player anything.
async fn no_message(client: &mut TestClient) {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_RESPONSE_GAMESTAT_PONG => return,
            opcode::S_SYSTEM_MESSAGE => panic!("{:?}", S_SYSTEM_MESSAGE::decode(&packet)),
            _ => {}
        }
    }
}

/// Waits until the server has worked off what was sent.
async fn ping_after_chat(client: &mut TestClient) {
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    while field_u16(&client.read().await, 2).unwrap() != opcode::S_RESPONSE_GAMESTAT_PONG {}
}

async fn revive(client: &mut TestClient) {
    client.send(C_REVIVE_NOW::default()).await;
    assert!(client.receive_next::<S_CREATURE_LIFE>().await.Alive);
    // It goes on at the revive point of the section.
    client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    ping_after_chat(client).await;
}

#[tokio::test]
async fn crystals_stay_put_in_battle_and_a_monster_breaks_them() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(
        &temp,
        &[
            (100, 1, RING, 14, 8, 1),
            (101, 1, FRAGILE, 0, 0, 2),
            (102, 1, RING, 14, 9, 1),
        ],
        &[
            (
                "gameplay.json",
                r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":5,
                    "MaxHp":5000,"Behavior":{"Aggressive":true,"AggroRadius":300.0,
                    "AlertRadius":350.0,"AttackRange":250.0,"AttackDamage":2000,
                    "AttackCooldownMs":3000},
                    "Spawns":[{"ZoneId":5,"X":17000.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
            ),
            (
                "npc_skills.json",
                r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[{"SkillId":1106,
                    "DurationMs":300,"AttackRange":250.0}]}]"#,
            ),
        ],
        1,
    )
    .await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(attach(0, 8)).await;
    stats(&mut alice).await;
    move_to(&mut alice, 16980.0).await;
    alice.receive_next::<S_EACH_SKILL_RESULT>().await;
    alice.send(attach(0, 9)).await;
    assert_eq!(
        message(&mut alice).await,
        text("SMT_BATTLE_CANNOT_CUSTOMIZING_ITEM_USE")
    );
    alice.send(detach(8, FRAGILE)).await;
    assert_eq!(
        message(&mut alice).await,
        text("SMT_BATTLE_CANNOT_CUSTOMIZING_ITEM_CANCEL")
    );
    assert_eq!(crystals(&db, 100), [FRAGILE]);
    // The message about the crystal follows the death.
    loop {
        let life = alice.receive_next::<S_CREATURE_LIFE>().await;
        if life.GameId == player_game_id(1) {
            assert!(!life.Alive);
            break;
        }
    }
    assert_eq!(
        message(&mut alice).await,
        named("SMT_CUSTOMIZING_ONDEAD_DESTROYED", FRAGILE)
    );
    assert!(crystals(&db, 100).is_empty());
    drop(alice);
    server.await.unwrap();
}
