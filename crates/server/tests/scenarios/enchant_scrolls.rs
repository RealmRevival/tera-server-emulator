// SPDX-License-Identifier: AGPL-3.0-only
//! Enchantment scrolls on gear (contract 94).
use super::*;

/// One level from +0 on, for swords of row 1137 alone.
const SCROLL: u32 = 500;
/// To +15 from wherever the sword is.
const GREAT_SCROLL: u32 = 501;
/// May give one level or none, and nobody knows how often.
const RIDDLE: u32 = 502;
const SWORD: u32 = 600;
/// Of row 1103, which goes to +15.
const OLD_SWORD: u32 = 601;
const POTION: u32 = 700;

fn setup() -> Setup {
    Setup::new().file(
        "item_metadata.json",
        r#"{"equipment":{},"cooldowns":{},
            "categories":{"600":"dual","601":"dual"},"max_stacks":{"500":10,"501":10,"502":10},
            "enchant_rows":{"600":1137,"601":1103},"enchant_limits":{"1137":12,"1103":15},
            "enchant_scrolls":{"500":220,"501":110,"502":10},
            "enchant_scroll_rows":{"220":{"1137":{"0":[1]}},
                "110":{"1103":{"0":[15],"4":[11],"14":[2]}},
                "10":{"1137":{"0":[0,1]}}}}"#,
    )
}

fn sword(world: &World, id: i64) -> (u32, bool) {
    let item = world.db.lock().item(1, id).unwrap().unwrap();
    (item.enchant, item.damaged)
}

fn scrolls(world: &World, kind: u32) -> u32 {
    let held = bag(&world.db, 1).into_iter();
    held.filter(|held| held.0 == kind).map(|held| held.1).sum()
}

async fn ask(client: &mut TestClient, request: impl Packet) -> Vec<Vec<u8>> {
    client.send(request).await;
    client.frames_so_far().await
}

async fn open(client: &mut TestClient) -> Vec<S_REQUEST_CONTRACT> {
    let request = C_REQUEST_CONTRACT {
        Type: 94,
        ..Default::default()
    };
    all(&ask(client, request).await)
}

/// Drops the scroll on the gear and waits for the bar.
async fn put(client: &mut TestClient, scroll: i64, gear: i64) -> Vec<Vec<u8>> {
    let contract = open(client).await.remove(0);
    let request = C_EQUIPMENT_ENCHANT_SCROLL_USE {
        ScrollId: scroll as u64,
        DbId: gear as u64,
    };
    let frames = ask(client, request.clone()).await;
    assert_eq!(all::<S_CANCEL_CONTRACT>(&frames)[0].Id, contract.Id);
    // Without a new contract the same does nothing.
    assert!(ask(client, request).await.is_empty());
    frames
}

#[tokio::test]
async fn a_scroll_raises_bound_gear_by_what_its_row_names() {
    let world = setup()
        .bag(
            1,
            &[
                (900, SCROLL, 0, 3),
                (901, GREAT_SCROLL, 1, 3),
                (902, SWORD, 2, 1),
                (903, OLD_SWORD, 3, 1),
                (904, OLD_SWORD, 4, 1),
            ],
        )
        .sql("UPDATE inventory_items SET soulbound=1 WHERE db_id IN (902,903,904)")
        .sql("UPDATE inventory_items SET enchant=4 WHERE db_id=903")
        .sql("UPDATE inventory_items SET enchant=14 WHERE db_id=904")
        .sql("INSERT INTO item_upgrades(instance,failure_bonus,damaged) VALUES (903,300,1)")
        .host(1)
        .await;
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    let frames = put(&mut alice, 900, 902).await;
    let result = &all::<S_ENCHANT_SCROLL_RESULT>(&frames)[0];
    assert!(result.Success && (result.DbId, result.ItemId) == (902, SWORD));
    assert!(says(&frames, "SMT_ENCHANT_SUCCEED"));
    assert_eq!((sword(&world, 902).0, scrolls(&world, SCROLL)), (1, 2));
    // From +1 on this one does nothing, and it stays.
    let frames = put(&mut alice, 900, 902).await;
    assert!(says(&frames, "SMT_CANNOT_USE_ENCHANTSCROLL"));
    assert_eq!((sword(&world, 902).0, scrolls(&world, SCROLL)), (1, 2));
    // Eleven levels at once; a sword that was damaged still is.
    put(&mut alice, 901, 903).await;
    assert_eq!(sword(&world, 903), (15, true));
    // Never beyond the highest level, and nothing on top of it.
    put(&mut alice, 901, 904).await;
    let frames = put(&mut alice, 901, 904).await;
    assert!(says(&frames, "SMT_CANT_ENCHANT_BECAUSE_ENCAHNT_LIMIT"));
    assert_eq!(
        (sword(&world, 904).0, scrolls(&world, GREAT_SCROLL)),
        (15, 1)
    );
}

#[tokio::test]
async fn a_scroll_refuses_gear_that_does_not_suit_it() {
    let world = setup()
        .bag(
            1,
            &[
                (900, SCROLL, 0, 1),
                (901, RIDDLE, 1, 1),
                (902, SWORD, 2, 1),
                (903, SWORD, 3, 1),
                (904, OLD_SWORD, 4, 1),
                (905, POTION, 5, 1),
            ],
        )
        .sql("UPDATE inventory_items SET soulbound=1 WHERE db_id IN (903,904)")
        .host(1)
        .await;
    let mut alice = world.alice().await;
    alice.frames_so_far().await;
    for (scroll, gear, message) in [
        (900, 902, "SMT_CANNOT_INHERITANCE_EQUIP_ITEM"),
        (900, 904, "SMT_CANNOT_USE_ENCHANTSCROLL"),
        (901, 903, "SMT_CANNOT_USE_ENCHANTSCROLL"),
        (900, 905, "SMT_INVALID_ENCHANT_ITEM"),
        (905, 903, "SMT_INVALID_ENCHANT_ITEM"),
        (900, 9_999, "SMT_INVALID_ENCHANT_ITEM"),
    ] {
        let frames = put(&mut alice, scroll, gear).await;
        assert!(says(&frames, message), "{scroll} on {gear}");
        assert!(all::<S_ENCHANT_SCROLL_RESULT>(&frames).is_empty());
    }
    // The player stops the bar.
    let contract = open(&mut alice).await.remove(0);
    let stop = C_CANCEL_CONTRACT {
        Type: 94,
        Id: contract.Id,
    };
    let frames = ask(&mut alice, stop).await;
    assert_eq!(all::<S_CANCEL_CONTRACT>(&frames).len(), 1);
    let late = C_EQUIPMENT_ENCHANT_SCROLL_USE {
        ScrollId: 900,
        DbId: 903,
    };
    assert!(ask(&mut alice, late).await.is_empty());
    let levels = [902, 903, 904].map(|id| sword(&world, id).0);
    assert_eq!((levels, scrolls(&world, SCROLL)), ([0, 0, 0], 1));
}
