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

/// Talks with `npc` and gives the first answer to each page until there is none.
async fn talk(alice: &mut TestClient, npc: u64) {
    alice.send(C_NPC_CONTACT { GameId: npc }).await;
    let mut page = Some(alice.receive_next::<S_DIALOG>().await);
    while let Some(open) = page {
        let answer = C_DIALOG {
            Id: open.Id,
            Index: 1,
            ..Default::default()
        };
        alice.send(answer).await;
        let frames = alice.frames_so_far().await;
        let mut pages = frames
            .iter()
            .filter(|frame| field_u16(frame, 2).unwrap() == S_DIALOG::OPCODE);
        page = pages.next().map(|frame| S_DIALOG::decode(frame).unwrap());
    }
}

/// "Santia's Workshop" (6383) from its first to its last task. Whoever `knows` the recipe before
/// has nothing to learn in the fourth.
async fn santias_workshop(knows: bool) {
    const QUEST: i32 = 6_383;
    const DESIGN: u32 = 204_207;
    const INGOT: u32 = 206_814;
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    file(
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},
            "max_stacks":{"206809":100,"204050":100,"206814":100}}"#,
    );
    file(
        "crafting_recipes.json",
        r#"[{"Id":204207,"CategoryId":2001,"ResultItemId":206814,"ResultCount":1,
            "CriticalItemId":206814,"CriticalCount":2,"RequiredSkillId":21,
            "RequiredProficiency":0,"Grade":0,"MostProficiency":500,"ProficiencyGain":2,
            "ProductionPoints":10,"DesignItemId":204207,
            "Materials":[{"ItemId":206809,"Amount":10},{"ItemId":204050,"Amount":15}]}]"#,
    );
    let visit = |id: i32, npc: u32, item: u32, amount: u32| {
        format!(
            r#"{{"Id":{id},"NextId":{},"Kind":1,"GrantedItems":[{{"ItemId":{item},"Amount":{amount}}}],
            "Objectives":[{{"Targets":[{{"HuntingZoneId":63,"TemplateId":{npc}}}],"RequiredCount":1}}]}}"#,
            id + 1
        )
    };
    let tasks = [
        visit(1, 1098, 206_809, 10),
        visit(2, 1193, 204_050, 15),
        visit(3, 1199, DESIGN, 1),
        r#"{"Id":4,"NextId":5,"Kind":15,"Objectives":[{"RequiredCount":1,"SkillId":204207}]}"#
            .into(),
        r#"{"Id":5,"Kind":7,"RewardGroup":1,"ConsumedItems":[{"ItemId":206814,"Amount":1}],
            "Objectives":[{"ItemId":206814,"RequiredCount":1,
            "Targets":[{"HuntingZoneId":63,"TemplateId":1098}]}]}"#
            .into(),
    ];
    file(
        "quests.json",
        &format!(
            r#"[{{"QuestId":6383,"IsMission":false,"Rewards":[{{"Exp":0,"Money":70}}],"Tasks":[{}]}}]"#,
            tasks.join(",")
        ),
    );
    let actor = |template: u32, x: i32| {
        format!(
            r#"{{"Name":"{template}","Template":{{"HuntingZoneId":63,"TemplateId":{template}}},
            "Position":{{"ZoneId":5,"X":{x},"Y":1253,"Z":-4410}},"Radius":350}}"#
        )
    };
    let actors = [(1098, 16_260), (1193, 16_290), (1199, 16_320)].map(|(id, x)| actor(id, x));
    file(
        "gameplay.json",
        &format!(r#"{{"QuestActors":[{}]}}"#, actors.join(",")),
    );
    if knows {
        db.lock().grant_loot(1, DESIGN, 1, 0).unwrap().unwrap();
        db.lock()
            .learn_recipe(1, (DESIGN, None), DESIGN as i32, (21, 0))
            .unwrap();
    }
    let start = tera_database::QuestStart {
        id: QUEST,
        step: 1,
        target_count: 1,
    };
    assert!(db.lock().accept_quest(1, start).unwrap());
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut actors = std::collections::HashMap::new();
    while actors.len() < 3 {
        let npc = alice.receive_next::<S_SPAWN_NPC>().await;
        actors.insert(npc.TemplateId as u32, npc.GameId);
    }
    let step = || db.lock().quest_journal(1).unwrap()[0].step;
    for (at, npc) in [(1, 1098), (2, 1193), (3, 1199)] {
        assert_eq!(step(), at);
        talk(&mut alice, actors[&npc]).await;
    }
    if !knows {
        assert_eq!(step(), 4);
        let using = C_USE_ITEM {
            ItemId: DESIGN,
            ..Default::default()
        };
        alice.send(using).await;
        alice.receive_next::<S_ARTISAN_RECIPE_LIST>().await;
        alice.frames_so_far().await;
    }
    assert_eq!(step(), 5);

    let work = C_START_PRODUCE {
        Recipe: DESIGN as i32,
        Additive: 0,
    };
    alice.send(work).await;
    assert!(alice.receive_next::<S_END_PRODUCE>().await.Success);
    talk(&mut alice, actors[&1098]).await;
    assert!(db.lock().quest_journal(1).unwrap()[0].completed);
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    let ingots = bag.iter().filter(|held| held.template == INGOT);
    assert!(ingots.map(|held| held.amount).sum::<u32>() <= 1);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_quest_waits_for_its_recipe() {
    santias_workshop(false).await;
}

#[tokio::test]
async fn a_recipe_known_before_the_quest_counts() {
    santias_workshop(true).await;
}

/// Reads until the crafting window hears of its professions, and returns the one for cooking.
async fn cooking(alice: &mut TestClient) -> ProfessionEntry {
    let list = alice.receive_next::<S_ARTISAN_SKILL_LIST>().await;
    let mut professions = list.Professions.into_iter();
    professions.find(|one| one.Id == 24).unwrap()
}

#[tokio::test]
async fn a_proficiency_test_opens_the_next_grade_until_it_is_given_up() {
    /// Purified Water, which counts one point in the first part, and a dish of the next grade.
    const WATER: i32 = 204_104;
    const DISH: i32 = 204_108;
    const RESET: u32 = 6_446;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    let recipe = |id: i32, grade: i32| {
        format!(
            r#"{{"Id":{id},"CategoryId":5001,"ResultItemId":206010,"ResultCount":1,
            "CriticalItemId":206010,"CriticalCount":2,"RequiredSkillId":24,
            "RequiredProficiency":0,"Grade":{grade},"MostProficiency":800,"ProficiencyGain":3,
            "ProductionPoints":10,"DesignItemId":{id},
            "Materials":[{{"ItemId":206034,"Amount":1}}]}}"#
        )
    };
    file(
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},"max_stacks":{"206034":100,"206010":100}}"#,
    );
    file(
        "crafting_recipes.json",
        &format!("[{},{}]", recipe(WATER, 0), recipe(DISH, 1)),
    );
    for (item, amount) in [(WATER as u32, 1), (DISH as u32, 2), (SUGAR, 5), (RESET, 1)] {
        db.lock().grant_loot(1, item, amount, 0).unwrap().unwrap();
    }
    db.lock()
        .learn_recipe(1, (WATER as u32, None), WATER, (24, 0))
        .unwrap();
    let sql = rusqlite::Connection::open(&path).unwrap();
    let skilled = "INSERT INTO character_professions VALUES (1,24,500)";
    sql.execute(skilled, []).unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut professions = alice.professions.Professions.iter();
    let before = professions.find(|one| one.Id == 24).unwrap();
    assert_eq!((before.Grade, before.Test, before.TestPoints), (0, 2, -1));

    // A design of the next grade stays in the bag.
    let using = C_USE_ITEM {
        ItemId: DISH as u32,
        ..Default::default()
    };
    alice.send(using.clone()).await;
    alice.frames_so_far().await;
    assert_eq!(db.lock().recipes(1).unwrap().len(), 1);

    // The second grade has to wait, another profession has not the proficiency.
    for (profession, grade) in [(24, 2), (6, 1), (99, 1)] {
        let early = C_PROMOTION_START {
            Kind: 0,
            Profession: profession,
            Grade: grade,
        };
        alice.send(early).await;
    }
    let start = C_PROMOTION_START {
        Kind: 0,
        Profession: 24,
        Grade: 1,
    };
    // Kind 0 is crafting; nothing answers to others.
    alice
        .send(C_PROMOTION_START {
            Kind: 1,
            ..start.clone()
        })
        .await;
    assert!(alice.frames_so_far().await.is_empty());
    alice.send(start).await;
    let running = cooking(&mut alice).await;
    assert_eq!((running.Test, running.TestPoints), (3, 0));
    let window = alice.receive_next::<S_PROMOTION_INFO>().await;
    assert_eq!((window.Profession, window.Grade), (24, 1));
    let parts: Vec<_> = window
        .Parts
        .iter()
        .map(|one| (one.Id, one.Points))
        .collect();
    assert_eq!(parts, [(1, 0), (2, 0), (3, 0), (4, 0)]);

    for other in [
        C_PROMOTION_CANCEL {
            Kind: 1,
            Profession: 24,
            Grade: 1,
        }
        .encode(),
        C_PROMOTION_INFO {
            Kind: 1,
            Profession: 24,
            Grade: 1,
        }
        .encode(),
    ] {
        alice.write(other.unwrap()).await;
    }
    assert!(alice.frames_so_far().await.is_empty());
    let running = db.lock().profession_grades(1).unwrap();
    assert_eq!(running.test_points(24), Some(0));

    // All but one of the dishes are done.
    let nearly = "UPDATE character_profession_tests SET points=10-(part_id=1)";
    sql.execute(nearly, []).unwrap();
    let work = C_START_PRODUCE {
        Recipe: WATER,
        Additive: 0,
    };
    alice.send(work).await;
    let last = alice.receive_next::<S_PROMOTION_PROCESS>().await;
    assert_eq!((last.Total, last.Part, last.Points), (40, 1, 10));
    let success = alice.receive_next::<S_PROMOTION_SUCCESS>().await;
    assert_eq!((success.Profession, success.Grade), (24, 1));
    let passed = cooking(&mut alice).await;
    assert_eq!((passed.Grade, passed.Test, passed.NextGrade), (1, 4, 2));
    assert!(alice.receive_next::<S_END_PRODUCE>().await.Success);

    alice.send(using).await;
    alice.receive_next::<S_ARTISAN_RECIPE_LIST>().await;
    assert_eq!(db.lock().recipes(1).unwrap().len(), 2);
    drop(alice);
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut professions = alice.professions.Professions.iter();
    assert_eq!(professions.find(|one| one.Id == 24).unwrap().Grade, 1);

    let reset = C_PROMOTION_RESET {
        Kind: 0,
        Profession: 24,
        Grade: 1,
    };
    let mistaken = C_PROMOTION_RESET {
        Kind: 1,
        ..reset.clone()
    };
    alice.send(mistaken).await;
    assert!(alice.frames_so_far().await.is_empty());
    alice.send(reset.clone()).await;
    let again = cooking(&mut alice).await;
    assert_eq!((again.Grade, again.Proficiency, again.Test), (0, 500, 2));
    alice.frames_so_far().await;
    let known = db.lock().recipes(1).unwrap();
    assert_eq!(known.iter().map(|one| one.id).collect::<Vec<_>>(), [WATER]);
    // There is nothing left to give up: the window is told what is so.
    alice.send(reset).await;
    assert_eq!(cooking(&mut alice).await, again);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_craft_shop_without_a_title_sells_its_designs() {
    /// Design: Dauntless Mahtnan Twin Swords, for 30,000 gold, and a Craft Kit.
    const DESIGN: u32 = 4_811;
    const KIT: u32 = 204_050;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute("UPDATE characters SET money=300020000", [])
        .unwrap();
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    file(
        "crafting_recipes.json",
        r#"[{"Id":4811,"CategoryId":2001,"ResultItemId":4717,"ResultCount":1,
            "CriticalItemId":4718,"CriticalCount":1,"RequiredSkillId":21,
            "RequiredProficiency":0,"Grade":0,"MostProficiency":500,"ProficiencyGain":2,
            "ProductionPoints":800,"DesignItemId":4811,"Materials":[]}]"#,
    );
    file(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":183,"TemplateId":2007},"Name":"Rukan",
            "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
            "Spawns":[{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let smith = alice.receive_next::<S_SPAWN_NPC>().await;
    let contact = C_NPC_CONTACT {
        GameId: smith.GameId,
    };
    alice.send(contact).await;
    let menu = alice.receive_next::<S_DIALOG>().await;
    let entry = menu.Buttons.iter().find(|entry| entry.Text == "Open Shop");
    let answer = C_DIALOG {
        Id: menu.Id,
        Index: entry.expect("he sells something").Index,
        ..Default::default()
    };
    alice.send(answer).await;
    let shop = alice.receive_next::<S_STORE_SELL_LIST>().await;
    for (item, amount) in [(DESIGN, 1), (KIT, 2)] {
        let basket = C_STORE_BUY_ADD_BASKET {
            GameId: player_game_id(1),
            ContractId: shop.ContractId,
            ItemId: item,
            Amount: amount,
        };
        alice.send(basket).await;
    }
    let commit = C_STORE_COMMIT {
        GameId: player_game_id(1),
        ContractId: shop.ContractId,
    };
    alice.send(commit).await;
    alice.frames_so_far().await;
    assert_eq!(db.lock().money(1).unwrap(), 0);
    let using = C_USE_ITEM {
        ItemId: DESIGN,
        ..Default::default()
    };
    alice.send(using).await;
    alice.receive_next::<S_ARTISAN_RECIPE_LIST>().await;
    assert_eq!(db.lock().recipes(1).unwrap()[0].id, DESIGN as i32);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_merchant_without_a_title_sells_the_design_for_the_alchemy_test() {
    /// Design of an Alchemy Reagent, which the test for Alchemy asks for.
    const DESIGN: u32 = 204_150;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let sql = rusqlite::Connection::open(&path).unwrap();
    sql.execute("UPDATE characters SET money=1000000000", [])
        .unwrap();
    let file = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    file(
        "crafting_recipes.json",
        r#"[{"Id":204150,"CategoryId":1003,"ResultItemId":5271,"ResultCount":1,
            "CriticalItemId":5272,"CriticalCount":1,"RequiredSkillId":6,
            "RequiredProficiency":0,"Grade":0,"MostProficiency":500,"ProficiencyGain":2,
            "ProductionPoints":50,"DesignItemId":204150,"Materials":[]}]"#,
    );
    file(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":183,"TemplateId":2012},"Name":"Gharol",
            "Level":1,"MaxHp":5000,"Exp":0,"IsVillager":true,
            "Spawns":[{"ZoneId":5,"X":16290.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let gharol = alice.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!(gharol.TemplateId, 2012);
    let contact = C_NPC_CONTACT {
        GameId: gharol.GameId,
    };
    alice.send(contact).await;
    let menu = alice.receive_next::<S_DIALOG>().await;
    let entry = menu.Buttons.iter().find(|entry| entry.Text == "Open Shop");
    let answer = C_DIALOG {
        Id: menu.Id,
        Index: entry.expect("he sells something").Index,
        ..Default::default()
    };
    alice.send(answer).await;
    let shop = alice.receive_next::<S_STORE_SELL_LIST>().await;
    let goods = shop.Tabs.iter().flat_map(|tab| &tab.Items);
    assert!(goods.into_iter().any(|good| good.ItemId == DESIGN));
    let basket = C_STORE_BUY_ADD_BASKET {
        GameId: player_game_id(1),
        ContractId: shop.ContractId,
        ItemId: DESIGN,
        Amount: 1,
    };
    alice.send(basket).await;
    let commit = C_STORE_COMMIT {
        GameId: player_game_id(1),
        ContractId: shop.ContractId,
    };
    alice.send(commit).await;
    alice.frames_so_far().await;
    let using = C_USE_ITEM {
        ItemId: DESIGN,
        ..Default::default()
    };
    alice.send(using).await;
    alice.receive_next::<S_ARTISAN_RECIPE_LIST>().await;
    assert_eq!(db.lock().recipes(1).unwrap()[0].id, DESIGN as i32);
    drop(alice);
    server.await.unwrap();
}
