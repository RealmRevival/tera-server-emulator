// SPDX-License-Identifier: AGPL-3.0-only
//! The extra pockets of the bag: opening them, what goes there by itself, and using it from there.
use super::*;

/// 99207 and 209320 open a pocket. 1 is a belt, 2 a fish and 3 a card.
const ITEMS: &str = r#"{"equipment":{"1":50},"cooldowns":{},
    "categories":{"1":"belt","2":"fishing","3":"collection_card"}}"#;
const TICKETS: [u32; 2] = [99_207, 209_320];
const FISH: u32 = 2;

async fn open(client: &mut TestClient) -> Vec<Vec<u8>> {
    let wanted = C_REQUEST_CONTRACT {
        Type: 38,
        ..Default::default()
    };
    let asked = ask(client, wanted).await;
    let contract = all::<S_REQUEST_CONTRACT>(&asked)[0].Id;
    let request = C_UNLOCK_POCKET {
        ContractId: contract,
    };
    let frames = ask(client, request.clone()).await;
    let closed = &all::<S_CANCEL_CONTRACT>(&frames)[0];
    assert_eq!((closed.Type, closed.Id), (38, contract));
    // Once is enough.
    assert!(all::<S_ITEMLIST>(&ask(client, request).await).is_empty());
    frames
}

/// Number, slots and filter of every pocket that the client was shown.
fn pockets(frames: &[Vec<u8>]) -> Vec<(i32, i32, i32)> {
    let lists = all::<S_ITEMLIST>(frames).into_iter();
    lists
        .filter(|list| list.Container == 0)
        .map(|list| (list.Pocket, list.Size, list.Filter))
        .collect()
}

/// What lies in each pocket as number, slot, item and amount.
fn contents(world: &World) -> Vec<(i32, u32, u32, u32)> {
    let items = world.db.lock().bag_items(1).unwrap();
    let items = items.iter();
    items
        .map(|item| {
            let at = item.position;
            let number = at.container.bag_number().unwrap();
            (number, at.slot, item.template, item.amount)
        })
        .collect()
}

#[tokio::test]
async fn tickets_open_two_pockets_and_an_achievement_the_third() {
    let world = Setup::new()
        .file("item_metadata.json", ITEMS)
        .file(
            "achievements.json",
            r#"[{"Id":25462,"Classes":"common","Active":true,
                 "Conditions":[{"Id":0,"Template":4002,"Param":2,"Value":2}]}]"#,
        )
        .bag(1, &[(900, TICKETS[0], 0, 1), (901, TICKETS[1], 1, 4)])
        .host(2)
        .await;
    let mut alice = world.alice().await;
    // Without a contract nothing opens.
    let forged = C_UNLOCK_POCKET { ContractId: 50_000 };
    assert!(all::<S_ITEMLIST>(&ask(&mut alice, forged).await).is_empty());

    let frames = open(&mut alice).await;
    let grown = [("SlotCount", "16")];
    let grown = tera_protocol::sysmsg::format("SMT_INVEN_EXTENSION_SUCCESS", &grown);
    assert_eq!(all::<S_SYSTEM_MESSAGE>(&frames)[0].Message, grown);
    assert_eq!(pockets(&frames), [(0, 40, 0), (1, 16, 0)]);
    assert_eq!(bag(&world.db, 1), [(TICKETS[1], 4)]);
    // The achievement brings one of its own, whatever was bought.
    let frames = ask(&mut alice, chat("/@level 2")).await;
    assert_eq!(pockets(&frames), [(0, 40, 0), (1, 16, 0), (2, 16, 0)]);
    let frames = open(&mut alice).await;
    assert_eq!(pockets(&frames).len(), 4);
    assert_eq!(all::<S_ITEMLIST>(&frames)[0].NumPockets, 4);
    // A fourth one costs nothing, because there is none.
    assert!(pockets(&open(&mut alice).await).is_empty());
    assert_eq!(bag(&world.db, 1), [(TICKETS[1], 3)]);
    drop(alice);
    // Who earned it before there were pockets finds it at the next login.
    let old = "DELETE FROM bag_pockets WHERE pocket=3; UPDATE bag_pockets SET earned=0";
    world.sql.execute_batch(old).unwrap();
    let alice = world.alice().await;
    assert_eq!(world.db.lock().pockets(1).unwrap().len(), 3);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_pocket_collects_what_its_filter_wants_and_its_items_are_used_like_others() {
    let world = Setup::new()
        .file("item_metadata.json", ITEMS)
        .sql("INSERT INTO bag_pockets(owner,pocket) VALUES (1,1),(1,2)")
        .bag(1, &[(900, FISH, 0, 1)])
        .items(&[(901, 1, 1, 107, 3, 1), (902, 1, 777, 101, 0, 1)])
        .host(1)
        .await;
    let mut alice = world.alice().await;
    let filter = |pocket, filter| C_SET_INVEN_POCKET_GET_FILTER {
        Pocket: pocket,
        Filter: filter,
    };
    // Neither the bag itself, a pocket she has not, nor a filter that does not exist.
    for (pocket, wrong) in [(0, 1), (3, 1), (-1, 1), (1, 4), (1, -1)] {
        let frames = ask(&mut alice, filter(pocket, wrong)).await;
        assert!(frames_of_bag(&frames).is_empty(), "{pocket} {wrong}");
    }
    let frames = ask(&mut alice, filter(2, 1)).await;
    assert_eq!(pockets(&frames), [(0, 40, 0), (1, 16, 0), (2, 16, 1)]);

    // What comes from now on goes there; what is in the bag stays.
    let grant = |item| world.db.lock().grant_loot(1, item, 2, 0).unwrap();
    assert!(grant(FISH).is_some() && grant(3).is_some());
    let sorted = [
        (0, 0, FISH, 1),
        (0, 1, 3, 2),
        (1, 0, 777, 1),
        (2, 0, FISH, 2),
        (2, 3, 1, 1),
    ];
    assert_eq!(contents(&world), sorted);

    // The belt is put on straight from the second pocket and comes back into it.
    let on = C_MOVE_ITEM {
        GameId: player_game_id(1),
        FromPocket: 2,
        FromSlot: 3,
        ToContainer: 14,
        ToSlot: 19,
        ..Default::default()
    };
    let frames = ask(&mut alice, on).await;
    assert_eq!(all::<S_EQUIP_ITEM>(&frames)[0].ItemDbId, 901);
    let off = C_UNEQUIP_ITEM {
        GameId: player_game_id(1),
        ProfileSlot: 19,
        Pocket: 1,
        InvenSlot: 5,
        ItemId: 1,
    };
    ask(&mut alice, off).await;
    let belt = world.db.lock().item(1, 901).unwrap().unwrap().position;
    assert_eq!((belt.container.bag_number(), belt.slot), (Some(1), 5));

    // Sorting and throwing away name the pocket as well.
    let sort = C_APPLY_INVEN_POCKET_SORT {
        Items: vec![InventorySortEntry { DbId: 901, Slot: 1 }],
        Pocket: 1,
        ..Default::default()
    };
    ask(&mut alice, sort).await;
    let away = |pocket, slot| C_DEL_ITEM {
        GameId: player_game_id(1),
        Pocket: pocket,
        Slot: slot,
        Amount: 1,
    };
    for (pocket, slot) in [(1, 0), (2, 0), (3, 0), (u32::MAX, 0)] {
        ask(&mut alice, away(pocket, slot)).await;
    }
    let left = [(0, 0, FISH, 1), (0, 1, 3, 2), (1, 1, 1, 1), (2, 0, FISH, 1)];
    assert_eq!(contents(&world), left);
    drop(alice);
    world.end().await;
}

fn frames_of_bag(frames: &[Vec<u8>]) -> Vec<S_ITEMLIST> {
    all(frames)
}
