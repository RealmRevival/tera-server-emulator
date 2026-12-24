// SPDX-License-Identifier: AGPL-3.0-only
//! Options and enchant effects an item draws when it is made: what the client is told and what
//! they do.
use super::*;
use tera_database::Container;

/// Draws two options and an effect at +3, and has a fixed one at +6.
const SWORD: u32 = 299301;
/// Draws one option.
const RING: u32 = 299303;
/// Swords and rings are unidentified, but monsters drop identified swords.
const UNIDENTIFIED: &str = r#","unidentified":{"299301":1,"299303":1},"identified_drops":[299301]"#;
/// Power 10 or 20; 1,000 or 2,000 HP; endurance 5 or 6 at +3; power 100 at +6.
const PASSIVITIES: &str = r#"[{"Id":1,"Type":3,"Method":2,"Value":10.0,"Condition":0},
    {"Id":2,"Type":3,"Method":2,"Value":20.0,"Condition":0},
    {"Id":3,"Type":1,"Method":2,"Value":1000.0,"Condition":0},
    {"Id":4,"Type":1,"Method":2,"Value":2000.0,"Condition":0},
    {"Id":5,"Type":4,"Method":2,"Value":5.0,"Condition":0},
    {"Id":6,"Type":4,"Method":2,"Value":6.0,"Condition":0},
    {"Id":7,"Type":3,"Method":2,"Value":100.0,"Condition":0}]"#;

/// A new database and a server on it; `extra` goes to the end of the item metadata.
async fn world(
    temp: &tempfile::TempDir,
    connections: usize,
    extra: &str,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let gameplay = r#"{"Storefronts":[{"Name":"Smith","ZoneId":5,
        "Position":[16260.0,1253.0,-4410.0],"Radius":250.0,
        "Offers":[{"ItemId":299301,"BuyPrice":10}]}]}"#;
    let (address, server) = host(temp, db.clone(), connections, extra, gameplay).await;
    (db, address, server)
}

async fn host(
    temp: &tempfile::TempDir,
    db: Database,
    connections: usize,
    extra: &str,
    gameplay: &str,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let metadata = format!(
        r#"{{"equipment":{{"299301":50,"299302":50,"299303":50}},"cooldowns":{{}},
            "categories":{{"299301":"dual","299302":"dual","299303":"ring"}},
            "max_stacks":{{"6550":10,"702":10}},
            "option_pools":{{"299301":[1,2],"299302":[1,2,3],"299303":[1]}},
            "enchant_profiles":{{"299301":1}},"enchant_rows":{{"299301":10100}},
            "enchant_limits":{{"10100":12}}{extra}}}"#
    );
    for (name, text) in [
        ("item_metadata.json", metadata.as_str()),
        (
            "option_changes.json",
            r#"{"MaterialsPerLine":1,"Materials":[6550],"Tokens":[
                {"Item":700,"Kind":"All","Amount":1,"Groups":[{"Items":[299301],
                    "Results":[[299302,1.0]]}]},
                {"Item":701,"Kind":"Unlocked","Amount":1,"BoundOnly":true,"Lock":[702,3],
                    "Groups":[{"Items":[299302]}]}]}"#,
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
        ("gameplay.json", gameplay),
        (
            "npc_skills.json",
            r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[{"SkillId":1106,
                "DurationMs":300,"AttackRange":250.0}]}]"#,
        ),
    ] {
        put(temp, name, text);
    }
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    host_test_world(db, Arc::new(catalog), None, connections).await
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
        assert_eq!(i32_at(list, set + 8), index as i32);
    }
    // The working set and the number of opened ones.
    assert_eq!((i32_at(list, item + 62), i32_at(list, item + 66)), (0, 0));
    if let [first, second] = sets[..] {
        let lines = field_u16(list, first + 4).unwrap();
        let lines_at = usize::from(field_u16(list, first + 6).unwrap());
        assert_eq!(lines_at, first + 28);
        assert!(second >= lines_at + 8 * usize::from(lines));
    }
    let lines = |&set: &usize| {
        let lines = entries(list, set + 4).into_iter();
        lines.map(|line| i32_at(list, line + 4)).collect()
    };
    sets.iter().map(lines).collect()
}

/// Buys two swords; they land in the first slots of the bag.
async fn buy_two(alice: &mut TestClient) {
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
}

/// Opens the bag; the bytes of the item list.
async fn opened_bag(alice: &mut TestClient) -> Vec<u8> {
    alice.send(C_SHOW_ITEMLIST::default()).await;
    loop {
        let packet = raw(alice, opcode::S_ITEMLIST).await;
        if S_ITEMLIST::decode(&packet).unwrap().Open {
            return packet;
        }
    }
}

/// The bytes of the next frame with this opcode.
async fn raw(client: &mut TestClient, opcode: u16) -> Vec<u8> {
    loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).unwrap() == opcode {
            return packet;
        }
    }
}

async fn says(client: &mut TestClient, name: &str) {
    let message = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    let expected = tera_protocol::sysmsg::format(name, &[]);
    // Some carry the name of the item behind the message.
    assert!(message.starts_with(&expected), "{name}: {message}");
}

fn choose(item: i64) -> C_REQUEST_CONTRACT {
    C_REQUEST_CONTRACT {
        Type: 52,
        Data: item.to_le_bytes().to_vec(),
        ..Default::default()
    }
}

/// The choice as the client writes it: stamp, number and offset of the lines, the set, then for
/// each line its own offset, that of the next, its number and the passivity.
fn picked(set: i32, passivities: &[i32]) -> Vec<u8> {
    let mut body = vec![7, 0, 0, 0, 0x11, 0x22, 0x33, 0x44];
    body.extend(
        [passivities.len() as u16, 20]
            .map(u16::to_le_bytes)
            .concat(),
    );
    body.extend(set.to_le_bytes());
    for (index, passivity) in passivities.iter().enumerate() {
        let at = 20 + 12 * index as u16;
        let last = index + 1 == passivities.len();
        body.extend(
            [at, if last { 0 } else { at + 12 }]
                .map(u16::to_le_bytes)
                .concat(),
        );
        body.extend([index as i32, *passivity].map(i32::to_le_bytes).concat());
    }
    frame(opcode::C_CHANGE_ITEM_PASSIVE_LIST, &body).unwrap()
}

/// Opens the window for `item`; returns its contract.
async fn window(client: &mut TestClient, item: i64) -> i32 {
    client.send(choose(item)).await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
    assert_eq!((contract.Type, contract.Data.len()), (52, 8));
    contract.Id
}

async fn closed(client: &mut TestClient, contract: i32) {
    let closed = client.receive_next::<S_CANCEL_CONTRACT>().await;
    assert_eq!((closed.Type, closed.Id), (52, contract));
}

#[tokio::test]
async fn an_unidentified_sword_is_worn_after_its_first_free_choice() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 1, UNIDENTIFIED).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let bare = alice.stats.clone();
    buy_two(&mut alice).await;
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    let (sword, other) = (bag[0].db_id, bag[1].db_id);
    let state = |id| db.lock().item(1, id).unwrap().unwrap().state;
    assert!(state(sword).options.iter().all(Vec::is_empty));
    assert_eq!(state(sword).traits.unidentified, 1);
    // No sets, and the grade where the client reads it.
    let list = opened_bag(&mut alice).await;
    assert!(sets(&list).is_empty());
    assert_eq!(i32_at(&list, entries(&list, 4)[0] + 99), 1);

    // Nobody wears or enchants it.
    alice.send(wear(SWORD, sword)).await;
    says(&mut alice, "SMT_CANT_EQUIP_UNIDENTIFIED_ITEM").await;
    alice
        .send(C_REQUEST_CONTRACT {
            Type: 88,
            ..Default::default()
        })
        .await;
    let enchanting = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    alice
        .send(C_REGISTER_ENCHANT_ITEM {
            ContractId: enchanting,
            DbId: sword as u64,
            ItemId: SWORD as i32,
        })
        .await;
    says(&mut alice, "SMT_CANT_ENCHANT_UNIDENTIFY_ITEM").await;
    alice
        .send(C_CANCEL_CONTRACT {
            Type: 88,
            Id: enchanting,
        })
        .await;
    alice.receive_next::<S_CANCEL_CONTRACT>().await;

    // A choice without a window is ignored, and a forged one closes the window.
    alice.write(picked(0, &[1, 3, 5])).await;
    let contract = window(&mut alice, sword).await;
    alice.write(picked(0, &[1, 5, 5])).await;
    says(&mut alice, "SMT_OPTIONRESET_FAIL").await;
    closed(&mut alice, contract).await;
    assert_eq!(state(sword).traits.unidentified, 1);

    // The first choice costs nothing and closes the window, so the one sent right behind it is
    // ignored.
    let contract = window(&mut alice, sword).await;
    alice.write(picked(0, &[2, 3, 6])).await;
    alice.write(picked(0, &[1, 4, 5])).await;
    let list = raw(&mut alice, opcode::S_ITEMLIST).await;
    let answer = raw(&mut alice, opcode::S_CHANGE_ITEM_PASSIVE_LIST).await;
    closed(&mut alice, contract).await;
    assert_eq!(sets(&list)[0], [2, 3, 6, 7]);
    assert_eq!(i32_at(&list, entries(&list, 4)[0] + 99), 0);
    let lines: Vec<_> = entries(&answer, 4)
        .into_iter()
        .map(|line| (i32_at(&answer, line + 4), i32_at(&answer, line + 8)))
        .collect();
    assert_eq!((answer[8], lines), (1, vec![(0, 2), (1, 3), (2, 6)]));
    let chosen = state(sword);
    assert_eq!(chosen.options[0], [2, 3, 6, 7]);
    assert_eq!(chosen.traits.unidentified, 0);
    // The second set is drawn, for when it is opened.
    assert_eq!(chosen.options[1].len(), 4);
    assert_eq!(state(other).traits.unidentified, 1, "the other one stays");

    alice.send(wear(SWORD, sword)).await;
    let worn = alice.receive_next::<S_PLAYER_STAT_UPDATE>().await;
    let power = worn.Power + worn.PowerBonus - bare.Power - bare.PowerBonus;
    assert_eq!((power, worn.MaxHp - bare.MaxHp), (20, 1000));
    drop(alice);
    server.await.unwrap();
}

fn wear(item: u32, id: i64) -> C_USE_ITEM {
    C_USE_ITEM {
        ItemId: item,
        DbId: id as u64,
        ..Default::default()
    }
}

fn state(db: &Database, owner: i32, id: i64) -> tera_database::ItemState {
    db.lock().item(owner, id).unwrap().unwrap().state
}

/// Gives a character one new item of each of these kinds; returns the instances.
fn give(db: &Database, owner: i32, items: &[u32]) -> Vec<i64> {
    let mut store = db.lock();
    let known: Vec<_> = store.items(owner, Container::Inventory).unwrap();
    for &item in items {
        store.grant_loot(owner, item, 1, 0).unwrap().unwrap();
    }
    let bag = store.items(owner, Container::Inventory).unwrap();
    let new = |id: &i64| known.iter().all(|item| item.db_id != *id);
    bag.iter().map(|item| item.db_id).filter(new).collect()
}

#[tokio::test]
async fn a_server_whose_data_identifies_gear_identifies_what_is_stored() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 1, UNIDENTIFIED).await;
    let items = give(&db, 1, &[SWORD, RING]);
    let [sword, ring] = items[..] else { panic!() };
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.send(wear(SWORD, sword)).await;
    says(&mut alice, "SMT_CANT_EQUIP_UNIDENTIFIED_ITEM").await;
    drop(alice);
    server.await.unwrap();
    // Nothing changes as long as the data stays the same.
    let only_rings = r#","unidentified":{"299303":1}"#;
    for (extra, grades) in [(UNIDENTIFIED, (1, 1)), (only_rings, (0, 1))] {
        let (address, server) = host(&temp, db.clone(), 1, extra, "{}").await;
        let found = [sword, ring].map(|id| state(&db, 1, id).traits.unidentified);
        assert_eq!((found[0], found[1]), grades, "{extra}");
        let mut alice = TestClient::connect(address, "first", 1).await;
        alice.send(wear(SWORD, sword)).await;
        if grades.0 == 0 {
            assert_eq!(
                alice.receive_next::<S_EQUIP_ITEM>().await.ItemDbId,
                sword as u64
            );
            let [first, second] = state(&db, 1, sword).options;
            assert!(
                first.len() == 4 && second.len() == 4,
                "{first:?} {second:?}"
            );
        } else {
            says(&mut alice, "SMT_CANT_EQUIP_UNIDENTIFIED_ITEM").await;
        }
        drop(alice);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_gm_identifies_the_gear_of_a_character() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 1, UNIDENTIFIED).await;
    let own = give(&db, 1, &[SWORD, SWORD, 6550, 6550, 6550]);
    let other = give(&db, 2, &[SWORD, RING]);
    let grade = |owner, id| state(&db, owner, id).traits.unidentified;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // The window promised a free choice, which ends with the command.
    let contract = window(&mut alice, own[0]).await;
    let (seen, told) = super::gm::run(&mut alice, "/@identify_items").await;
    assert!(told.contains("Identified 2 item(s)"), "{told}");
    assert!(seen.contains(&opcode::S_ITEMLIST));
    assert_eq!((grade(1, own[0]), grade(2, other[0])), (0, 1));
    let drawn = state(&db, 1, own[0]).options;
    assert_eq!((drawn[0].len(), drawn[1].len()), (4, 4));
    alice.write(picked(0, &[2, 4, 6])).await;
    says(&mut alice, "SMT_OPTIONRESET_FAIL").await;
    closed(&mut alice, contract).await;
    assert_eq!(state(&db, 1, own[0]).options, drawn);
    assert_eq!(db.lock().amount_in_bag(1, 6550).unwrap(), 3);
    alice.send(wear(SWORD, own[0])).await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    // Somebody who is not online, in any spelling, and nobody.
    let (_, told) = super::gm::run(&mut alice, "/@identify_items boris").await;
    assert!(told.contains("Identified 2 item(s)"), "{told}");
    assert_eq!((grade(2, other[0]), grade(2, other[1])), (0, 0));
    let (_, told) = super::gm::run(&mut alice, "/@identify_items Nobody").await;
    assert!(told.contains("No character"), "{told}");
    let (_, told) = super::gm::run(&mut alice, "/@identify_items").await;
    assert!(told.contains("Identified 0"), "{told}");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn drops_are_made_as_drops_and_the_messages_name_their_grade() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 1, UNIDENTIFIED).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut taken = async |item: u32| {
        super::gm::run(&mut alice, &format!("/@dropitem {item} 1")).await;
        let line = C_CHAT {
            Message: "/@lootitem 500".into(),
            Channel: 0,
        };
        alice.send(line).await;
        loop {
            let popup = alice.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
            if popup.Item == item as i32 {
                break popup.UnidentifiedGrade;
            }
        }
    };
    assert_eq!((taken(SWORD).await, taken(RING).await), (0, 1));
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    let made: Vec<_> = bag
        .iter()
        .map(|item| (item.template, item.state.traits.unidentified))
        .collect();
    assert_eq!(made, [(SWORD, 0), (RING, 1)]);
    // The same sword from anywhere else is not identified.
    assert_eq!(
        state(&db, 1, give(&db, 1, &[SWORD])[0]).traits.unidentified,
        1
    );
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn an_item_is_in_the_window_or_in_a_trade_or_a_mail() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 2, UNIDENTIFIED).await;
    let swords = give(&db, 1, &[SWORD, SWORD, RING]);
    let [first, second, ring] = swords[..] else {
        panic!()
    };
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
    boris.send(C_ACCEPT_CONTRACT { Type: 3, Id: trade }).await;
    alice.receive_next::<S_TRADE_BOX>().await;
    let offer = |slot| C_ADD_TRADE_BAG {
        Contract: trade,
        Slot: slot,
        Amount: 1,
        ..Default::default()
    };
    // Offered: no window. The box tells the grade, at 22 of its record of 30 bytes.
    alice.send(offer(1)).await;
    let shown = alice.receive_next::<S_TRADE_BOX>().await;
    assert_eq!(i32_at(&shown.RequesterItems, 22), 1);
    alice.send(choose(second)).await;
    says(&mut alice, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    // In the window: no offer and no attachment.
    let contract = window(&mut alice, first).await;
    alice.send(offer(0)).await;
    says(&mut alice, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    let mailbox = super::mail::start_parcel(&mut alice).await;
    let attach = |id: i64, item| super::mail::attach(mailbox, id as u64, item, 1);
    alice.send(attach(first, SWORD)).await;
    says(&mut alice, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    let answer = alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await;
    assert!(!answer.Success);
    alice.send(attach(ring, RING)).await;
    let answer = alice.receive_next::<S_SET_SEND_PARCEL_ITEM>().await;
    assert_eq!((answer.Success, answer.UnidentifiedGrade), (true, 1));
    // Attached: no window, and the refusal leaves the first one open.
    alice.send(choose(ring)).await;
    says(&mut alice, "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT").await;
    alice.send(choose(0)).await;
    says(&mut alice, "SMT_CANNOT_CONTINUE_CONTRACT").await;
    alice.write(picked(0, &[2, 3, 6])).await;
    alice.receive_next::<S_CHANGE_ITEM_PASSIVE_LIST>().await;
    closed(&mut alice, contract).await;
    assert_eq!(state(&db, 1, first).options[0], [2, 3, 6, 7]);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_new_window_closes_the_older_one_and_death_closes_it() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 1, UNIDENTIFIED).await;
    let swords = give(&db, 1, &[SWORD, SWORD]);
    let mut alice = TestClient::connect(address, "first", 1).await;
    let older = window(&mut alice, swords[0]).await;
    // Refused in between, which leaves the first window open.
    alice.send(reroll(swords[1], 700)).await;
    says(&mut alice, "SMT_ITEM_RESET_CANT").await;
    alice.send(choose(swords[1])).await;
    closed(&mut alice, older).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    let line = C_CHAT {
        Message: "/@killme".into(),
        Channel: 0,
    };
    alice.send(line).await;
    closed(&mut alice, contract).await;
    alice.write(picked(0, &[2, 3, 6])).await;
    alice.send(choose(swords[1])).await;
    says(&mut alice, "SMT_CANNOT_CONTINUE_CONTRACT").await;
    for &sword in &swords {
        assert_eq!(state(&db, 1, sword).traits.unidentified, 1);
    }
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn nothing_is_chosen_during_a_fight() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let wolf = r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":5,
        "MaxHp":5000,"Behavior":{"Aggressive":true,"AggroRadius":300.0,"AlertRadius":350.0,
        "AttackRange":250.0,"AttackDamage":1,"AttackCooldownMs":300},
        "Spawns":[{"ZoneId":5,"X":17000.0,"Y":1253.0,"Z":-4410.0}]}]}"#;
    let (address, server) = host(&temp, db.clone(), 1, UNIDENTIFIED, wolf).await;
    let sword = give(&db, 1, &[SWORD])[0];
    let mut alice = TestClient::connect(address, "first", 1).await;
    let contract = window(&mut alice, sword).await;
    move_to(&mut alice, 16980.0).await;
    alice.receive_next::<S_EACH_SKILL_RESULT>().await;
    alice.write(picked(0, &[2, 3, 6])).await;
    says(&mut alice, "SMT_OPTIONRESET_CANT_BECAUSE_COMBAT").await;
    closed(&mut alice, contract).await;
    for request in [choose(sword), reroll(sword, 700)] {
        alice.send(request).await;
        says(&mut alice, "SMT_OPTIONRESET_CANT_BECAUSE_COMBAT").await;
    }
    assert_eq!(state(&db, 1, sword).traits.unidentified, 1);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn later_choices_cost_a_material_per_changed_line_and_only_from_the_bag() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 1, "").await;
    let sword = {
        let mut store = db.lock();
        store.grant_loot(1, SWORD, 1, 0).unwrap().unwrap();
        store.grant_loot(1, 6550, 2, 0).unwrap().unwrap();
        store.grant_loot(2, SWORD, 1, 0).unwrap().unwrap();
        let id = store.items(1, Container::Inventory).unwrap()[0].db_id;
        let mut state = store.item(1, id).unwrap().unwrap().state;
        state.options = [vec![1, 3, 5, 7], vec![2, 4, 6, 7]];
        assert!(store.set_item_state(1, id, &state).unwrap());
        id
    };
    let (foreign, material) = {
        let store = db.lock();
        let bag = store.items(1, Container::Inventory).unwrap();
        let foreign = store.items(2, Container::Inventory).unwrap()[0].db_id;
        (foreign, bag[1].db_id)
    };
    let lines = || db.lock().item(1, sword).unwrap().unwrap().state.options;
    let held = || db.lock().amount_in_bag(1, 6550).unwrap();
    let before = lines();
    let mut alice = TestClient::connect(address, "first", 1).await;

    // The sword of somebody else, one that does not exist, and an item without options.
    for item in [foreign, 0, -1, i64::MAX] {
        alice.send(choose(item)).await;
        says(&mut alice, "SMT_CANNOT_CONTINUE_CONTRACT").await;
    }
    db.lock()
        .remove_bag_amount(
            1,
            tera_database::ItemSlot {
                container: tera_database::Container::Inventory,
                slot: 1,
            },
            1,
        )
        .unwrap()
        .then_some(())
        .unwrap();
    alice.send(choose(material)).await;
    says(&mut alice, "SMT_OPTIONRESET_CANT").await;

    // One material is left, and two lines need two.
    let contract = window(&mut alice, sword).await;
    alice.write(picked(0, &[2, 4, 5])).await;
    says(&mut alice, "SMT_OPTIONRESET_FAIL_BECAUSE_MATERIAL").await;
    closed(&mut alice, contract).await;
    assert_eq!((lines(), held()), (before.clone(), 1));
    // A second set that was never opened.
    let contract = window(&mut alice, sword).await;
    alice.write(picked(1, &[1, 4, 6])).await;
    says(&mut alice, "SMT_OPTIONRESET_FAIL").await;
    closed(&mut alice, contract).await;

    // The sword is put on while the window is open.
    let contract = window(&mut alice, sword).await;
    alice
        .send(C_USE_ITEM {
            ItemId: SWORD,
            DbId: sword as u64,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    alice.write(picked(0, &[2, 3, 5])).await;
    says(&mut alice, "SMT_OPTIONRESET_FAIL").await;
    closed(&mut alice, contract).await;
    alice.send(choose(sword)).await;
    says(&mut alice, "SMT_CANNOT_CONTINUE_CONTRACT").await;
    assert_eq!((lines(), held()), (before.clone(), 1));
    alice
        .send(C_UNEQUIP_ITEM {
            GameId: player_game_id(1),
            ProfileSlot: 1,
            InvenSlot: 5,
            ItemId: SWORD,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_UNEQUIP_ITEM>().await;

    // Closed by the player: nothing is chosen any more.
    let contract = window(&mut alice, sword).await;
    alice
        .send(C_CANCEL_CONTRACT {
            Type: 52,
            Id: contract,
        })
        .await;
    closed(&mut alice, contract).await;
    alice.write(picked(0, &[2, 3, 5])).await;

    let contract = window(&mut alice, sword).await;
    alice.write(picked(0, &[2, 3, 5])).await;
    let answer = alice.receive_next::<S_CHANGE_ITEM_PASSIVE_LIST>().await;
    assert!(answer.Success);
    closed(&mut alice, contract).await;
    assert_eq!(lines(), [vec![2, 3, 5, 7], before[1].clone()]);
    assert_eq!(held(), 0);
    drop(alice);
    server.await.unwrap();
}

fn reroll(item: i64, token: i32) -> C_REQUEST_CONTRACT {
    let mut data = item.to_le_bytes().to_vec();
    data.extend(token.to_le_bytes());
    C_REQUEST_CONTRACT {
        Type: 108,
        Data: data,
        ..Default::default()
    }
}

/// The use of a token as the client writes it, without a stamp: number and offset of the locks,
/// contract, item and token, then for each lock its own offset, that of the next and the line.
fn uses(contract: i32, item: i64, token: i32, locks: &[i32]) -> Vec<u8> {
    let first = if locks.is_empty() { 0 } else { 24 };
    let mut body = [locks.len() as u16, first].map(u16::to_le_bytes).concat();
    body.extend(contract.to_le_bytes());
    body.extend(item.to_le_bytes());
    body.extend(token.to_le_bytes());
    for (index, lock) in locks.iter().enumerate() {
        let at = 24 + 8 * index as u16;
        let last = index + 1 == locks.len();
        body.extend(
            [at, if last { 0 } else { at + 8 }]
                .map(u16::to_le_bytes)
                .concat(),
        );
        body.extend(lock.to_le_bytes());
    }
    frame(opcode::C_RANDOM_OPTION_CHANGE_USE_TOKEN, &body).unwrap()
}

#[tokio::test]
async fn tokens_draw_the_sword_and_its_options_and_pay_for_locks() {
    const NEXT: u32 = 299302;
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 1, "").await;
    let sword = {
        let mut store = db.lock();
        for (item, amount) in [(SWORD, 1), (701, 2), (702, 4)] {
            store.grant_loot(1, item, amount, 0).unwrap().unwrap();
        }
        let id = store.items(1, Container::Inventory).unwrap()[0].db_id;
        let mut state = store.item(1, id).unwrap().unwrap().state;
        state.options = [vec![1, 3, 5, 7], vec![2, 4, 6, 7]];
        assert!(store.set_item_state(1, id, &state).unwrap());
        id
    };
    let held = |item| db.lock().amount_in_bag(1, item).unwrap();
    let now = || db.lock().item(1, sword).unwrap().unwrap();
    let mut alice = TestClient::connect(address, "first", 1).await;
    let ended = async |client: &mut TestClient, contract: i32| {
        let closed = client.receive_next::<S_CANCEL_CONTRACT>().await;
        assert_eq!((closed.Type, closed.Id), (108, contract));
    };
    let begun = async |client: &mut TestClient, token: i32| {
        client.send(reroll(sword, token)).await;
        let contract = client.receive_next::<S_REQUEST_CONTRACT>().await;
        assert_eq!((contract.Type, contract.Data.len()), (108, 12));
        contract.Id
    };

    // Not in the bag, no token at all, and a token for other swords.
    alice.send(reroll(sword, 700)).await;
    says(&mut alice, "SMT_NOT_ENOUGH_MATERIAL").await;
    for token in [6550, 0, -1, 701] {
        alice.send(reroll(sword, token)).await;
        says(&mut alice, "SMT_ITEM_RESET_CANT").await;
    }

    // The first use changes the sword. The token does not know the new one, so the use sent right
    // behind it is refused.
    db.lock().grant_loot(1, 700, 2, 0).unwrap().unwrap();
    let contract = begun(&mut alice, 700).await;
    alice.write(uses(contract, sword, 700, &[])).await;
    alice.write(uses(contract, sword, 700, &[])).await;
    let list = raw(&mut alice, opcode::S_ITEMLIST).await;
    let answer = raw(&mut alice, opcode::S_RANDOM_OPTION_CHANGE_USE_TOKEN).await;
    let drawn = now();
    assert_eq!((drawn.template, held(700)), (NEXT, 1));
    let [first, second] = &drawn.state.options;
    for set in [first, second] {
        assert!([1, 2].contains(&set[0]) && [3, 4].contains(&set[1]));
        assert!([5, 6].contains(&set[2]) && set.len() == 3);
    }
    assert_eq!(sets(&list), [first.clone(), second.clone()]);
    // Success at 8, the new sword at 9 and the instance at 13, as the client reads them.
    assert_eq!((answer[8], i32_at(&answer, 9)), (1, NEXT as i32));
    assert_eq!(answer[13..21], sword.to_le_bytes());
    let lines: Vec<_> = entries(&answer, 4)
        .into_iter()
        .map(|line| i32_at(&answer, line + 4))
        .collect();
    assert_eq!(lines, *first);
    says(&mut alice, "SMT_ITEM_RESET_CANT").await;
    ended(&mut alice, contract).await;
    assert_eq!((held(700), now()), (1, drawn.clone()));

    // The next token wants a bound sword.
    alice.send(reroll(sword, 701)).await;
    says(&mut alice, "SMT_ITEM_RESET_BIND").await;
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute(
            "UPDATE inventory_items SET soulbound=1 WHERE db_id=?1",
            [sword],
        )
        .unwrap();
    // The same lock twice, and every option locked.
    for locks in [&[0, 0][..], &[0, 1, 2], &[3]] {
        let contract = begun(&mut alice, 701).await;
        alice.write(uses(contract, sword, 701, locks)).await;
        says(&mut alice, "SMT_ITEM_RESET_CANT").await;
        ended(&mut alice, contract).await;
    }
    assert_eq!((held(701), held(702)), (2, 4));

    // Another item, token or contract than the window has is ignored.
    let contract = begun(&mut alice, 701).await;
    alice.write(uses(contract, sword + 1, 701, &[])).await;
    alice.write(uses(contract, sword, 700, &[])).await;
    alice.write(uses(contract + 1, sword, 701, &[])).await;
    // One option locked: it stays, and costs three. The window stays open.
    alice.write(uses(contract, sword, 701, &[1])).await;
    let answer = alice
        .receive_next::<S_RANDOM_OPTION_CHANGE_USE_TOKEN>()
        .await;
    assert!(answer.Success);
    let after = now();
    assert_eq!(after.state.options[0][1], first[1]);
    assert_eq!(after.state.options[1], *second);
    assert_eq!((held(701), held(702)), (1, 1));
    // The next lock cannot be paid: the token is not taken either.
    alice.write(uses(contract, sword, 701, &[1])).await;
    says(&mut alice, "SMT_NOT_ENOUGH_MATERIAL").await;
    ended(&mut alice, contract).await;
    assert_eq!((held(701), held(702), now()), (1, 1, after.clone()));

    // Closed by the player, then worn while the window is open.
    let contract = begun(&mut alice, 701).await;
    let cancel = contract.to_le_bytes();
    alice
        .write(frame(opcode::C_RANDOM_OPTION_CHANGE_CANCEL, &cancel).unwrap())
        .await;
    ended(&mut alice, contract).await;
    alice.write(uses(contract, sword, 701, &[])).await;
    let contract = begun(&mut alice, 701).await;
    alice
        .send(C_USE_ITEM {
            ItemId: NEXT,
            DbId: sword as u64,
            ..Default::default()
        })
        .await;
    alice.receive_next::<S_EQUIP_ITEM>().await;
    alice.write(uses(contract, sword, 701, &[])).await;
    says(&mut alice, "SMT_ITEM_RESET_CANT").await;
    ended(&mut alice, contract).await;
    assert_eq!((held(701), now().state), (1, after.state));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn the_last_draw_is_taken_back_once() {
    const NEXT: u32 = 299302;
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 1, "").await;
    let old = [vec![1, 3, 5, 7], vec![2, 4, 6, 7]];
    let sword = {
        let mut store = db.lock();
        for (item, amount) in [(SWORD, 1), (700, 1), (701, 3)] {
            store.grant_loot(1, item, amount, 0).unwrap().unwrap();
        }
        let id = store.items(1, Container::Inventory).unwrap()[0].db_id;
        let mut state = store.item(1, id).unwrap().unwrap().state;
        state.options = old.clone();
        assert!(store.set_item_state(1, id, &state).unwrap());
        id
    };
    let now = || {
        let item = db.lock().item(1, sword).unwrap().unwrap();
        (item.template, item.state.options)
    };
    let mut alice = TestClient::connect(address, "first", 1).await;
    let ask = async |client: &mut TestClient, frame: Vec<u8>| {
        client.write(frame).await;
        client.frames_so_far().await
    };
    let back = |contract: i32| {
        C_RANDOM_OPTION_CHANGE_RESET {
            ContractId: contract,
        }
        .encode()
        .unwrap()
    };
    let shown = |frames: &[Vec<u8>]| -> Vec<Vec<u32>> {
        let offers = all::<S_RANDOM_OPTION_CHANGE_VIEW_REVERT_INFO>(frames).into_iter();
        let lines = offers.map(|offer| {
            assert!(offer.Possible && offer.DbId == sword as u64);
            offer.Options.iter().map(|line| line.Id).collect()
        });
        lines.collect()
    };
    let frames = ask(&mut alice, reroll(sword, 700).encode().unwrap()).await;
    let contract = all::<S_REQUEST_CONTRACT>(&frames)[0].Id;
    assert!(shown(&frames).is_empty(), "nothing to take back yet");
    let frames = ask(&mut alice, back(contract)).await;
    assert!(!all::<S_RANDOM_OPTION_CHANGE_RESET>(&frames)[0].Success);

    // The draw makes another sword of it, and the window shows the two options it had.
    let frames = ask(&mut alice, uses(contract, sword, 700, &[])).await;
    assert_eq!((now().0, shown(&frames)), (NEXT, vec![vec![1, 3]]));
    // A wrong contract does nothing, the right one brings the sword back, and that once.
    assert!(ask(&mut alice, back(contract + 1)).await.is_empty());
    let frames = ask(&mut alice, back(contract)).await;
    assert!(all::<S_RANDOM_OPTION_CHANGE_RESET>(&frames)[0].Success);
    assert_eq!(now(), (SWORD, old.clone()));
    assert_eq!(
        db.lock().amount_in_bag(1, 700).unwrap(),
        0,
        "the token stays spent"
    );
    let frames = ask(&mut alice, back(contract)).await;
    assert!(kit::says(&frames, "SMT_ITEM_RESET_CANT"));
    assert_eq!(now(), (SWORD, old));

    // The offer is still there after the window was closed.
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute(
            "UPDATE inventory_items SET soulbound=1,item_id=?2 WHERE db_id=?1",
            [sword, i64::from(NEXT)],
        )
        .unwrap();
    let before = now().1[0].clone();
    let frames = ask(&mut alice, reroll(sword, 701).encode().unwrap()).await;
    let contract = all::<S_REQUEST_CONTRACT>(&frames)[0].Id;
    ask(&mut alice, uses(contract, sword, 701, &[])).await;
    let close = frame(
        opcode::C_RANDOM_OPTION_CHANGE_CANCEL,
        &contract.to_le_bytes(),
    );
    ask(&mut alice, close.unwrap()).await;
    let frames = ask(&mut alice, reroll(sword, 701).encode().unwrap()).await;
    let lines: Vec<u32> = before.iter().take(3).map(|&id| id as u32).collect();
    assert_eq!(shown(&frames), [lines]);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_bought_sword_draws_once_shows_its_options_and_grants_them() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 4, "").await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let bare = alice.stats.clone();
    buy_two(&mut alice).await;
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!(bag.len(), 2, "each is an item of its own");
    let drawn = bag[0].state.options.clone();
    for set in &drawn {
        assert!([1, 2].contains(&set[0]) && [3, 4].contains(&set[1]));
        assert!([5, 6].contains(&set[2]) && set[3..] == [7]);
    }

    // The item list, byte for byte.
    let list = opened_bag(&mut alice).await;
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
