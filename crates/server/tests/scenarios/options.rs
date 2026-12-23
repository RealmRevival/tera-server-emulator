// SPDX-License-Identifier: AGPL-3.0-only
//! Options and enchant effects an item draws when it is made: what the client is told and what
//! they do.
use super::*;
use tera_database::Container;

/// Draws two options and an effect at +3, and has a fixed one at +6.
const SWORD: u32 = 299301;
/// Power 10 or 20; 1,000 or 2,000 HP; endurance 5 or 6 at +3; power 100 at +6.
const PASSIVITIES: &str = r#"[{"Id":1,"Type":3,"Method":2,"Value":10.0,"Condition":0},
    {"Id":2,"Type":3,"Method":2,"Value":20.0,"Condition":0},
    {"Id":3,"Type":1,"Method":2,"Value":1000.0,"Condition":0},
    {"Id":4,"Type":1,"Method":2,"Value":2000.0,"Condition":0},
    {"Id":5,"Type":4,"Method":2,"Value":5.0,"Condition":0},
    {"Id":6,"Type":4,"Method":2,"Value":6.0,"Condition":0},
    {"Id":7,"Type":3,"Method":2,"Value":100.0,"Condition":0}]"#;

async fn world(
    temp: &tempfile::TempDir,
    connections: usize,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    for (name, text) in [
        (
            "item_metadata.json",
            r#"{"equipment":{"299301":50},"cooldowns":{},"categories":{"299301":"dual"},"max_stacks":{"6550":10},
                "option_pools":{"299301":[1,2]},"enchant_profiles":{"299301":1},
                "enchant_rows":{"299301":10100},"enchant_limits":{"10100":12}}"#,
        ),
        (
            "enchant_profiles.json",
            r#"[{"Id":1,"Effects":[{"Step":3,"Pool":3},{"Step":6,"PassivityId":7}]}]"#,
        ),
        (
            "passivity_pools.json",
            r#"[{"Id":1,"Passivities":[1,2]},{"Id":2,"Passivities":[3,4]},
                {"Id":3,"Passivities":[5,6]}]"#,
        ),
        ("passivities.json", PASSIVITIES),
        (
            "gameplay.json",
            r#"{"Storefronts":[{"Name":"Smith","ZoneId":5,"Position":[16260.0,1253.0,-4410.0],
                "Radius":250.0,"Offers":[{"ItemId":299301,"BuyPrice":10}]}]}"#,
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, connections).await;
    (db, address, server)
}

fn number(bytes: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// The next entry of a list, 0 after the last: every entry begins with its own offset and that
/// of the next one.
fn entries(bytes: &[u8], count_at: usize) -> Vec<usize> {
    let count = field_u16(bytes, count_at).unwrap();
    let mut at = usize::from(field_u16(bytes, count_at + 2).unwrap());
    let mut found = Vec::new();
    while at != 0 {
        assert_eq!(usize::from(field_u16(bytes, at).unwrap()), at);
        found.push(at);
        at = usize::from(field_u16(bytes, at + 2).unwrap());
    }
    assert_eq!(found.len(), usize::from(count));
    found
}

/// Both sets of the first item of an item list, read at the offsets the client reads: the sets
/// at 8 of the item, 28 bytes each with their lines at 4 and their index at 8.
fn sets(list: &[u8]) -> Vec<Vec<i32>> {
    let item = entries(list, 4)[0];
    let sets = entries(list, item + 8);
    for (index, &set) in sets.iter().enumerate() {
        assert_eq!(number(list, set + 8), index as i32);
    }
    // The working set and the number of opened ones.
    assert_eq!((number(list, item + 62), number(list, item + 66)), (0, 0));
    if let [first, second] = sets[..] {
        let lines = field_u16(list, first + 4).unwrap();
        let lines_at = usize::from(field_u16(list, first + 6).unwrap());
        assert_eq!(lines_at, first + 28);
        assert!(second >= lines_at + 8 * usize::from(lines));
    }
    let lines = |&set: &usize| {
        let lines = entries(list, set + 4).into_iter();
        lines.map(|line| number(list, line + 4)).collect()
    };
    sets.iter().map(lines).collect()
}

#[tokio::test]
async fn a_bought_sword_draws_once_shows_its_options_and_grants_them() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 4).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let bare = alice.stats.clone();
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 9,
            ..Default::default()
        })
        .await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice.receive_next::<S_STORE_BASKET>().await;
    alice
        .send(C_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(1),
            ContractId: contract,
            ItemId: SWORD,
            Amount: 2,
        })
        .await;
    alice.receive_next::<S_STORE_BASKET>().await;
    alice
        .send(C_STORE_COMMIT {
            GameId: player_game_id(1),
            ContractId: contract,
        })
        .await;
    alice.receive_next::<S_STORE_BASKET>().await;
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!(bag.len(), 2, "each is an item of its own");
    let drawn = bag[0].state.options.clone();
    for set in &drawn {
        assert!([1, 2].contains(&set[0]) && [3, 4].contains(&set[1]));
        assert!([5, 6].contains(&set[2]) && set[3..] == [7]);
    }

    // The item list, byte for byte.
    alice
        .send(C_SHOW_ITEMLIST {
            ..Default::default()
        })
        .await;
    let list = loop {
        let packet = alice.read().await;
        if field_u16(&packet, 2).unwrap() == opcode::S_ITEMLIST
            && S_ITEMLIST::decode(&packet).unwrap().Open
        {
            break packet;
        }
    };
    assert_eq!(sets(&list), drawn);

    // Worn: the options work at once, the effects from their level on.
    alice
        .send(C_USE_ITEM {
            ItemId: SWORD,
            DbId: bag[0].db_id as u64,
            ..Default::default()
        })
        .await;
    let worn = alice.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    let gained = |stats: &S_PLAYER_STAT_UPDATE| {
        (
            stats.Power + stats.PowerBonus - bare.Power - bare.PowerBonus,
            stats.MaxHp - bare.MaxHp,
            stats.Endurance + stats.EnduranceBonus - bare.Endurance - bare.EnduranceBonus,
        )
    };
    let [power, health, endurance, _] = drawn[0][..] else {
        panic!("{drawn:?}")
    };
    let options = (power * 10, i64::from(health - 2) * 1000);
    assert_eq!(gained(&worn), (options.0, options.1, 0));
    alice
        .send(C_SHOW_ITEM_TOOLTIP_EX {
            Type: 20,
            DbId: bag[0].db_id as u64,
            ..Default::default()
        })
        .await;
    let shown = alice.receive_next::<S_SHOW_ITEM_TOOLTIP>().await;
    let ids = |set: &ItemPassivitySetEntry| -> Vec<i32> {
        set.Passivities.iter().map(|line| line.Id as i32).collect()
    };
    assert_eq!(
        shown.PassivitySets.iter().map(ids).collect::<Vec<_>>(),
        drawn
    );

    let mut boris = TestClient::connect(address, "second", 2).await;
    boris
        .send(C_REQUEST_USER_PAPERDOLL_INFO_WITH_GAMEID {
            GameId: player_game_id(1),
            Zoom: false,
        })
        .await;
    let seen = boris.receive_next::<S_USER_PAPERDOLL_INFO>().await;
    let seen: Vec<_> = seen.Items[0].PassivitySets.iter().map(ids).collect();
    assert_eq!(seen, drawn);
    drop(boris);

    // Every login finds the same lines, and more of them work after enchanting.
    for (enchant, more) in [(3, (0, endurance)), (6, (100, endurance))] {
        drop(alice);
        tokio::time::sleep(Duration::from_millis(300)).await;
        rusqlite::Connection::open(temp.path().join("test.db"))
            .unwrap()
            .execute(
                "UPDATE inventory_items SET enchant=?1 WHERE container=14",
                [enchant],
            )
            .unwrap();
        alice = TestClient::connect(address, "first", 1).await;
        assert_eq!(
            gained(&alice.stats),
            (options.0 + more.0, options.1, more.1),
            "+{enchant}"
        );
        let worn = db.lock().items(1, Container::Equipment).unwrap();
        assert_eq!(worn[0].state.options, drawn);
    }
    drop(alice);
    server.await.unwrap();
}
