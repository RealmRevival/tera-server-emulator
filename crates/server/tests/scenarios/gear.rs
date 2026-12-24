// SPDX-License-Identifier: AGPL-3.0-only
//! Gear that becomes another piece, has a second set of options or takes lines from another one.
use super::*;
use tera_database::{Etching, Item, ItemState};

const CONVERT: i32 = 85;
const OPEN_SET: i32 = 86;
const SWITCH_SET: i32 = 87;
const MERGE: i32 = 96;

/// Always works and keeps the binding.
const AMPLIFIER: u32 = 88_827;
/// Works one time in twelve.
const HAMMER: u32 = 99_982;
/// Leaves the etching and the binding behind.
const RESIZER: u32 = 84_337;
const BELT: u32 = 10;
const BETTER_BELT: u32 = 11;
/// Swords of rank 16 with an option and a second set.
const SWORD: u32 = 600;
/// A sword that takes two lines, and one that gives its options.
const TAKER: u32 = 700;
const GIVER: u32 = 701;
/// Another kind of weapon that gives.
const LANCE: u32 = 702;
const SET_PRICE: i64 = 200000000;
const MERGE_PRICE: i64 = 25970000;

fn setup() -> Setup {
    let conversion = |token: u32, etching: bool| {
        format!(
            r#"{{"Token":{token},"KeepsOptions":false,"KeepsCrystals":true,"KeepsEnchant":true,
                "KeepsEtching":{etching},"Pairs":{{"{BELT}":{BETTER_BELT}}}}}"#
        )
    };
    let conversions = [
        conversion(RESIZER, false),
        conversion(AMPLIFIER, true),
        conversion(HAMMER, true),
    ];
    Setup::new()
        .file("conversions.json", format!("[{}]", conversions.join(",")))
        .file(
            "item_metadata.json",
            r#"{"equipment":{},"cooldowns":{},
                "categories":{"10":"belt","11":"belt","600":"dual","700":"dual","701":"dual","702":"lance"},
                "ranks":{"600":16,"700":21,"701":16,"702":16},
                "option_pools":{"600":[1],"701":[1,1],"702":[1]},
                "second_sets":[600],"merge_limits":{"700":2},"merge_materials":[701,702]}"#,
        )
        .file(
            "passivity_pools.json",
            r#"[{"Id":1,"Passivities":[21,22,23,24]}]"#,
        )
        .file(
            "passivities.json",
            r#"[{"Id":21,"Type":3,"Method":2,"Value":1,"Condition":0},
                {"Id":22,"Type":3,"Method":2,"Value":10,"Condition":0},
                {"Id":23,"Type":3,"Method":2,"Value":100,"Condition":0},
                {"Id":24,"Type":3,"Method":2,"Value":1000,"Condition":0}]"#,
        )
        .sql("UPDATE characters SET money=1000000000")
}

fn item(world: &World, id: i64) -> Option<Item> {
    world.db.lock().item(1, id).unwrap()
}

fn with_options(world: &World, id: i64, sets: [Vec<i32>; 2]) {
    let state = ItemState {
        options: sets,
        ..Default::default()
    };
    assert!(world.db.lock().set_item_state(1, id, &state).unwrap());
}

fn count(world: &World, item: u32) -> u32 {
    let held = bag(&world.db, 1).into_iter().filter(|held| held.0 == item);
    held.map(|held| held.1).sum()
}

async fn open(client: &mut TestClient, kind: i32, item: i64) -> Option<i32> {
    let request = C_REQUEST_CONTRACT {
        Type: kind,
        Data: if item > 0 {
            [item.to_le_bytes().to_vec(), vec![0; 16]].concat()
        } else {
            Vec::new()
        },
        ..Default::default()
    };
    let frames = ask(client, request).await;
    let contracts = all::<S_REQUEST_CONTRACT>(&frames);
    contracts.first().map(|contract| {
        assert_eq!(contract.Type, kind);
        contract.Id
    })
}

async fn convert(client: &mut TestClient, token: i64, item: i64) -> Vec<Vec<u8>> {
    let id = open(client, CONVERT, 0).await.unwrap();
    let request = C_REQUEST_EQUIPMENT_INHERITANCE {
        ContractId: id,
        TokenId: token as u64,
        DbId: item as u64,
    };
    let frames = ask(client, request.clone()).await;
    assert_eq!(all::<S_CANCEL_CONTRACT>(&frames)[0].Id, id);
    // The window is closed, so the same once more does nothing.
    assert!(ask(client, request).await.is_empty());
    frames
}

#[tokio::test]
async fn a_token_turns_gear_into_another_piece_with_everything_on_it() {
    let world = setup()
        .bag(
            1,
            &[
                (900, BELT, 0, 1),
                (901, AMPLIFIER, 1, 2),
                (902, RESIZER, 2, 1),
                (903, SWORD, 3, 1),
            ],
        )
        .sql("UPDATE inventory_items SET enchant=3,soulbound=1 WHERE db_id=900")
        .host(1)
        .await;
    let etched = ItemState {
        etching: Some(Etching {
            item: 5,
            ends_at: None,
        }),
        ..Default::default()
    };
    world.db.lock().set_item_state(1, 900, &etched).unwrap();
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    // Not for this sword; the token stays.
    let frames = convert(&mut alice, 901, 903).await;
    assert!(says(&frames, "SMT_INHERITANCE_CANNOT_CHANGE_ITEM_CANCEL"));
    assert_eq!(count(&world, AMPLIFIER), 2);
    let frames = convert(&mut alice, 901, 900).await;
    let result = &all::<S_RESULT_EQUIPMENT_INHERITANCE>(&frames)[0];
    assert_eq!((result.ItemId, result.DbId), (i64::from(BETTER_BELT), 900));
    let belt = item(&world, 900).unwrap();
    assert_eq!((belt.template, belt.enchant), (BETTER_BELT, 3));
    assert!(belt.soulbound && belt.state.etching == etched.etching);
    assert_eq!(count(&world, AMPLIFIER), 1);
    // The better belt is no belt for this token.
    let frames = convert(&mut alice, 901, 900).await;
    assert!(all::<S_RESULT_EQUIPMENT_INHERITANCE>(&frames).is_empty());
    // This one leaves etching and binding behind, whichever the client names first.
    let back = "UPDATE inventory_items SET item_id=10 WHERE db_id=900";
    world.sql.execute(back, []).unwrap();
    convert(&mut alice, 900, 902).await;
    let belt = item(&world, 900).unwrap();
    assert_eq!((belt.template, belt.enchant), (BETTER_BELT, 3));
    assert!(!belt.soulbound && belt.state.etching.is_none());
    assert_eq!(count(&world, RESIZER), 0);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_conversion_that_fails_costs_the_token_alone() {
    let world = setup()
        .bag(1, &[(900, BELT, 0, 1), (901, HAMMER, 1, 200)])
        .host(1)
        .await;
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    let before = item(&world, 900);
    for used in 1..=200 {
        let frames = convert(&mut alice, 901, 900).await;
        assert_eq!(count(&world, HAMMER), 200 - used);
        if !all::<S_RESULT_EQUIPMENT_INHERITANCE>(&frames).is_empty() {
            assert_eq!(item(&world, 900).unwrap().template, BETTER_BELT);
            break;
        }
        assert!(says(&frames, "SMT_EQUIP_INHERITANCE_FAIL"));
        assert_eq!(item(&world, 900), before);
        assert!(
            used < 200,
            "one of 200 works but one time in seventeen million"
        );
    }
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_second_set_is_bought_once_and_only_one_works() {
    let world = setup()
        .items(&[(900, 1, SWORD, 14, 1, 1), (901, 1, BELT, 0, 0, 1)])
        .host(1)
        .await;
    with_options(&world, 900, [vec![21], vec![22]]);
    let mut alice = world.alice().await;
    assert_eq!(alice.stats.PowerBonus, 1);
    alice.frames_so_far().await;
    let price = C_REQUEST_OPEN_DUAL_OPTION_MATERIAL_INFO {
        ItemId: SWORD as i32,
    };
    let frames = ask(&mut alice, price).await;
    assert_eq!(
        all::<S_OPEN_DUAL_OPTION_MATERIAL_INFO>(&frames)[0].Money,
        SET_PRICE
    );
    // A belt has none, and there is nothing to switch to yet.
    assert_eq!(open(&mut alice, OPEN_SET, 901).await, None);
    assert_eq!(open(&mut alice, SWITCH_SET, 900).await, None);
    let id = open(&mut alice, OPEN_SET, 900).await.unwrap();
    let buy = C_REQUEST_OPEN_DUAL_OPTION {
        ContractId: id,
        DbId: 900,
    };
    let frames = ask(&mut alice, buy.clone()).await;
    let result = &all::<S_RESULT_OPEN_DUAL_OPTION>(&frames)[0];
    assert_eq!((result.ItemId, result.DbId), (i64::from(SWORD), 900));
    assert!(ask(&mut alice, buy).await.is_empty());
    assert_eq!(open(&mut alice, OPEN_SET, 900).await, None);
    assert_eq!(world.db.lock().money(1).unwrap(), 1_000_000_000 - SET_PRICE);
    for (set, power) in [(1, 10), (0, 1)] {
        let id = open(&mut alice, SWITCH_SET, 900).await.unwrap();
        let turn = C_REQUEST_CHANGE_DUAL_OPTION_IDX {
            ContractId: id,
            DbId: 900,
            Set: set,
        };
        let frames = ask(&mut alice, turn).await;
        assert_eq!(all::<S_RESULT_CHANGE_DUAL_OPTION_IDX>(&frames)[0].Set, set);
        let stats = all::<S_PLAYER_STAT_UPDATE>(&frames);
        assert_eq!(stats.last().unwrap().PowerBonus, power);
    }
    // There are two sets, no third.
    for wrong in [2, -1, 0] {
        let id = open(&mut alice, SWITCH_SET, 900).await.unwrap();
        let turn = C_REQUEST_CHANGE_DUAL_OPTION_IDX {
            ContractId: id,
            DbId: 900,
            Set: wrong,
        };
        let frames = ask(&mut alice, turn).await;
        assert!(all::<S_RESULT_CHANGE_DUAL_OPTION_IDX>(&frames).is_empty());
    }
    drop(alice);
    world.end().await;
}

struct Forge<'a> {
    client: &'a mut TestClient,
    id: i32,
}

impl Forge<'_> {
    /// The price it shows, `None` for a refusal.
    async fn put(&mut self, target: bool, id: i64) -> Option<i64> {
        let request = C_REGISTER_COMBINE_ITEM {
            ContractId: self.id,
            IsTarget: target,
            DbId: id as u64,
            ..Default::default()
        };
        let frames = ask(self.client, request).await;
        let shown = all::<S_REGISTER_COMBINE_ITEM>(&frames);
        shown.first().map(|shown| shown.Money)
    }

    async fn merge(&mut self) -> Vec<Vec<u8>> {
        let request = C_COMBINE_ITEM {
            ContractId: self.id,
        };
        ask(self.client, request).await
    }
}

#[tokio::test]
async fn a_piece_gives_its_options_to_a_better_one_and_is_gone() {
    let world = setup()
        .bag(
            1,
            &[
                (900, TAKER, 0, 1),
                (901, GIVER, 1, 1),
                (902, GIVER, 2, 1),
                (903, LANCE, 3, 1),
            ],
        )
        .host(1)
        .await;
    with_options(&world, 901, [vec![21, 22], vec![23, 24]]);
    with_options(&world, 902, [vec![23, 24], vec![21, 22]]);
    with_options(&world, 903, [vec![21], vec![22]]);
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    let id = open(&mut alice, MERGE, 0).await.unwrap();
    let mut forge = Forge {
        client: &mut alice,
        id,
    };
    // Neither the wrong way round nor with another kind of weapon, nor one piece twice.
    assert_eq!(forge.put(true, 901).await, None);
    assert_eq!(forge.put(false, 900).await, None);
    assert_eq!(forge.put(true, 900).await, Some(MERGE_PRICE));
    assert_eq!(forge.put(false, 903).await, None);
    assert_eq!(forge.put(false, 900).await, None);
    assert!(forge.merge().await.is_empty(), "one piece is missing");
    for (material, lines) in [(901, [21, 22]), (902, [23, 24])] {
        assert_eq!(forge.put(true, 900).await, Some(MERGE_PRICE));
        assert_eq!(forge.put(false, material).await, Some(MERGE_PRICE));
        let frames = forge.merge().await;
        let result = &all::<S_RESULT_COMBINE_ITEM>(&frames)[0];
        let mut shown: Vec<_> = result.Lines.iter().map(|line| line.Id).collect();
        shown.sort_unstable();
        // Two lines fit, so the new ones take the place of the old.
        assert_eq!((result.DbId, shown), (900, lines.to_vec()));
        let mut held = item(&world, 900).unwrap().state.merged;
        held.sort_unstable();
        assert_eq!(held, lines);
        assert_eq!(item(&world, material), None);
        assert!(forge.merge().await.is_empty(), "the window is empty again");
    }
    assert_eq!(
        world.db.lock().money(1).unwrap(),
        1_000_000_000 - 2 * MERGE_PRICE
    );
    // The lines work while the sword is worn.
    let frames = ask(&mut alice, wear(0, 1)).await;
    let stats = all::<S_PLAYER_STAT_UPDATE>(&frames);
    assert_eq!(stats.last().unwrap().PowerBonus, 1_100);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn gear_in_a_trade_or_without_the_money_stays_as_it_is() {
    let world = setup()
        .bag(1, &[(900, TAKER, 0, 1), (901, GIVER, 1, 1)])
        .sql("UPDATE characters SET money=5")
        .host(2)
        .await;
    with_options(&world, 901, [vec![21, 22], vec![23, 24]]);
    let before = [900, 901].map(|id| item(&world, id));
    let mut alice = world.alice().await;
    let mut boris = world.boris().await;
    alice.frames_so_far().await;
    let id = open(&mut alice, MERGE, 0).await.unwrap();
    let mut forge = Forge {
        client: &mut alice,
        id,
    };
    forge.put(true, 900).await.unwrap();
    forge.put(false, 901).await.unwrap();
    assert!(says(&forge.merge().await, "SMT_NOT_ENOUGH_MONEY"));
    assert_eq!([900, 901].map(|id| item(&world, id)), before);
    let close = C_CANCEL_CONTRACT {
        Type: MERGE,
        Id: id,
    };
    ask(&mut alice, close).await;
    alice.send(super::trades::ask("boris")).await;
    let contract = alice.receive_next::<S_REQUEST_CONTRACT>().await;
    let yes = C_ACCEPT_CONTRACT {
        Type: contract.Type,
        Id: contract.Id,
    };
    ask(&mut boris, yes).await;
    let offer = C_ADD_TRADE_BAG {
        Requester: player_game_id(1),
        Target: player_game_id(2),
        Contract: contract.Id,
        Slot: 1,
        Amount: 1,
        ..Default::default()
    };
    ask(&mut alice, offer).await;
    if let Some(id) = open(&mut alice, MERGE, 0).await {
        let mut forge = Forge {
            client: &mut alice,
            id,
        };
        assert_eq!(forge.put(false, 901).await, None);
    }
    assert_eq!([900, 901].map(|id| item(&world, id)), before);
    drop((alice, boris));
    world.end().await;
}

const CRAFT: i32 = 104;
/// A heroic weapon, what it becomes, and the only core there is.
const HEROIC: u32 = 89_509;
const MYTHIC: u32 = 90_747;
const CORE: u32 = 98_777;
const CRAFT_PRICE: i64 = 100_000_000;

/// A heroic weapon with everything on it, a core and what the craft takes, all but `short` of
/// the first material.
async fn before_a_craft(short: u32, money: i64) -> World {
    let recipe = tera_assets::mythic_craft(HEROIC).unwrap();
    assert_eq!((recipe.result_id, recipe.core_id), (MYTHIC, CORE));
    assert_eq!((recipe.price, recipe.materials.len()), (CRAFT_PRICE, 5));
    let mut held = vec![(900, HEROIC, 0, 1), (901, CORE, 1, 2), (902, SWORD, 2, 1)];
    for (n, &(item, amount)) in recipe.materials.iter().enumerate() {
        let less = if n == 0 { short } else { 0 };
        held.push((910 + n as i64, item, 3 + n as u32, amount - less));
    }
    let world = setup()
        .bag(1, &held)
        .sql("UPDATE inventory_items SET enchant=7,soulbound=1 WHERE db_id=900")
        .sql(&format!("UPDATE characters SET money={money}"))
        .host(1)
        .await;
    let state = ItemState {
        options: [vec![21, 22], vec![23, 24]],
        merged: vec![21],
        etching: Some(Etching {
            item: 5,
            ends_at: None,
        }),
        ..Default::default()
    };
    assert!(world.db.lock().set_item_state(1, 900, &state).unwrap());
    world
}

async fn put_target(client: &mut TestClient, window: i32, id: u64, item: u32) -> Vec<Vec<u8>> {
    let request = C_MYTHICCRAFT_REGISTER_TARGET_ITEM {
        ContractId: window,
        DbId: id,
        ItemId: item as i32,
    };
    ask(client, request).await
}

async fn put_core(client: &mut TestClient, window: i32, id: u64, item: u32) -> Vec<Vec<u8>> {
    let request = C_MYTHICCRAFT_REGISTER_MATERIAL_ITEM {
        ContractId: window,
        DbId: id,
        ItemId: item as i32,
    };
    ask(client, request).await
}

async fn craft(client: &mut TestClient, window: i32) -> Vec<Vec<u8>> {
    ask(client, C_REQUEST_MYTHICCRAFT { ContractId: window }).await
}

#[tokio::test]
async fn a_heroic_piece_becomes_mythic_and_keeps_its_level_and_options() {
    let world = before_a_craft(0, 1_000_000_000).await;
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    let window = open(&mut alice, CRAFT, 0).await.unwrap();
    // The core needs a piece first, and neither place takes just anything.
    for frames in [
        put_core(&mut alice, window, 901, CORE).await,
        put_target(&mut alice, window, 902, SWORD).await,
        put_target(&mut alice, window, 900, SWORD).await,
        put_target(&mut alice, window, 901, HEROIC).await,
    ] {
        assert_eq!(frames.len(), 1);
        assert!(says(&frames, "SMT_INVALID_ENCHANT_ITEM"));
    }
    assert!(
        put_target(&mut alice, window + 1, 900, HEROIC)
            .await
            .is_empty()
    );
    let frames = put_target(&mut alice, window, 900, HEROIC).await;
    let shown = &all::<S_MYTHICCRAFT_REGISTER_TARGET_ITEM>(&frames)[0];
    assert_eq!(
        (shown.DbId, shown.ItemId, shown.Enchant),
        (900, HEROIC as i32, 7)
    );
    assert!(craft(&mut alice, window).await.is_empty(), "no core yet");
    let frames = put_core(&mut alice, window, 902, SWORD).await;
    assert!(all::<S_MYTHICCRAFT_REGISTER_MATERIAL_ITEM>(&frames).is_empty());
    let frames = put_core(&mut alice, window, 901, CORE).await;
    let shown = &all::<S_MYTHICCRAFT_REGISTER_MATERIAL_ITEM>(&frames)[0];
    assert_eq!((shown.Money, shown.FullMoney), (CRAFT_PRICE, CRAFT_PRICE));
    assert_eq!((shown.ResultId, shown.ResultEnchant), (MYTHIC as i32, 7));
    assert_eq!((shown.Materials.len(), shown.FullMaterials.len()), (5, 5));

    // Taking the piece out empties the window; what is in it cannot go twice.
    let out = C_MYTHICCRAFT_UNREGISTER_TARGET_ITEM {
        ContractId: window,
        DbId: 900,
        ItemId: HEROIC as i32,
    };
    let frames = ask(&mut alice, out.clone()).await;
    assert_eq!(
        all::<S_MYTHICCRAFT_UNREGISTER_TARGET_ITEM>(&frames).len(),
        1
    );
    assert_eq!(
        all::<S_MYTHICCRAFT_UNREGISTER_MATERIAL_ITEM>(&frames).len(),
        1
    );
    assert!(ask(&mut alice, out).await.is_empty());
    assert!(craft(&mut alice, window).await.is_empty());

    put_target(&mut alice, window, 900, HEROIC).await;
    put_core(&mut alice, window, 901, CORE).await;
    let start = C_START_MYTHICCRAFT { ContractId: window };
    assert_eq!(all::<S_SOCIAL>(&ask(&mut alice, start).await).len(), 1);
    assert_eq!(count(&world, CORE), 2, "the bar alone takes nothing");
    let frames = craft(&mut alice, window).await;
    assert!(says(&frames, "SMT_MYTHICCRAFT_COMPLETE"));
    let result = &all::<S_RESULT_MYTHICCRAFT>(&frames)[0];
    assert!(result.Success);
    assert_eq!(
        (result.DbId, result.ItemId, result.Enchant),
        (900, MYTHIC as i32, 7)
    );
    let made = item(&world, 900).unwrap();
    assert_eq!(
        (made.template, made.enchant, made.soulbound),
        (MYTHIC, 7, true)
    );
    assert_eq!(made.state.options, [vec![21, 22], vec![23, 24]]);
    assert!(made.state.etching.is_none() && made.state.merged.is_empty());
    let recipe = tera_assets::mythic_craft(HEROIC).unwrap();
    assert!(
        recipe
            .materials
            .iter()
            .all(|&(item, _)| count(&world, item) == 0)
    );
    assert_eq!(count(&world, CORE), 1);
    let left = world.db.lock().money(1).unwrap();
    assert_eq!(left, 1_000_000_000 - CRAFT_PRICE);

    // Once more does nothing: the window is empty, and mythic gear has no recipe.
    assert!(craft(&mut alice, window).await.is_empty());
    let frames = put_target(&mut alice, window, 900, MYTHIC).await;
    assert!(all::<S_MYTHICCRAFT_REGISTER_TARGET_ITEM>(&frames).is_empty());
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_craft_without_its_materials_or_money_takes_nothing() {
    for (short, money) in [(1, 1_000_000_000), (0, CRAFT_PRICE - 1)] {
        let world = before_a_craft(short, money).await;
        let before = bag(&world.db, 1);
        let heroic = item(&world, 900);
        let mut alice = world.alice().await;
        alice.frames_so_far().await;
        let window = open(&mut alice, CRAFT, 0).await.unwrap();
        put_target(&mut alice, window, 900, HEROIC).await;
        put_core(&mut alice, window, 901, CORE).await;
        // The pieces stay in the window, so the same request gets the same answer.
        for _ in 0..2 {
            let frames = craft(&mut alice, window).await;
            let expected = if short > 0 {
                "SMT_CANT_ENCHANT_NEED_SCROLL"
            } else {
                "SMT_NOT_ENOUGH_MONEY"
            };
            assert!(says(&frames, expected));
            assert!(all::<S_RESULT_MYTHICCRAFT>(&frames).is_empty());
        }
        assert_eq!(bag(&world.db, 1), before);
        assert_eq!(item(&world, 900), heroic);
        assert_eq!(world.db.lock().money(1).unwrap(), money);
        drop(alice);
        world.end().await;
    }
}
