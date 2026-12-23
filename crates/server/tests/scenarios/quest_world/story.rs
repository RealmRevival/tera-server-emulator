// SPDX-License-Identifier: AGPL-3.0-only
//! What carries a story on: quests open and begin by their conditions, items are used and made,
//! devices leave their mark, and an active visit shows whom it sends the player to.

use super::*;
use tera_database::QuestStart;

const GUIDE: &str = r#"{"QuestActors":[{"Name":"Guide","Template":{"HuntingZoneId":9,"TemplateId":93},
    "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#;

fn world(temp: &tempfile::TempDir, files: &[(&str, &str)]) -> Arc<RuntimeCatalog> {
    for (file, data) in files {
        put(temp, file, data);
    }
    let rules = temp.path().join("gameplay.json");
    std::fs::write(&rules, GUIDE).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    Arc::new(catalog)
}

fn begin(db: &Database, quest: i32, step: i32, count: i32) {
    let start = QuestStart {
        id: quest,
        step,
        target_count: count,
    };
    assert!(db.lock().accept_quest(1, start).unwrap());
}

/// The titles in the menu of `actor`.
async fn offers(client: &mut TestClient, actor: u64) -> Vec<String> {
    client.send(C_NPC_CONTACT { GameId: actor }).await;
    let menu = client.receive_next::<S_DIALOG>().await;
    menu.Buttons.into_iter().map(|button| button.Text).collect()
}

fn active(db: &Database) -> Vec<i32> {
    let rows = db.lock().quest_journal(1).unwrap();
    rows.iter()
        .filter(|row| !row.completed)
        .map(|row| row.id)
        .collect()
}

fn amount(db: &Database, item: u32) -> u32 {
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    bag.iter()
        .filter(|held| held.template == item)
        .map(|held| held.amount)
        .sum()
}

#[tokio::test]
async fn a_new_level_opens_quests_and_begins_those_that_start_by_themselves() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let visit = r#""Tasks":[{"Id":1,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1}]}]"#;
    let given = r#""StartNpc":{"HuntingZoneId":9,"TemplateId":93},"IsMission":true"#;
    let catalog = world(
        &temp,
        &[
            (
                "quests.json",
                &format!(
                    r#"[
                {{"QuestId":1,"Title":"Later",{given},"MinLevel":2,{visit}}},
                {{"QuestId":2,"Title":"Reapers",{given},"Classes":[8],{visit}}},
                {{"QuestId":3,"Title":"Popori",{given},"Races":[4],{visit}}},
                {{"QuestId":4,"Title":"Beginners",{given},"MaxLevel":1,{visit}}},
                {{"QuestId":5,"Title":"One of two",{given},"RequiredQuestId":90,"RequiredQuestIds":[91],"AnyPrerequisite":true,{visit}}},
                {{"QuestId":6,"Title":"Both",{given},"RequiredQuestId":90,"RequiredQuestIds":[91],{visit}}},
                {{"QuestId":8,"Title":"Festival",{given},"Festival":true,{visit}}},
                {{"QuestId":7,"Title":"Geared",{given},"MinItemLevel":100,{visit}}},
                {{"QuestId":10,"IsMission":true,"StartsItself":true,"MinLevel":2,"StartingItems":[{{"ItemId":77,"Amount":2}}],{visit}}},
                {{"QuestId":11,"IsMission":true,"StartsItself":true,"MinLevel":3,{visit}}},
                {{"QuestId":12,"IsMission":true,"StartsItself":true,"MinLevel":2,"Festival":true,{visit}}},
                {{"QuestId":13,"IsMission":true,"StartsItself":true,"MinLevel":2,"Tasks":[{{"Id":1,"Kind":0}}]}},
                {{"QuestId":14,"IsMission":true,"StartsItself":true,"MinLevel":2,"RequiredQuestId":999999999,{visit}}},
                {{"QuestId":20,"IsMission":false,"Tasks":[{{"Id":1,"NextId":2,"Kind":5,"Objectives":[{{"CollectionId":402,"RequiredCount":1}}]}},{{"Id":2,"Kind":1,"Objectives":[]}}]}},
                {{"QuestId":91,"IsMission":false,{visit}}}]"#
                ),
            ),
            (
                "quest_collections.json",
                r#"[{"TemplateId":402,"Locations":[{"ZoneId":5,"X":16270,"Y":1253,"Z":-4410}]}]"#,
            ),
        ],
    );
    begin(&db, 20, 1, 1);
    begin(&db, 91, 1, 1);
    db.lock()
        .gm_complete_quest(1, 91, &Default::default())
        .unwrap();
    // One gathered plant short of level 2.
    let mut state = db.lock().progression(1).unwrap().unwrap();
    state.exp = 700;
    db.lock().save_progression(1, state).unwrap();

    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let plant = client.receive_next::<S_SPAWN_COLLECTION>().await.GameId;
    let guide = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    assert_eq!(
        offers(&mut client, guide).await,
        ["Accept Beginners", "Accept One of two"]
    );
    let offered = "a festival has to run first";
    assert!(
        !offers(&mut client, guide)
            .await
            .contains(&"Accept Festival".into()),
        "{offered}"
    );
    assert_eq!(active(&db), [20], "nothing begins at level 1");

    client.send(C_COLLECTION_PICKSTART { GameId: plant }).await;
    assert_eq!(client.receive_next::<S_USER_LEVELUP>().await.Level, 2);
    let begun = loop {
        let journal = client.receive_next::<S_QUEST_INFO>().await;
        if let Some(quest) = journal.Quests.iter().find(|quest| quest.Id != 20) {
            break quest.Id;
        }
    };
    assert_eq!(begun, 10);
    assert_eq!(
        offers(&mut client, guide).await,
        ["Accept Later", "Accept One of two"]
    );
    // Not at level 3, no festival runs, one task cannot be done, one was withdrawn.
    assert_eq!(active(&db), [10, 20]);
    assert_eq!(amount(&db, 77), 2, "it hands out its starting items");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn reading_and_using_items_finishes_condition_tasks() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    begin(&db, 30, 1, 1);
    db.lock()
        .exchange(1, &[(900, 1), (901, 3)], 0)
        .unwrap()
        .unwrap();
    let catalog = world(
        &temp,
        &[
            (
                "quests.json",
                r#"[{"QuestId":30,"IsMission":true,"Tasks":[
                {"Id":1,"NextId":2,"Kind":14,"Objectives":[{"ItemId":900,"RequiredCount":1}]},
                {"Id":2,"NextId":3,"Kind":14,"Objectives":[{"ItemId":901,"RequiredCount":2}]},
                {"Id":3,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}]}]"#,
            ),
            (
                "item_use.json",
                r#"[{"TemplateId":900,"Category":"document","CombatItemType":"DOCUMENT"},
                    {"TemplateId":901,"Category":"quest","CombatItemType":"DISPOSAL","LinkSkillId":9601003}]"#,
            ),
            (
                "villager_dialogues.json",
                r#"[{"HuntingZoneId":0,"TemplateId":900,"TextId":1}]"#,
            ),
        ],
    );
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let using = |item| C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: item,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    let step = |db: &Database| {
        let rows = db.lock().quest_journal(1).unwrap();
        (rows[0].step, rows[0].progress)
    };
    // Its turn has not come yet.
    client.send(using(901)).await;
    client.frames_so_far().await;
    assert_eq!((step(&db), amount(&db, 901)), ((1, 0), 3));

    client.send(using(900)).await;
    assert_eq!(client.receive_next::<S_DIALOG>().await.TextId, 1);
    let journal = next_quest_snapshot(&mut client).await;
    assert_eq!((journal.Quests[0].Id, journal.Quests[0].Step), (30, 2));
    assert_eq!(amount(&db, 900), 1, "a letter stays");

    client.send(using(901)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    client.receive_next::<S_UPDATE_QUEST>().await;
    assert_eq!((step(&db), amount(&db, 901)), ((2, 1), 2));
    client.send(using(901)).await;
    assert_eq!(next_quest_snapshot(&mut client).await.Quests[0].Step, 3);
    assert_eq!(amount(&db, 901), 1, "every use takes one");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_delivery_can_ask_for_something_the_player_has_to_make() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    begin(&db, 40, 1, 1);
    db.lock().exchange(1, &[(5077, 1)], 0).unwrap().unwrap();
    let catalog = world(
        &temp,
        &[(
            "quests.json",
            r#"[{"QuestId":40,"IsMission":true,"Tasks":[
            {"Id":1,"NextId":2,"Kind":7,"ConsumedItems":[{"ItemId":5075,"Amount":1}],
             "Objectives":[{"ItemId":5075,"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}],
             "Crafts":[{"Tool":5077,"Materials":[{"ItemId":5076,"Amount":1}],
                        "Result":{"ItemId":5075,"Amount":1},"DurationMs":60,"Social":0}]},
            {"Id":2,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}]}]"#,
        )],
    );
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let make = C_USE_ITEM {
        OwnerId: player_game_id(1),
        ItemId: 5077,
        ..Default::default()
    };
    // The ledger to decode is missing.
    client.send(make.clone()).await;
    client.frames_so_far().await;
    assert_eq!((amount(&db, 5077), amount(&db, 5075)), (1, 0));

    db.lock().exchange(1, &[(5076, 1)], 0).unwrap().unwrap();
    client.send(make).await;
    let bar = client.receive_next::<S_START_PRODUCE>().await;
    assert_eq!(bar.DurationMs, 60);
    let bag = client.receive_next::<S_ITEMLIST>().await;
    assert_eq!(
        bag.Items.iter().map(|item| item.Id).collect::<Vec<_>>(),
        [5075],
        "cipher and ledger are used up"
    );
    assert_eq!(db.lock().quest_journal(1).unwrap()[0].step, 1);
    drop(client);
    server.await.unwrap();
}

/// The quest NPCs of the two scenes below, as `npcs.tsv` and `spawns.tsv`.
fn placed(row: &str, npc: (u16, u32)) -> [(&'static str, String); 2] {
    [
        (
            "npcs.tsv",
            format!(
                "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\t\
                 appear_quest_id\tappear_quest_task_id\thide_quest_id\thide_quest_task_id\n{row}\n"
            ),
        ),
        (
            "spawns.tsv",
            format!(
                "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n5\t{}\t{}\t16300.0\t1253.0\t-4410.0\n",
                npc.0, npc.1
            ),
        ),
    ]
}

#[tokio::test]
async fn a_device_marks_the_player_and_finishes_the_task() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    begin(&db, 604, 3, 1);
    let [npcs, spawns] = placed(
        "420\t4000\t611410\t26\t13038\t1\t0\tDevice\t0\t0\t0\t0",
        (420, 4000),
    );
    let catalog = world(
        &temp,
        &[
            (npcs.0, &npcs.1),
            (spawns.0, &spawns.1),
            (
                "quests.json",
                r#"[{"QuestId":604,"IsMission":true,"Tasks":[
                {"Id":3,"NextId":4,"Kind":19,"Objectives":[{"Targets":[{"HuntingZoneId":420,"TemplateId":4000}],"RequiredCount":1,"AbnormalityId":70455}]},
                {"Id":4,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}]}]"#,
            ),
            (
                "abnormalities.json",
                r#"[{"Id":70455,"DurationMs":1500},{"Id":70456,"DurationMs":1500}]"#,
            ),
            (
                "npc_skills.json",
                r#"[{"HuntingZoneId":420,"TemplateId":4000,"Skills":[{"SkillId":1301,"DurationMs":1033,
                "HitDelayMs":250,"AttackRange":100.0,"TotalAtk":0.0,"MotionOnly":true,
                "TargetAbnormalities":[{"DelayMs":10,"AbnormalityId":70455}],
                "Impacts":[{"DelayMs":10,"Areas":[{"Radius":1500.0,"Angle":360.0}]}]}]}]"#,
            ),
        ],
    );
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mark = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((mark.Id, mark.Target), (70455, player_game_id(1)));
    let journal = next_quest_snapshot(&mut client).await;
    assert_eq!((journal.Quests[0].Id, journal.Quests[0].Step), (604, 4));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn an_active_visit_shows_and_opens_whoever_it_names() {
    // The NPC left with quest 50 and is no villager, only quest 51 still sends the player there.
    for (quest, shown) in [(51, true), (52, false)] {
        let temp = tempfile::tempdir().unwrap();
        let db = empty_inventory_fixture(&temp.path().join("test.db"));
        begin(&db, 50, 1, 1);
        db.lock()
            .gm_complete_quest(1, 50, &Default::default())
            .unwrap();
        begin(&db, quest, 1, 1);
        let [npcs, spawns] = placed(
            "191\t1601\t630100\t64\t1000\t1\t0\tWeapon\t0\t0\t50\t0",
            (191, 1601),
        );
        let visit = |npc: &str| {
            format!(
                r#""IsMission":true,"Tasks":[{{"Id":1,"Kind":1,"Objectives":[{{"Targets":[{npc}],"RequiredCount":1}}]}}]"#
            )
        };
        let (weapon, other) = (
            visit(r#"{"HuntingZoneId":191,"TemplateId":1601}"#),
            visit(r#"{"HuntingZoneId":9,"TemplateId":94}"#),
        );
        let quests = format!(
            r#"[{{"QuestId":50,{other}}},{{"QuestId":51,{weapon}}},{{"QuestId":52,{other}}}]"#
        );
        let catalog = world(
            &temp,
            &[
                (npcs.0, &npcs.1),
                (spawns.0, &spawns.1),
                ("quests.json", &quests),
            ],
        );
        let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
        let mut client = TestClient::connect(address, "first", 1).await;
        let frames = client.frames_so_far().await;
        let weapon = frames
            .iter()
            .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_NPC)
            .map(|frame| S_SPAWN_NPC::decode(frame).unwrap())
            .find(|npc| npc.TemplateId == 1601);
        assert_eq!(weapon.is_some(), shown, "quest {quest}");
        if let Some(weapon) = weapon {
            client
                .send(C_NPC_CONTACT {
                    GameId: weapon.GameId,
                })
                .await;
            client.receive_next::<S_DIALOG>().await;
            assert_eq!(db.lock().quest_journal(1).unwrap()[1].step, 0);
        }
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_new_reaper_enters_its_own_story_with_the_movie() {
    let temp = tempfile::tempdir().unwrap();
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":8701,"IsMission":true,"MinLevel":50,"Classes":[8],"StartsItself":true,"Tasks":[
            {"Id":1,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":87,"TemplateId":1004}],"RequiredCount":1}]}]},
           {"QuestId":302,"IsMission":true,"MinLevel":16,"StartsItself":true,"Tasks":[
            {"Id":1,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}]},
           {"QuestId":59901,"IsMission":true,"MinLevel":1,"StartsItself":true,"Tasks":[
            {"Id":1,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let store = Store::open(&temp.path().join("test.db")).unwrap();
    let db: Database = Arc::new(Mutex::new(store));
    let request = C_CREATE_USER {
        Name: "Alice".into(),
        Class: 8,
        Race: 4,
        Gender: 1,
        ..Default::default()
    };
    assert!(db.lock().create("first", &request).unwrap());
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 2).await;
    let mut alice = TestClient::select(address, "first", 1).await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    assert_eq!(alice.receive_next::<S_PLAY_MOVIE>().await.Movie, 2000);
    let journal = alice.receive_next::<S_QUEST_INFO>().await;
    let shown: Vec<_> = journal.Quests.iter().map(|quest| quest.Id).collect();
    assert_eq!(shown, [8701], "the earlier story is behind it");
    drop(alice);
    // A Reaper of an old save has no rows for it. It does not begin all the same.
    for quest in [302, 59901] {
        assert!(db.lock().gm_clear_quest(1, quest).unwrap());
    }
    let mut alice = TestClient::select(address, "first", 1).await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let journal = alice.receive_next::<S_QUEST_INFO>().await;
    let shown: Vec<_> = journal.Quests.iter().map(|quest| quest.Id).collect();
    assert_eq!(shown, [8701], "nor in an old save");
    drop(alice);
    server.await.unwrap();
}

/// Quests nobody asked for: which come, what they bring, and that an abandoned one keeps away.
#[tokio::test]
async fn an_abandoned_quest_stays_away_and_its_present_comes_only_once() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let visit = |more: &str| {
        format!(
            r#""Tasks":[{{"Id":1,"Kind":1,{more}"Objectives":[{{"Targets":[{{"HuntingZoneId":9,"TemplateId":94}}],"RequiredCount":1}}]}}]"#
        )
    };
    let (plain, taking) = (
        visit(""),
        visit(r#""ConsumedItems":[{"ItemId":79,"Amount":1}],"#),
    );
    let by_itself = r#""IsMission":true,"StartsItself":true"#;
    let catalog = world(
        &temp,
        &[
            (
                "quests.json",
                &format!(
                    r#"[
                {{"QuestId":40,{by_itself},"StartNpc":{{"HuntingZoneId":9,"TemplateId":95}},{plain}}},
                {{"QuestId":41,{by_itself},"StartNpc":{{"HuntingZoneId":9,"TemplateId":96}},{plain}}},
                {{"QuestId":42,{by_itself},"Tasks":[{{"Id":1,"Kind":19,"Objectives":[{{"Targets":[{{"HuntingZoneId":9,"TemplateId":95}}],"AbnormalityId":7,"RequiredCount":1}}]}}]}},
                {{"QuestId":43,{by_itself},"StartingItems":[{{"ItemId":78,"Amount":10}},{{"ItemId":79,"Amount":1}}],{taking}}},
                {{"QuestId":44,{by_itself},"MinLevel":2,{plain}}}]"#
                ),
            ),
            (
                "npcs.tsv",
                "zone\ttemplate\tshape\tlevel\thp\tscale\tvillager\tname\n\
                 9\t95\t100\t1\t5000\t1.0\t1\tGiver\n9\t96\t100\t1\t5000\t1.0\t1\tNobody\n",
            ),
            (
                "spawns.tsv",
                "continent\tzone\ttemplate\tx\ty\tz\n5\t9\t95\t90000.0\t1253.0\t-4410.0\n",
            ),
        ],
    );
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // The giver of 40 stands there, nobody does for 41, and no monster gives the mark of 42.
    assert_eq!(active(&db), [40, 41, 43]);
    assert_eq!((amount(&db, 78), amount(&db, 79)), (10, 1));
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    let bound = |item| {
        bag.iter()
            .any(|held| held.template == item && held.soulbound)
    };
    assert!(bound(79) && !bound(78), "what comes back is bound");

    client
        .send(C_CANCEL_QUEST {
            Quests: vec![QuestCancelEntry { QuestId: 43 }],
        })
        .await;
    assert_eq!(client.receive_next::<S_DELETE_QUEST>().await.Id, 43);
    db.lock().exchange(1, &[(78, -10), (79, -1)], 0).unwrap();
    gm::run(&mut client, "/@level 2").await;
    client.frames_so_far().await;
    assert_eq!(active(&db), [40, 41, 44], "not back with the new level");
    drop(client);

    let client = TestClient::connect(address, "first", 1).await;
    assert_eq!(active(&db), [40, 41, 43, 44]);
    assert_eq!((amount(&db, 78), amount(&db, 79)), (0, 1));
    drop(client);
    server.await.unwrap();
}

/// The hunt was over before its item was handed out: the delivery has it at the next login.
#[tokio::test]
async fn an_item_the_quest_gave_before_comes_back_for_the_task_that_takes_it() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    begin(&db, 50, 3, 1);
    let catalog = world(
        &temp,
        &[(
            "quests.json",
            r#"[{"QuestId":50,"IsMission":true,"Tasks":[
                {"Id":1,"NextId":2,"Kind":1,"GrantedItems":[{"ItemId":80,"Amount":3}],"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1}]},
                {"Id":2,"NextId":3,"Kind":1,"ConsumedItems":[{"ItemId":80,"Amount":1}],"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1}]},
                {"Id":3,"Kind":1,"ConsumedItems":[{"ItemId":80,"Amount":5},{"ItemId":81,"Amount":1}],"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1}]}]}]"#,
        )],
    );
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.frames_so_far().await;
    // Not more than the quest gave, and nothing it never gave.
    assert_eq!((amount(&db, 80), amount(&db, 81)), (2, 0));
    drop(client);
    server.await.unwrap();
}

/// Thirty ordinary quests fill the journal: the next mission begins all the same, others wait, and
/// the player is told so.
#[tokio::test]
async fn a_full_journal_never_stops_the_main_story() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let tasks = |npc: u32| {
        format!(
            r#""Tasks":[{{"Id":1,"Kind":1,"Objectives":[
                {{"Targets":[{{"HuntingZoneId":9,"TemplateId":{npc}}}],"RequiredCount":1}}]}}]"#
        )
    };
    let elsewhere = tasks(94);
    let mut quests: Vec<_> = (101..=130)
        .map(|id| {
            format!(r#"{{"QuestId":{id},"IsMission":false,"FillsJournal":true,{elsewhere}}}"#)
        })
        .collect();
    quests.push(format!(r#"{{"QuestId":1,"IsMission":true,{}}}"#, tasks(93)));
    for (id, mission, before) in [(2, true, 1), (3, false, 1), (4, true, 2)] {
        quests.push(format!(
            r#"{{"QuestId":{id},"IsMission":{mission},"FillsJournal":{},"RequiredQuestId":{before},{elsewhere}}}"#,
            !mission
        ));
    }
    let catalog = world(
        &temp,
        &[("quests.json", &format!("[{}]", quests.join(",")))],
    );
    for id in (101..=130).chain([1]) {
        begin(&db, id, 1, 1);
    }

    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let guide = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    client.send(C_NPC_CONTACT { GameId: guide }).await;
    let full = format!(
        "@{}",
        tera_protocol::sysmsg::id("SMT_QUEST_COUNT_MAX").unwrap()
    );
    let mut told = false;
    while !told {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_DIALOG => {
                let page = S_DIALOG::decode(&packet).unwrap();
                let next = C_DIALOG {
                    Id: page.Id,
                    Index: page.Buttons[0].Index,
                    ..Default::default()
                };
                client.send(next).await;
            }
            opcode::S_SYSTEM_MESSAGE => {
                told = S_SYSTEM_MESSAGE::decode(&packet).unwrap().Message == full;
            }
            _ => {}
        }
    }
    let running = active(&db);
    assert!(running.contains(&2) && !running.contains(&1), "{running:?}");
    assert!(!running.contains(&3) && !running.contains(&4));
    drop(client);
    server.await.unwrap();
}

/// A character that never took them gets all quests that begin by themselves at one login. They
/// come as one journal, and nobody greets them one by one. A giver has nothing more to hand out
/// once thirty ordinary quests run.
#[tokio::test]
async fn many_quests_begin_as_one_journal_and_thirty_fill_it() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let elsewhere = r#""Tasks":[{"Id":1,"Kind":1,"Objectives":[
        {"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1}]}]"#;
    let giver = r#""StartNpc":{"HuntingZoneId":9,"TemplateId":93}"#;
    let mut quests: Vec<_> = (201..=207)
        .map(|id| {
            format!(
                r#"{{"QuestId":{id},"IsMission":false,"FillsJournal":true,"StartsItself":true,{giver},{elsewhere}}}"#
            )
        })
        .collect();
    quests.extend((301..=322).map(|id| {
        format!(r#"{{"QuestId":{id},"IsMission":false,"FillsJournal":true,{elsewhere}}}"#)
    }));
    for id in [401, 402] {
        quests.push(format!(
            r#"{{"QuestId":{id},"Title":"Offer {id}","IsMission":false,"FillsJournal":true,{giver},{elsewhere}}}"#
        ));
    }
    let catalog = world(
        &temp,
        &[("quests.json", &format!("[{}]", quests.join(",")))],
    );
    for id in 301..=322 {
        begin(&db, id, 1, 1);
    }
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(client.journal.Quests.len(), 29);
    let frames = client.frames_so_far().await;
    let greeted = [opcode::S_QUEST_INFO, opcode::S_UPDATE_QUEST];
    assert!(
        frames
            .iter()
            .all(|frame| !greeted.contains(&field_u16(frame, 2).unwrap()))
    );
    let guide = frames
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_NPC)
        .map(|frame| S_SPAWN_NPC::decode(frame).unwrap().GameId)
        .next()
        .unwrap();
    // The thirtieth is the last one the giver hands out.
    let full = format!(
        "@{}",
        tera_protocol::sysmsg::id("SMT_QUEST_COUNT_MAX").unwrap()
    );
    for (quest, taken) in [(401, true), (402, false)] {
        client.send(C_NPC_CONTACT { GameId: guide }).await;
        let mut told = false;
        while !told && !active(&db).contains(&quest) {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_DIALOG => {
                    let page = S_DIALOG::decode(&packet).unwrap();
                    let next = C_DIALOG {
                        Id: page.Id,
                        Index: page.Buttons[0].Index,
                        ..Default::default()
                    };
                    client.send(next).await;
                }
                opcode::S_SYSTEM_MESSAGE => {
                    told = S_SYSTEM_MESSAGE::decode(&packet).unwrap().Message == full;
                }
                _ => {}
            }
        }
        assert_eq!((active(&db).contains(&quest), told), (taken, !taken));
        client.frames_so_far().await;
    }
    drop(client);
    server.await.unwrap();
}

/// The first hours: the first quest is in the journal before the new player talks to anybody, also
/// when the connection breaks while the first map loads or right after, and after a new login.
#[tokio::test]
async fn a_new_player_has_the_first_quest_at_every_login() {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "quests.json",
        r#"[{"QuestId":59901,"IsMission":true,"MinLevel":1,"StartsItself":true,
            "StartNpc":{"HuntingZoneId":599,"TemplateId":121},"Tasks":[
            {"Id":1,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":121}],"RequiredCount":1}]}]}]"#,
    );
    write(
        "npcs.tsv",
        "zone\ttemplate\tshape\tlevel\thp\tscale\tvillager\tname\n599\t121\t100\t1\t5000\t1.0\t1\tGlennock\n",
    );
    write(
        "spawns.tsv",
        "continent\tzone\ttemplate\tx\ty\tz\n5\t599\t121\t17196.0\t1537.0\t-4442.0\n",
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let store = Store::open(&temp.path().join("test.db")).unwrap();
    let db: Database = Arc::new(Mutex::new(store));
    let request = C_CREATE_USER {
        Name: "Alice".into(),
        Class: 3,
        ..Default::default()
    };
    assert!(db.lock().create("first", &request).unwrap());
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 4).await;
    let loaded = || frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    // While the first map loads.
    drop(TestClient::select(address, "first", 1).await);
    // The map is there, but the client is gone before it reads anything.
    let mut alice = TestClient::select(address, "first", 1).await;
    alice.write(loaded()).await;
    drop(alice);
    for login in 0..2 {
        let mut alice = TestClient::select(address, "first", 1).await;
        alice.write(loaded()).await;
        let journal = alice.receive_next::<S_QUEST_INFO>().await;
        let shown: Vec<_> = journal
            .Quests
            .iter()
            .map(|quest| (quest.Id, quest.Step))
            .collect();
        assert_eq!(shown, [(59901, 1)], "login {login}");
        assert_eq!(active(&db), [59901]);
        drop(alice);
    }
    server.await.unwrap();
}
