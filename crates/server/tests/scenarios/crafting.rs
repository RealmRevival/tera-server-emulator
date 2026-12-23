// SPDX-License-Identifier: AGPL-3.0-only
//! Crafting with the client's own requests.

use super::*;
use tera_database::Container;

const CREAM: i32 = 204_117;
const SUGAR: u32 = 206_034;
const RESULT: u32 = 206_025;

#[tokio::test]
async fn a_design_is_learned_and_its_goods_are_made() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    file(
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},
            "max_stacks":{"206034":100,"206025":100}}"#,
    );
    file(
        "crafting_recipes.json",
        r#"[{"Id":204117,"CategoryId":5004,"ResultItemId":206025,"ResultCount":1,
            "CriticalItemId":206025,"CriticalCount":2,"RequiredSkillId":24,
            "RequiredProficiency":0,"Grade":0,"MostProficiency":500,"ProficiencyGain":2,
            "ProductionPoints":5,"DesignItemId":204117,
            "Materials":[{"ItemId":206034,"Amount":2}]}]"#,
    );
    for (item, amount) in [(CREAM as u32, 1), (SUGAR, 6)] {
        db.lock().grant_loot(1, item, amount, 0).unwrap().unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // The window has the five professions and no recipe yet.
    assert_eq!(alice.professions.Professions.len(), 5);
    assert!(alice.recipes.Recipes.is_empty() && alice.recipes.Last);

    let using = C_USE_ITEM {
        ItemId: CREAM as u32,
        ..Default::default()
    };
    alice.send(using).await;
    let list = alice.receive_next::<S_ARTISAN_RECIPE_LIST>().await;
    assert_eq!((list.Recipes.len(), list.Recipes[0].Id), (1, CREAM));
    let mark = C_SET_RECIPE_BOOKMARK {
        Recipe: CREAM,
        Marked: true,
    };
    alice.send(mark).await;
    let marked = alice.receive_next::<S_SET_RECIPE_BOOKMARK>().await;
    assert!(marked.Recipe == CREAM && marked.Marked);

    let work = C_START_PRODUCE {
        Recipe: CREAM,
        Additive: 0,
    };
    // Whoever walks away stops.
    alice.send(work.clone()).await;
    let bar = alice.receive_next::<S_START_PRODUCE>().await;
    assert_eq!(bar.DurationMs, 10_000);
    move_to(&mut alice, 16_300.0).await;
    assert!(!alice.receive_next::<S_END_PRODUCE>().await.Success);
    let held = |item: u32| {
        let bag = db.lock().items(1, Container::Inventory).unwrap();
        let stacks = bag.iter().filter(|held| held.template == item);
        stacks.map(|held| held.amount).sum::<u32>()
    };
    assert_eq!((held(SUGAR), held(RESULT)), (6, 0));

    // She has to stand still for a moment first.
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    alice.send(work).await;
    alice.receive_next::<S_START_PRODUCE>().await;
    let points = alice.receive_next::<S_FATIGABILITY_POINT>().await;
    assert_eq!(points.Points, 1_495);
    assert!(alice.receive_next::<S_END_PRODUCE>().await.Success);
    assert_eq!(held(SUGAR), 4);
    assert!((1..=2).contains(&held(RESULT)));

    // All of it is there again after a login.
    drop(alice);
    let alice = TestClient::connect(address, "first", 1).await;
    assert!(alice.recipes.Recipes[0].Marked);
    let mut skills = alice.professions.Professions.iter();
    let cooking = skills.find(|one| one.Id == 24).unwrap();
    assert_eq!(cooking.Proficiency, 2);
    assert_eq!(alice.production.Points, 1_495);
    drop(alice);
    server.await.unwrap();
}
