// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use tera_database::Container;

#[tokio::test]
async fn reaching_movie_task_plays_it_and_recovers_the_quest_starting_item() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59912,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(temp.path().join("quests.json"), r#"[{
        "QuestId":59912,"IsMission":true,"StartingItems":[{"ItemId":81258,"Amount":1}],
        "Tasks":[{"Id":1,"NextId":2,"Kind":8,"Objectives":[{"TerritoryId":8,"RequiredCount":1}],
          "Area":{"ZoneId":5,"TerritoryId":8,"MinZ":-4500,"MaxZ":-4300,
          "Fence":[{"X":16400,"Y":1200},{"X":16600,"Y":1200},{"X":16600,"Y":1300},{"X":16400,"Y":1300}]}},
         {"Id":2,"NextId":3,"Kind":9,"MovieId":3003},
         {"Id":3,"Kind":6,"Objectives":[{"ItemId":81258,"RequiredCount":1}]}]
    }]"#).unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    move_to(&mut client, 16500.0).await;
    assert_eq!(client.receive_next::<S_PLAY_MOVIE>().await.Movie, 3003);
    client
        .send(C_END_MOVIE {
            Movie: 3003,
            ..Default::default()
        })
        .await;
    let recovered = client.receive_next::<S_ITEMLIST>().await;
    assert_eq!(
        (recovered.Items[0].Id, recovered.Items[0].Amount),
        (81258, 1)
    );
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let changed = client.receive::<S_INVEN_CHANGEDSLOT>().await;
    assert_eq!(changed.Pocket, 0);
    assert_eq!(changed.Slots, [ChangedSlot { Slot: 0 }]);
    client
        .send(C_END_MOVIE {
            Movie: 3003,
            ..Default::default()
        })
        .await;
    ping(&mut client).await;
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    assert_eq!((bag[0].template, bag[0].amount), (81258, 1));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn territory_quests_start_on_entry_and_credit_only_new_crossings() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let area = |territory, x1, x2| {
        format!(
            r#"{{
        "ZoneId":5,"TerritoryId":{territory},"MinZ":-4450,"MaxZ":-4350,
        "Fence":[{{"X":{x1},"Y":1200}},{{"X":{x1},"Y":1300}},{{"X":{x2},"Y":1300}},{{"X":{x2},"Y":1200}}]
    }}"#
        )
    };
    let start = area(1, 16200, 16300);
    let first = area(2, 16400, 16600);
    let last = area(3, 16700, 16900);
    let quests = format!(
        r#"[{{
        "QuestId": 1001, "IsMission": true, "StartArea": {start}, "AutoComplete": true,
        "Tasks": [
            {{"Id":1,"NextId":2,"Kind":8,"Objectives":[{{"TerritoryId":2,"RequiredCount":2}}],
              "Area":{first},"GrantedItems":[{{"ItemId":500,"Amount":2}}]}},
            {{"Id":2,"Kind":8,"Objectives":[{{"TerritoryId":3,"RequiredCount":1}}],"Area":{last},
              "ConsumedItems":[{{"ItemId":500,"Amount":1}}],"GrantedItems":[{{"ItemId":501,"Amount":1}}]}}
        ]
    }}, {{
        "QuestId":1002,"IsMission":true,"RequiredQuestId":1001,"StartArea":{start},
        "Tasks":[{{"Id":1,"Kind":8,"Objectives":[{{"TerritoryId":1,"RequiredCount":1}}],"Area":{start}}}]
    }}, {{
        "QuestId":1003,"IsMission":false,"RequiresExplicitStart":true,"StartArea":{start},
        "Tasks":[{{"Id":1,"Kind":8,"Objectives":[{{"TerritoryId":1,"RequiredCount":1}}],"Area":{start}}}]
    }}]"#
    );
    std::fs::write(temp.path().join("quests.json"), quests).unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(client.journal.Quests.len(), 1);
    assert_eq!(client.journal.Quests[0].Id, 1001);
    assert_eq!(client.journal.Quests[0].Goals[0].Count, 0);

    move_to(&mut client, 16500.0).await;
    // The first crossing only counts.
    let update = client.receive_next::<S_UPDATE_QUEST>().await;
    assert_eq!((update.Id, update.Goals[0].Count), (1001, 1));
    move_to(&mut client, 16540.0).await;
    ping(&mut client).await;
    move_to(&mut client, 16260.0).await;
    move_to(&mut client, 16500.0).await;
    let row = next_quest_snapshot(&mut client).await.Quests.remove(0);
    assert_eq!((row.Step, row.Goals[0].Count), (2, 0));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let reward = client.receive::<S_ITEMLIST>().await.Items.remove(0);
    assert_eq!((reward.Id, reward.Amount), (500, 2));
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client
        .write(frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap())
        .await;
    client.expect(opcode::S_PREPARE_RETURN_TO_LOBBY).await;
    client.expect(opcode::S_RETURN_TO_LOBBY).await;
    drop(client);

    let mut client = TestClient::connect(address, "first", 1).await;
    assert_eq!(client.journal.Quests[0].Step, 2);
    move_to(&mut client, 16800.0).await;
    // The mission completes on its own: it leaves the tracker and joins the mission list.
    assert_eq!(client.receive_next::<S_DELETE_QUEST>().await.Id, 1001);
    assert_eq!(
        client.receive::<S_COMPLETED_MISSION_INFO>().await.Missions[0].QuestId,
        1001
    );
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(
        bag.Items
            .iter()
            .map(|item| (item.Id, item.Amount))
            .collect::<Vec<_>>(),
        [(500, 1), (501, 1)]
    );
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    move_to(&mut client, 16260.0).await;
    let follow_up = next_quest_snapshot(&mut client).await.Quests.remove(0);
    assert_eq!((follow_up.Id, follow_up.Goals[0].Count), (1002, 1));
    move_to(&mut client, 16800.0).await;
    ping(&mut client).await;
    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let journal = store.quest_journal(1).unwrap();
    assert_eq!(journal.len(), 2);
    assert_eq!((journal[0].step, journal[0].target_count), (0, 1));
    assert!(journal[0].completed);
    assert_eq!(
        (journal[1].id, journal[1].step, journal[1].completed),
        (1002, 0, false)
    );
    assert_eq!(store.quest_completion_times(1).unwrap().len(), 1);
    assert_eq!(store.items(1, Container::Inventory).unwrap()[0].amount, 1);
}

#[tokio::test]
async fn single_entry_territory_task_advances_when_already_inside() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let area = r#"{
        "ZoneId":5,"TerritoryId":59900659,"MinZ":-4450,"MaxZ":-4350,
        "Fence":[{"X":16100,"Y":1100},{"X":16100,"Y":1400},{"X":16400,"Y":1400},{"X":16400,"Y":1100}]
    }"#;
    let quests = format!(
        r#"[{{
        "QuestId": 59912, "IsMission": true,
        "Tasks": [
            {{"Id":1,"NextId":2,"Kind":8,"Objectives":[{{"TerritoryId":59900659,"RequiredCount":1}}],"Area":{area}}},
            {{"Id":2,"Kind":1,"Objectives":[{{"Targets":[{{"HuntingZoneId":599,"TemplateId":148}}],"RequiredCount":1}}]}}
        ]
    }}]"#
    );
    std::fs::write(temp.path().join("quests.json"), quests).unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    // Character connects at (16250, 1250, -4400) before the territory task is active,
    // then becomes active on step 1 while already inside territory 59900659.
    let mut client = TestClient::connect(address, "first", 1).await;
    {
        let mut store = Store::open(&path).unwrap();
        store
            .accept_quest(
                1,
                tera_database::QuestStart {
                    id: 59912,
                    step: 1,
                    target_count: 1,
                },
            )
            .unwrap();
    }
    // Moving while already inside territory 59900659 advances step 1 -> 2 without leaving first.
    move_to(&mut client, 16270.0).await;
    let row = next_quest_snapshot(&mut client).await.Quests.remove(0);
    assert_eq!((row.Id, row.Step), (59912, 2));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn quest_dialogs_reconcile_markers_offer_visit_turn_in_and_chain_follow_ups() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let quests = r#"[
        {
            "QuestId": 2001,
            "IsMission": true,
            "Title": "Meet#Guide",
            "StartNpc": {"HuntingZoneId": 9, "TemplateId": 93},
            "OfferTextId": 200101,
            "Rewards": [{
                "Exp": 900,
                "Money": 250,
                "Items": [
                    {"ItemId": 500, "Amount": 1, "CharacterClass": 0},
                    {"ItemId": 501, "Amount": 1, "CharacterClass": 4}
                ]
            }],
            "Tasks": [
                {
                    "Id": 1,
                    "NextId": 2,
                    "Kind": 1,
                    "DialogTextId": 200102,
                    "CompleteButton": "Right. Okay.",
                    "Objectives": [{
                        "Targets": [{"HuntingZoneId": 9, "TemplateId": 94}],
                        "RequiredCount": 1
                    }]
                },
                {
                    "Id": 2,
                    "Kind": 1,
                    "DialogTextId": 200103,
                    "Objectives": [{
                        "Targets": [{"HuntingZoneId": 9, "TemplateId": 93}],
                        "RequiredCount": 1
                    }]
                }
            ]
        },
        {
            "QuestId": 2002,
            "IsMission": true,
            "Title": "Next Step",
            "RequiredQuestId": 2001,
            "Tasks": [
                {
                    "Id": 1,
                    "Kind": 1,
                    "Objectives": [{
                        "Targets": [{"HuntingZoneId": 9, "TemplateId": 94}],
                        "RequiredCount": 1
                    }]
                }
            ]
        },
        {
            "QuestId": 2003,
            "IsMission": false,
            "Title": "Follow Up",
            "RequiredQuestId": 2001,
            "StartNpc": {"HuntingZoneId": 9, "TemplateId": 93},
            "OfferTextId": 200301,
            "Tasks": [
                {
                    "Id": 1,
                    "Kind": 1,
                    "Objectives": [{
                        "Targets": [{"HuntingZoneId": 9, "TemplateId": 94}],
                        "RequiredCount": 1
                    }]
                }
            ]
        }
    ]"#;
    std::fs::write(temp.path().join("quests.json"), quests).unwrap();
    let rules_path = temp.path().join("gameplay.json");
    std::fs::write(
        &rules_path,
        r#"{"QuestActors":[
            {
                "Name": "Quest Giver",
                "Template": {"HuntingZoneId": 9, "TemplateId": 93},
                "Position": {"ZoneId": 5, "X": 16260, "Y": 1253, "Z": -4410},
                "Radius": 350,
                "DialogueTextId": 9300,
                "Services": ["Banker", "SkillTrainer"]
            },
            {
                "Name": "Scout",
                "Template": {"HuntingZoneId": 9, "TemplateId": 94},
                "Position": {"ZoneId": 5, "X": 16300, "Y": 1253, "Z": -4410},
                "Radius": 350
            }
        ]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules_path).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Initial spawn: Quest Giver has available mission marker (13); Scout has no marker (0).
    let giver = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!((giver.TemplateId, giver.QuestInfo), (93, 13));
    let marker = client.receive::<S_QUEST_VILLAGER_INFO>().await;
    assert_eq!((marker.GameId, marker.Marker), (giver.GameId, 13));
    let scout = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!((scout.TemplateId, scout.QuestInfo), (94, 0));
    let world_villagers = client.receive::<S_WORLD_QUEST_VILLAGER_INFO>().await;
    assert_eq!(world_villagers.Npcs.len(), 1);
    assert_eq!(world_villagers.Npcs[0].Template, 93);

    // NPC contact opens the menu. Choosing the quest displays the offer and its rewards.
    client
        .send(C_NPC_CONTACT {
            GameId: giver.GameId,
        })
        .await;
    let menu = client.receive::<S_DIALOG>().await;
    assert_eq!((menu.Type, menu.Key1), (1, 93));
    assert_eq!(menu.Buttons[0].Text, "Meet Guide");
    assert_eq!(menu.Buttons[1].Text, "Open Bank");
    assert_eq!(menu.Buttons[2].Text, "Tactics & Skills");
    assert!(menu.QuestRewards.is_empty());
    client
        .send(C_DIALOG {
            Id: menu.Id,
            Index: menu.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let offer = client.receive::<S_DIALOG>().await;
    assert_eq!((offer.Type, offer.Key1, offer.TextId), (2, 2001, 200101));
    // One Accept bar with the interaction key, no Goodbye.
    assert_eq!(offer.Buttons.len(), 1);
    assert_eq!(
        (offer.Buttons[0].Text.as_str(), offer.Buttons[0].Type),
        ("Accept", 5)
    );
    assert_eq!(offer.QuestRewards.len(), 1);
    assert_eq!(
        offer.QuestRewards[0]
            .Items
            .iter()
            .map(|item| (item.Id, item.Amount))
            .collect::<Vec<_>>(),
        [(500, 1)]
    );

    // Accept quest 2001: giver marker clears (0), scout marker becomes active mission (11).
    client
        .send(C_DIALOG {
            Id: offer.Id,
            Index: offer.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let accepted = next_quest_snapshot(&mut client).await;
    assert_eq!((accepted.Quests[0].Id, accepted.Quests[0].Step), (2001, 1));
    assert_eq!(client.receive::<S_QUEST_VILLAGER_INFO>().await.Marker, 0);
    let scout_active = client.receive::<S_QUEST_VILLAGER_INFO>().await;
    assert_eq!(
        (scout_active.GameId, scout_active.Marker),
        (scout.GameId, 11)
    );
    client.expect(opcode::S_DIALOG_CLOSE).await;

    // Contact Scout: the menu lists the quest conversation. Picking it only opens the
    // conversation; the visit counts when the player confirms it (issue #19).
    client
        .send(C_NPC_CONTACT {
            GameId: scout.GameId,
        })
        .await;
    let scout_menu = client.receive::<S_DIALOG>().await;
    assert_eq!((scout_menu.Type, scout_menu.Key1), (1, 94));
    // The in-progress mission entry (type 16) is the only button.
    assert_eq!(scout_menu.Buttons.len(), 1);
    assert_eq!(
        (
            scout_menu.Buttons[0].Text.as_str(),
            scout_menu.Buttons[0].Type
        ),
        ("Meet Guide", 16)
    );
    // Quest entries carry the quest ID as their button ID; an answer naming it is accepted.
    assert_eq!(scout_menu.Buttons[0].Id, 2001);
    client
        .send(C_DIALOG {
            Id: scout_menu.Id,
            Index: scout_menu.Buttons[0].Id,
            ..Default::default()
        })
        .await;
    let story = client.receive::<S_DIALOG>().await;
    assert_eq!(
        (story.Type, story.QuestTaskId, story.TextId),
        (3, 1, 200102)
    );
    assert_eq!(story.Buttons[0].Text, "Right. Okay.");
    assert!(story.QuestRewards.is_empty());
    let store = Store::open(&path).unwrap();
    assert_eq!(store.quest_journal(1).unwrap()[0].step, 1);

    // Confirming credits task 1, advances to task 2, sets the giver active (11), clears the
    // scout marker and closes the conversation.
    client
        .send(C_DIALOG {
            Id: story.Id,
            Index: story.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let after_visit = next_quest_snapshot(&mut client).await;
    assert_eq!(after_visit.Quests[0].Step, 2);
    let giver_active = client.receive::<S_QUEST_VILLAGER_INFO>().await;
    assert_eq!(
        (giver_active.GameId, giver_active.Marker),
        (giver.GameId, 11)
    );
    let scout_clear = client.receive::<S_QUEST_VILLAGER_INFO>().await;
    assert_eq!((scout_clear.GameId, scout_clear.Marker), (scout.GameId, 0));
    client.expect(opcode::S_DIALOG_CLOSE).await;

    // Contact Quest Giver and pick the quest: the final conversation shows the rewards and one
    // completion bar, still without progress until it is pressed.
    client
        .send(C_NPC_CONTACT {
            GameId: giver.GameId,
        })
        .await;
    let giver_menu = client.receive::<S_DIALOG>().await;
    assert_eq!(
        giver_menu
            .Buttons
            .iter()
            .map(|button| button.Text.as_str())
            .collect::<Vec<_>>(),
        ["Meet Guide", "Open Bank", "Tactics & Skills"]
    );
    client
        .send(C_DIALOG {
            Id: giver_menu.Id,
            Index: giver_menu.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let turnin = client.receive::<S_DIALOG>().await;
    assert_eq!(
        (turnin.Type, turnin.QuestTaskId, turnin.TextId),
        (3, 2, 200103)
    );
    // One completion bar, as the historical conversations send it.
    assert_eq!(turnin.Buttons.len(), 1);
    assert_eq!(
        (turnin.Buttons[0].Text.as_str(), turnin.Buttons[0].Type),
        ("Complete Meet Guide", 5)
    );
    assert_eq!(turnin.QuestRewards.len(), 1);
    assert_eq!(store.quest_journal(1).unwrap()[0].step, 2);

    // Pressing it credits task 2 (step 0, giver turn-in marker 2) and turns the quest in.
    client
        .send(C_DIALOG {
            Id: turnin.Id,
            Index: turnin.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let ready = next_quest_snapshot(&mut client).await;
    assert_eq!(ready.Quests[0].Step, 2);
    let giver_turnin = client.receive::<S_QUEST_VILLAGER_INFO>().await;
    assert_eq!(
        (giver_turnin.GameId, giver_turnin.Marker),
        (giver.GameId, 2)
    );

    // Turn in quest 2001: awards XP/gold/item 500, levels up to 2, auto-chains 2002, reconciles markers.
    let done = client.receive::<S_DELETE_QUEST>().await;
    assert_eq!((done.Id, done.DbId, done.Cancelled), (2001, 2001, false));
    assert_eq!(done.CompensationType, 1);
    let levelup = client.receive::<S_USER_LEVELUP>().await;
    assert_eq!(levelup.Level, 2);
    client.expect(opcode::S_PLAYER_STAT_UPDATE).await;
    let exp = client.receive::<S_PLAYER_CHANGE_EXP>().await;
    let level1_next = tera_assets::exp_to_next(1).unwrap();
    let expected_level2_exp = 900 - level1_next;
    assert_eq!(exp.GainedTotalExp, 900);
    assert_eq!(exp.LevelExp, expected_level2_exp);
    assert_eq!(exp.TotalExp, 900);
    assert_eq!(exp.NextLevelExp, 1846);
    assert_eq!(exp.MonsterGameId, 0);
    assert_eq!(
        client.receive::<S_SYSTEM_MESSAGE>().await.Message,
        "@380\x0bMoney\x0b250"
    );
    for expected in [(4, 20_000_000, 250), (5, 20_000_001, 900)] {
        let popup = client.receive::<S_SYSTEM_REWARD_MESSAGE>().await;
        assert_eq!(popup.Rewards.len(), 1);
        let row = &popup.Rewards[0];
        assert_eq!((row.Type, row.ItemId, row.Amount), expected);
    }
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (500, 1));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(
        bag.Items
            .iter()
            .map(|item| (item.Id, item.Amount))
            .collect::<Vec<_>>(),
        [(500, 1)]
    );
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let changed = client.receive::<S_INVEN_CHANGEDSLOT>().await;
    assert_eq!(changed.Slots.len(), 1);
    client.expect(opcode::S_SKILL_LIST).await;
    // The completed mission list, then only the chained quest: no journal replacement.
    assert_eq!(
        client.receive::<S_COMPLETED_MISSION_INFO>().await.Missions[0].QuestId,
        2001
    );
    let chained = client.receive::<S_QUEST_INFO>().await;
    assert_eq!(chained.Quests.len(), 1);
    assert_eq!((chained.Quests[0].Id, chained.Quests[0].Step), (2002, 1));
    let giver_done = client.receive::<S_QUEST_VILLAGER_INFO>().await;
    // The giver now offers 2003 (ordinary quest, available marker 21).
    assert_eq!((giver_done.GameId, giver_done.Marker), (giver.GameId, 21));
    let scout_chained = client.receive::<S_QUEST_VILLAGER_INFO>().await;
    assert_eq!(
        (scout_chained.GameId, scout_chained.Marker),
        (scout.GameId, 11)
    );
    // The giver's menu reopens with the next quest and its services, so the player picks the
    // follow-up from the list instead of being dropped into its offer.
    let follow_up = client.receive_next::<S_DIALOG>().await;
    assert_eq!(
        (follow_up.Type, follow_up.Key1, follow_up.TextId),
        (1, 93, 9300)
    );
    assert_eq!(
        follow_up
            .Buttons
            .iter()
            .map(|button| (button.Text.as_str(), button.Id))
            .collect::<Vec<_>>(),
        [
            ("Follow Up", 2003),
            ("Open Bank", 2),
            ("Tactics & Skills", 3)
        ]
    );
    assert!(follow_up.QuestRewards.is_empty());
    client
        .send(C_DIALOG {
            Id: follow_up.Id,
            Index: follow_up.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let next_offer = client.receive::<S_DIALOG>().await;
    assert_eq!(
        (next_offer.Type, next_offer.Key1, next_offer.TextId),
        (2, 2003, 200301)
    );

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let progression = store.progression(1).unwrap().unwrap();
    assert_eq!((progression.level, progression.money), (2, 100_250));
    let items = store.items(1, Container::Inventory).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!((items[0].template, items[0].amount), (500, 1));
    let rows = store.quest_journal(1).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].completed);
    assert_eq!(
        (rows[1].id, rows[1].step, rows[1].completed),
        (2002, 1, false)
    );
}

#[tokio::test]
async fn work_object_advances_into_movie_and_atomic_quest_teleport() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4001,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
            "QuestId": 4001,
            "IsMission": true,
            "AutoComplete": true,
            "Tasks": [
                {
                    "Id": 1,
                    "NextId": 2,
                    "Kind": 3,
                    "Objectives": [{"WorkObjectId": 81809, "RequiredCount": 1}]
                },
                {
                    "Id": 2,
                    "NextId": 3,
                    "Kind": 9,
                    "MovieId": 3002
                },
                {
                    "Id": 3,
                    "Kind": 10,
                    "Destination": {"ZoneId": 9827, "X": 100.0, "Y": 200.0, "Z": 300.0},
                    "ArrivalHeading": 1200
                }
            ]
        }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("work_objects.json"),
        r#"[{
            "TemplateId": 81809,
            "QuestId": 4001,
            "FirstTask": 1,
            "LastTask": 1,
            "DespawnAfterWork": false,
            "PrepareMs": 120,
            "SocialMotionId": 78,
            "StartScriptId": 101,
            "EndScriptId": 102,
            "GrantItems": [{"ItemId": 500, "Amount": 1}],
            "Locations": [{"ZoneId": 5, "X": 16270.0, "Y": 1253.0, "Z": -4410.0}]
        }]"#,
    )
    .unwrap();

    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Work object spawns on world entry.
    let work = client.receive::<S_SPAWN_WORKOBJECT>().await;
    assert_eq!(work.TemplateId, 81809);
    let ready = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!(
        (ready.GameId, ready.State, work.Status),
        (work.GameId, 2, 2)
    );

    // Prepare work object.
    client
        .send(C_PREPARE_WORKOBJECT {
            GameId: work.GameId,
        })
        .await;
    let busy = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!((busy.GameId, busy.State), (work.GameId, 1));
    client.expect(opcode::S_PREPARE_WORKOBJECT).await;
    let start_script = client.receive::<S_START_ACTION_SCRIPT>().await;
    assert_eq!(start_script.ScriptId, 101);
    let social = client.receive::<S_SOCIAL>().await;
    assert_eq!(social.Animation, 78);

    // After 120ms: done, social cancel, end script, inventory grant, journal refresh,
    // play movie 3002 and disable the used object while keeping its model.
    let done = client.receive::<S_PREPARE_DONE_WORKOBJECT>().await;
    assert!(done.Success);
    client.expect(opcode::S_SOCIAL_CANCEL).await;
    let end_script = client.receive::<S_START_ACTION_SCRIPT>().await;
    assert_eq!(end_script.ScriptId, 102);
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!(popup.Item, 500);
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Items[0].Id, 500);
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    assert!(
        !client
            .receive::<S_INVEN_CHANGEDSLOT>()
            .await
            .Slots
            .is_empty()
    );
    let after_work = next_quest_snapshot(&mut client).await;
    assert_eq!(after_work.Quests[0].Step, 2);
    let movie = client.receive::<S_PLAY_MOVIE>().await;
    assert_eq!(movie.Movie, 3002);
    let inactive = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!((inactive.GameId, inactive.State), (work.GameId, 0));
    client
        .send(C_PREPARE_WORKOBJECT {
            GameId: work.GameId,
        })
        .await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;

    // Acknowledge movie end -> triggers Task 3 (Teleport to zone 9827) and auto-completes 4001.
    client
        .send(C_END_MOVIE {
            Movie: 3002,
            ..Default::default()
        })
        .await;
    let at_teleport = next_quest_snapshot(&mut client).await;
    assert_eq!(at_teleport.Quests[0].Step, 3);
    // The teleport completes 4001, which leaves the tracker.
    assert_eq!(
        client.receive_next::<S_DELETE_QUEST>().await.Id,
        at_teleport.Quests[0].Id as u32
    );
    client.expect(opcode::S_COMPLETED_MISSION_INFO).await;
    let topo = client.receive::<S_LOAD_TOPO>().await;
    assert_eq!(
        (topo.Zone, topo.X, topo.Y, topo.Z),
        (9827, 100.0, 200.0, 300.0)
    );

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let rows = store.quest_journal(1).unwrap();
    assert!(rows[0].completed);
    let items = store.items(1, Container::Inventory).unwrap();
    assert_eq!((items[0].template, items[0].amount), (500, 1));
}

#[tokio::test]
async fn counted_gather_requires_two_collections_before_delivery() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4013,
                step: 1,
                target_count: 3,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":4013,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":13,"Objectives":[{"CollectionId":42,"RequiredCount":2},
              {"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quest_collections.json"),
        r#"[{"TemplateId":42,"Locations":[
            {"ZoneId":5,"X":16270,"Y":1253,"Z":-4410},
            {"ZoneId":5,"X":16280,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    let rules = temp.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"Guide","Template":{"HuntingZoneId":9,"TemplateId":93},
              "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let first = client.receive::<S_SPAWN_COLLECTION>().await;
    let second = client.receive::<S_SPAWN_COLLECTION>().await;
    let guide = client.receive::<S_SPAWN_NPC>().await;
    let contact = C_NPC_CONTACT {
        GameId: guide.GameId,
    };
    for (node, progress) in [(first, 1), (second, 2)] {
        client
            .send(C_COLLECTION_PICKSTART {
                GameId: node.GameId,
            })
            .await;
        client.expect(opcode::S_COLLECTION_PICKSTART).await;
        assert_eq!(client.receive::<S_COLLECTION_PICKEND>().await.Type, 3);
        assert_eq!(
            client.receive::<S_DESPAWN_COLLECTION>().await.GameId,
            node.GameId
        );
        // A collection only counts: the quest's task stays, so it is updated, not resent.
        let update = client.receive::<S_UPDATE_QUEST>().await;
        assert_eq!((update.Id, update.DbId), (4013, 4013));
        let store = Store::open(&path).unwrap();
        assert_eq!(store.quest_journal(1).unwrap()[0].progress, progress);
        if progress == 1 {
            client.send(contact.clone()).await;
            // Nothing to deliver yet: the menu has no quest entry (and no Goodbye button).
            let menu = client.receive::<S_DIALOG>().await;
            assert!(menu.Buttons.is_empty());
        }
    }
    assert_eq!(client.receive::<S_QUEST_VILLAGER_INFO>().await.Marker, 19);
    client.send(contact).await;
    next_quest_snapshot(&mut client).await;
    assert_eq!(client.receive::<S_QUEST_VILLAGER_INFO>().await.Marker, 4);
    assert!(
        client.receive::<S_DIALOG>().await.Buttons[0]
            .Text
            .starts_with("Complete ")
    );
    assert_eq!(
        Store::open(&path).unwrap().quest_journal(1).unwrap()[0].step,
        0
    );
    server.abort();
}

#[tokio::test]
async fn quest_branches_persist_the_chosen_path_and_ignore_stale_dialogs() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4016,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":4016,"IsMission":false,
            "Rewards":[{"Exp":0,"Money":0,"Items":[{"ItemId":500,"Amount":1}]},
                       {"Exp":0,"Money":0,"Items":[{"ItemId":501,"Amount":2}]}],
            "Tasks":[
            {"Id":1,"Kind":16,"DialogTextId":3,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}],
             "Branches":[{"NextId":2,"Label":"Take the road"},{"NextId":3,"Label":"Take the trail"}]},
            {"Id":2,"Kind":1,"NextId":4,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]},
            {"Id":3,"Kind":16,"BranchAuto":true,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}],
             "Branches":[{"NextId":4,"Percent":0},{"NextId":5,"Percent":100}]},
            {"Id":4,"Kind":1,"RewardGroup":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]},
            {"Id":5,"Kind":1,"NextId":6,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]},
            {"Id":6,"Kind":1,"RewardGroup":2,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    let rules = temp.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"Guide","Template":{"HuntingZoneId":9,"TemplateId":93},
              "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let guide = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!((guide.TemplateId, guide.QuestInfo), (93, 19));
    client.expect(opcode::S_QUEST_VILLAGER_INFO).await;
    client.expect(opcode::S_WORLD_QUEST_VILLAGER_INFO).await;
    let contact = C_NPC_CONTACT {
        GameId: guide.GameId,
    };
    client.send(contact.clone()).await;
    let menu = client.receive::<S_DIALOG>().await;
    assert_eq!(
        (menu.Type, menu.Buttons[0].Text.as_str()),
        (1, "Quest 4016")
    );
    let pick = |id| C_DIALOG {
        Id: id,
        Index: 1,
        ..Default::default()
    };
    client.send(pick(menu.Id)).await;
    let first = client.receive::<S_DIALOG>().await;
    assert_eq!((first.Type, first.QuestTaskId), (3, 1));
    // A newer menu makes the first conversation stale.
    client.send(contact.clone()).await;
    let menu = client.receive::<S_DIALOG>().await;
    client.send(pick(menu.Id)).await;
    let story = client.receive::<S_DIALOG>().await;
    assert_eq!(story.Buttons[0].Text, "Take the road");
    assert_eq!(story.Buttons[1].Text, "Take the trail");
    for (id, index) in [(first.Id, 1), (story.Id, 2)] {
        client
            .send(C_DIALOG {
                Id: id,
                Index: index,
                ..Default::default()
            })
            .await;
    }
    assert_eq!(next_quest_snapshot(&mut client).await.Quests[0].Step, 3);
    client.expect(opcode::S_DIALOG_CLOSE).await;
    client.send(contact.clone()).await;
    assert_eq!(next_quest_snapshot(&mut client).await.Quests[0].Step, 5);
    client.receive::<S_DIALOG>().await;
    client.send(contact.clone()).await;
    assert_eq!(next_quest_snapshot(&mut client).await.Quests[0].Step, 6);
    // Task 6 pays a reward, so its NPC already shows the turn-in marker.
    assert_eq!(client.receive::<S_QUEST_VILLAGER_INFO>().await.Marker, 4);
    client.receive::<S_DIALOG>().await;
    client.send(contact).await;
    assert_eq!(next_quest_snapshot(&mut client).await.Quests[0].Step, 6);
    let turn_in = client.receive::<S_DIALOG>().await;
    let reward = &turn_in.QuestRewards[0].Items[0];
    assert_eq!((reward.Id, reward.Amount), (501, 2));
    let store = Store::open(&path).unwrap();
    let saved = &store.quest_journal(1).unwrap()[0];
    assert_eq!((saved.step, saved.terminal_task), (0, Some(6)));
    client
        .send(C_DIALOG {
            Id: turn_in.Id,
            Index: turn_in.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    // Completing the quest removes it, and the client shows its money and XP reward.
    let done = client.receive::<S_DELETE_QUEST>().await;
    assert!(!done.Cancelled && done.CompensationType == 1);
    client.expect(opcode::S_PLAYER_CHANGE_EXP).await;
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (501, 2));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!((bag.Items[0].Id, bag.Items[0].Amount), (501, 2));
    assert!(store.quest_journal(1).unwrap()[0].completed);
    server.abort();
}

/// The next journal update. Outside world entry it carries only the quests whose task
/// changed, as on the historical server.
async fn next_quest_snapshot(client: &mut TestClient) -> S_QUEST_INFO {
    client.receive_next().await
}

#[tokio::test]
async fn moving_cancels_work_object_preparation() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4001,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
            "QuestId": 4001,
            "IsMission": true,
            "Tasks": [{
                "Id": 1,
                "Kind": 3,
                "Objectives": [{"WorkObjectId": 81809, "RequiredCount": 1}]
            }]
        }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("work_objects.json"),
        r#"[{
            "TemplateId": 81809,
            "QuestId": 4001,
            "FirstTask": 1,
            "LastTask": 1,
            "DespawnAfterWork": false,
            "PrepareMs": 10000,
            "SocialMotionId": 78,
            "Locations": [{"ZoneId": 5, "X": 16270.0, "Y": 1253.0, "Z": -4410.0}]
        }]"#,
    )
    .unwrap();

    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let work = client.receive::<S_SPAWN_WORKOBJECT>().await;
    client.expect(opcode::S_SET_WORKOBJECT).await;
    client
        .send(C_PREPARE_WORKOBJECT {
            GameId: work.GameId,
        })
        .await;
    let busy = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!(busy.State, 1);
    client.expect(opcode::S_PREPARE_WORKOBJECT).await;
    client.expect(opcode::S_SOCIAL).await;

    // The client reports the start of a walk from the current spot toward a distant
    // destination; that alone interrupts the 10 s preparation.
    client
        .send(C_PLAYER_LOCATION {
            X: 16262.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16420.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            ..Default::default()
        })
        .await;
    let done = client.receive::<S_PREPARE_DONE_WORKOBJECT>().await;
    assert!(!done.Success);
    let ready = client.receive::<S_SET_WORKOBJECT>().await;
    assert_eq!((ready.GameId, ready.State), (work.GameId, 2));
    client.expect(opcode::S_SOCIAL_CANCEL).await;

    drop(client);
    server.await.unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.quest_journal(1).unwrap()[0].step, 1);
}

#[tokio::test]
async fn quest_collections_keep_remaining_nodes_after_gathering() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":4014,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":5,"NextId":2,"Objectives":[{"CollectionId":43,"RequiredCount":1,"ItemId":81251}],"GrantedItems":[{"ItemId":81251,"Amount":1}],
             "RestoredItems":[{"ItemId":81252,"Amount":1},{"ItemId":81255,"Amount":1}]},
            {"Id":2,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]}
        ]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("quest_collections.json"),
        r#"[{"TemplateId":43,"Locations":[
            {"ZoneId":5,"X":16270,"Y":1253,"Z":-4410},
            {"ZoneId":5,"X":16280,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;

    // Without the quest the grass is visible but cannot be gathered.
    let mut client = TestClient::connect(address, "first", 1).await;
    let first = client.receive::<S_SPAWN_COLLECTION>().await;
    let second = client.receive::<S_SPAWN_COLLECTION>().await;
    client
        .send(C_COLLECTION_PICKSTART {
            GameId: first.GameId,
        })
        .await;
    assert!(
        tokio::time::timeout(
            Duration::from_millis(300),
            client.receive_next::<S_COLLECTION_PICKSTART>()
        )
        .await
        .is_err()
    );
    drop(client);

    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4014,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    let mut client = TestClient::connect(address, "first", 1).await;
    let first = client.receive::<S_SPAWN_COLLECTION>().await;
    let remaining = client.receive::<S_SPAWN_COLLECTION>().await;
    assert_ne!(remaining.GameId, second.GameId);
    client
        .send(C_COLLECTION_PICKSTART {
            GameId: first.GameId,
        })
        .await;
    client.expect(opcode::S_COLLECTION_PICKSTART).await;
    assert_eq!(client.receive::<S_COLLECTION_PICKEND>().await.Type, 3);
    let harvested = client.receive::<S_DESPAWN_COLLECTION>().await;
    assert_eq!(harvested.GameId, first.GameId);
    assert!(harvested.Collected);
    let finished = client.receive::<S_UPDATE_QUEST>().await;
    assert!(finished.StepCompleted);
    assert_eq!(
        (
            finished.Id,
            finished.Goals[0].Count,
            finished.CollectionCount
        ),
        (4014, 1, 1)
    );
    let popup = client.receive::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (81251, 1));
    let info = client.receive::<S_QUEST_INFO>().await;
    assert_eq!((info.Quests[0].Id, info.Quests[0].Step), (4014, 2));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Items.len(), 1);
    assert_eq!((bag.Items[0].Id, bag.Items[0].Amount), (81251, 1));
    assert!(!bag.Items[0].Damaged);
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let changed = client.receive::<S_INVEN_CHANGEDSLOT>().await;
    assert_eq!(changed.Slots.len(), 1);
    assert_eq!(changed.Slots[0].Slot, bag.Items[0].Slot as i32);
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    client
        .send(C_COLLECTION_PICKSTART {
            GameId: remaining.GameId,
        })
        .await;
    assert!(
        tokio::time::timeout(
            Duration::from_millis(300),
            client.receive_next::<S_COLLECTION_PICKSTART>()
        )
        .await
        .is_err()
    );
    server.abort();
}

#[tokio::test]
async fn dialog_quest_teleport_spawns_destination_npc_after_load_topo_fin() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
            "QuestId": 59909, "Title": "For Anya's Sake", "IsMission": true,
            "Tasks": [
                {"Id": 3, "NextId": 4, "Kind": 1, "DialogTextId": 4, "Objectives": [{"Targets": [{"HuntingZoneId": 599, "TemplateId": 101}], "RequiredCount": 1}]},
                {"Id": 4, "NextId": 5, "Kind": 10, "Destination": {"ZoneId": 5, "X": 29295.0, "Y": 12756.0, "Z": -1923.0}},
                {"Id": 5, "Kind": 1, "DialogTextId": 5, "Objectives": [{"Targets": [{"HuntingZoneId": 599, "TemplateId": 161}], "RequiredCount": 1}]}
            ]
        }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
         599\t101\t522010\t65\t10000\t1.0\t1\tDougal\n\
         599\t161\t720480\t40\t10000\t1.0\t1\tBertell\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "zone_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t599\t101\t16280.0\t1253.0\t-4410.0\n\
         5\t599\t161\t29603.0\t12948.0\t-1877.0\n",
    )
    .unwrap();
    let world_content = temp.path().join("world_content.json");
    std::fs::write(
        &world_content,
        r#"{
            "npcPhases": [
                {"npc": {"huntingZoneId": 599, "templateId": 101}, "shapeId": 522010, "appear": {"questId": 59909, "taskId": 3}, "hide": {"questId": 59909, "taskId": 3}, "hideAfterTask": true},
                {"npc": {"huntingZoneId": 599, "templateId": 161}, "shapeId": 720480, "appear": {"questId": 59909, "taskId": 4}}
            ]
        }"#,
    )
    .unwrap();
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59909,
                step: 3,
                target_count: 1,
            },
        )
        .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_world_content(&world_content).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    let dougal = client.receive::<S_SPAWN_NPC>().await;
    assert_eq!(dougal.TemplateId, 101);
    client.expect(opcode::S_QUEST_VILLAGER_INFO).await;
    client.expect(opcode::S_WORLD_QUEST_VILLAGER_INFO).await;

    client
        .send(C_NPC_CONTACT {
            GameId: dougal.GameId,
        })
        .await;
    let menu = client.receive::<S_DIALOG>().await;
    client
        .send(C_DIALOG {
            Id: menu.Id,
            Index: menu.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    let story = client.receive::<S_DIALOG>().await;
    assert_eq!((story.Type, story.QuestTaskId), (3, 3));
    client
        .send(C_DIALOG {
            Id: story.Id,
            Index: story.Buttons[0].Index,
            ..Default::default()
        })
        .await;
    // Completing Task 3 advances into Task 4 (same-zone teleport); destination NPC (Bertell)
    // must NOT spawn before C_LOAD_TOPO_FIN.
    let topo = client.receive_next::<S_LOAD_TOPO>().await;
    assert_eq!(topo.Zone, 5);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(200),
            client.receive_next::<S_SPAWN_NPC>()
        )
        .await
        .is_err()
    );
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let bertell = client.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!((bertell.HuntingZoneId, bertell.TemplateId), (599, 161));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn persistent_work_objects_are_visible_before_their_quest() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.path().join("work_objects.json"),
        r#"[{"TemplateId":81809,"QuestId":59901,"FirstTask":2,"LastTask":2,"DespawnAfterWork":false,"PrepareMs":100,
             "Locations":[{"ZoneId":5,"X":16290,"Y":1253,"Z":-4410}]},
            {"TemplateId":81810,"QuestId":59901,"FirstTask":2,"LastTask":2,"PrepareMs":100,
             "Locations":[{"ZoneId":5,"X":16295,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // Tiaran's Root stays in the world without interaction; the object that despawns after its
    // work keeps following the task window and is not sent.
    let root = client.receive::<S_SPAWN_WORKOBJECT>().await;
    assert_eq!((root.TemplateId, root.Status), (81809, 0));
    assert_eq!(client.receive::<S_SET_WORKOBJECT>().await.State, 0);
    assert!(
        tokio::time::timeout(
            Duration::from_millis(300),
            client.receive_next::<S_SPAWN_WORKOBJECT>()
        )
        .await
        .is_err()
    );
    server.abort();
}

#[tokio::test]
async fn flare_uses_the_embedded_rescue_stage_once_and_stays_until_turn_in() {
    rescue_flare(true).await;
}

#[tokio::test]
async fn flare_is_refused_outside_the_shrine_section() {
    rescue_flare(false).await;
}

async fn rescue_flare(in_shrine: bool) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59912,
                step: 10,
                target_count: 1,
            },
        )
        .unwrap();
    // Deplen's rescue spot lies in the World Tree Shrine; the village road does not.
    let (x, y, z) = if in_shrine {
        (33376, 11047, -1882)
    } else {
        (18308, 3043, -4387)
    };
    rusqlite::Connection::open(&path).unwrap().execute_batch(&format!(
        "UPDATE characters SET zone_id=5,x={x},y={y},z={z} WHERE id=1; INSERT INTO inventory_items (db_id, character_id, item_id, container, slot, amount) VALUES (101,1,81258,0,0,1);"
    )).unwrap();
    // GF leaves the use task untyped. The embedded stage restores the action.
    std::fs::write(temp.path().join("quests.json"),r#"[{"QuestId":59912,"IsMission":true,"Tasks":[
        {"Id":10,"NextId":11,"Kind":0,"Objectives":[{"ItemId":81258,"RequiredCount":1}]},
        {"Id":11,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":151}],"RequiredCount":1}]}
    ]}]"#).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let request = C_USE_ITEM {
        OwnerId: online::game_id(1),
        ItemId: 81258,
        DbId: 101,
        ..Default::default()
    };
    // World entry hands the client the shrine's item rules, enabling the Flare Gun there only.
    let enabled = client
        .item_rules
        .iter()
        .any(|rules| rules.ApplyEnabled && rules.Enabled.iter().any(|e| e.ItemId == 81258));
    assert_eq!(enabled, in_shrine);
    client.send(request.clone()).await;
    if in_shrine {
        let journal = client.receive_next::<S_QUEST_INFO>().await;
        assert!(journal.Quests.iter().any(|q| q.Id == 59912 && q.Step == 11));
        // A second use no longer matches the replaced task.
        client.send(request).await;
    } else {
        client.receive_next::<S_SYSTEM_MESSAGE>().await;
    }
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
    let step = db
        .lock()
        .quest_journal(1)
        .unwrap()
        .iter()
        .find(|r| r.id == 59912)
        .unwrap()
        .step;
    assert_eq!(step, if in_shrine { 11 } else { 10 });
    assert_eq!(
        db.lock().items(1, Container::Inventory).unwrap()[0].template,
        81258
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn emun_document_opens_owned_letter_again_without_double_credit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59909,
                step: 2,
                target_count: 1,
            },
        )
        .unwrap();
    rusqlite::Connection::open(&path).unwrap().execute_batch("INSERT INTO inventory_items (db_id,character_id,item_id,container,slot,amount) VALUES (101,1,81257,0,0,1);").unwrap();
    for (file, data) in [
        (
            "item_use.json",
            r#"[{"TemplateId":81257,"Category":"document","CombatItemType":"DOCUMENT"}]"#,
        ),
        (
            "villager_dialogues.json",
            r#"[{"HuntingZoneId":0,"TemplateId":81257,"TextId":1}]"#,
        ),
        (
            "quests.json",
            r#"[{"QuestId":59909,"IsMission":true,"Tasks":[{"Id":2,"NextId":3,"Kind":6,"Objectives":[{"ItemId":81257,"RequiredCount":1}]},{"Id":3,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":101}],"RequiredCount":1}]}]}]"#,
        ),
    ] {
        std::fs::write(temp.path().join(file), data).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let request = |key| C_USE_ITEM {
        OwnerId: online::game_id(1),
        ItemId: 81257,
        DbId: key,
        ..Default::default()
    };
    client.send(request(999)).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
    for _ in 0..2 {
        client.send(request(101)).await;
        let page = client.receive_next::<S_DIALOG>().await;
        assert_eq!((page.Key1, page.Key2, page.TextId), (81257, 0, 1));
        client
            .send(C_DIALOG {
                Id: page.Id,
                Index: 1,
                ..Default::default()
            })
            .await;
        client.receive_next::<S_DIALOG_CLOSE>().await;
    }
    assert!(
        db.lock()
            .quest_journal(1)
            .unwrap()
            .iter()
            .any(|r| r.id == 59909 && r.step == 3)
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn tutorial_contacts_give_doll_and_sewing_kit_before_sticky_grass() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 59902,
                step: 4,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(dir.path().join("quests.json"),r#"[{"QuestId":59902,"IsMission":true,"Tasks":[
        {"Id":4,"NextId":5,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":201}],"RequiredCount":1}],"GrantedItems":[{"ItemId":81255,"Amount":1}]},
        {"Id":5,"NextId":6,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":599,"TemplateId":119}],"RequiredCount":1}],"GrantedItems":[{"ItemId":81252,"Amount":1}]},
        {"Id":6,"NextId":7,"Kind":5,"Objectives":[{"CollectionId":402,"RequiredCount":1,"ItemId":81251}],"GrantedItems":[{"ItemId":81251,"Amount":1}],
         "RestoredItems":[{"ItemId":81252,"Amount":1},{"ItemId":81255,"Amount":1}]},
        {"Id":7,"Kind":6,"Objectives":[{"ItemId":81252,"RequiredCount":1}]}
    ]}]"#).unwrap();
    std::fs::write(
        dir.path().join("quest_collections.json"),
        r#"[{"TemplateId":402,"Locations":[{"ZoneId":5,"X":16270,"Y":1253,"Z":-4410}]}]"#,
    )
    .unwrap();
    let rules = dir.path().join("gameplay.json");
    std::fs::write(&rules,r#"{"QuestActors":[
        {"Name":"Zo-Zo","Template":{"HuntingZoneId":599,"TemplateId":201},"Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350},
        {"Name":"Helper","Template":{"HuntingZoneId":599,"TemplateId":119},"Position":{"ZoneId":5,"X":16280,"Y":1253,"Z":-4410},"Radius":350}
    ]}"#).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let grass = client.receive_next::<S_SPAWN_COLLECTION>().await;
    let actors = [
        client.receive_next::<S_SPAWN_NPC>().await,
        client.receive_next::<S_SPAWN_NPC>().await,
    ];
    for (npc, item, slots) in [(201, 81255, 1), (119, 81252, 2)] {
        let actor = actors.iter().find(|a| a.TemplateId == npc).unwrap();
        client
            .send(C_NPC_CONTACT {
                GameId: actor.GameId,
            })
            .await;
        let popup = client.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
        assert_eq!((popup.Item, popup.Amount), (item, 1));
        let bag = client.receive_next::<S_ITEMLIST>().await;
        assert_eq!(bag.Items.len(), slots);
        assert!(
            bag.Items
                .iter()
                .any(|entry| entry.Id == item && entry.Amount == 1)
        );
        client.receive_next::<S_DIALOG>().await;
    }
    client
        .send(C_COLLECTION_PICKSTART {
            GameId: grass.GameId,
        })
        .await;
    let popup = client.receive_next::<S_SYSTEM_MESSAGE_LOOT_ITEM>().await;
    assert_eq!((popup.Item, popup.Amount), (81251, 1));
    let info = client.receive::<S_QUEST_INFO>().await;
    assert_eq!(info.Quests[0].Step, 7);
    let mut items = db
        .lock()
        .items(1, Container::Inventory)
        .unwrap()
        .into_iter()
        .map(|item| (item.template, item.amount))
        .collect::<Vec<_>>();
    items.sort_unstable();
    assert_eq!(items, [(81251, 1), (81252, 1), (81255, 1)]);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn intermediate_talk_previews_and_pays_only_its_own_reward_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    let before = db.lock().money(1).unwrap();
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 4016,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    std::fs::write(dir.path().join("quests.json"), r#"[{"QuestId":4016,"IsMission":true,
        "Rewards":[{"Exp":198,"Money":19}],"Tasks":[
        {"Id":1,"NextId":2,"Kind":1,"DialogTextId":1,"RewardGroup":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1}]},
        {"Id":2,"Kind":1,"Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1}]}
    ]}]"#).unwrap();
    let rules = dir.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"Guide","Template":{"HuntingZoneId":9,"TemplateId":93},
        "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let actor = client.receive_next::<S_SPAWN_NPC>().await;
    client
        .send(C_NPC_CONTACT {
            GameId: actor.GameId,
        })
        .await;
    let pick = |dialog: &S_DIALOG| C_DIALOG {
        Id: dialog.Id,
        Index: dialog.Buttons[0].Index,
        ..Default::default()
    };
    let menu = client.receive_next::<S_DIALOG>().await;
    client.send(pick(&menu)).await;
    let story = client.receive::<S_DIALOG>().await;
    let reward = &story.QuestRewards[0];
    assert_eq!((reward.Money, reward.Exp), (19, 198));
    assert_eq!(db.lock().money(1).unwrap(), before);
    client.send(pick(&story)).await;
    let money = client.receive_next::<S_SYSTEM_REWARD_MESSAGE>().await;
    let xp = client.receive::<S_SYSTEM_REWARD_MESSAGE>().await;
    assert_eq!((money.Rewards[0].Amount, xp.Rewards[0].Amount), (19, 198));
    // The bag follows the journal that explains its change.
    let bag = client.receive_next::<S_ITEMLIST>().await;
    assert_eq!(bag.Money, before + 19);
    client.receive_next::<S_DIALOG_CLOSE>().await;
    client.send(pick(&story)).await;
    client
        .send(C_NPC_CONTACT {
            GameId: actor.GameId,
        })
        .await;
    client.receive::<S_DIALOG>().await;
    drop(client);
    server.await.unwrap();
    assert_eq!(db.lock().money(1).unwrap(), before + 19);
}

#[tokio::test]
async fn walgrey_turn_in_crosses_two_levels_and_saves_overflow() {
    let dir = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&dir.path().join("test.db"));
    {
        let mut store = db.lock();
        let mut state = store.progression(1).unwrap().unwrap();
        state.level = 5;
        state.exp = 3362;
        store.save_progression(1, state).unwrap();
        store
            .accept_quest(
                1,
                tera_database::QuestStart {
                    id: 59906,
                    step: 8,
                    target_count: 1,
                },
            )
            .unwrap();
    }
    std::fs::write(dir.path().join("quests.json"), r#"[{"QuestId":59906,"IsMission":true,
        "Rewards":[{"Exp":7892,"Money":998}],"Tasks":[
        {"Id":8,"Kind":1,"DialogTextId":1,"RewardGroup":1,"Objectives":[{"Targets":[{"HuntingZoneId":828,"TemplateId":132}],"RequiredCount":1}]}
    ]}]"#).unwrap();
    let rules = dir.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"Walgrey","Template":{"HuntingZoneId":828,"TemplateId":132},
        "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let actor = client.receive_next::<S_SPAWN_NPC>().await;
    client
        .send(C_NPC_CONTACT {
            GameId: actor.GameId,
        })
        .await;
    let pick = |dialog: &S_DIALOG| C_DIALOG {
        Id: dialog.Id,
        Index: dialog.Buttons[0].Index,
        ..Default::default()
    };
    let menu = client.receive_next::<S_DIALOG>().await;
    client.send(pick(&menu)).await;
    let turn_in = client.receive_next::<S_DIALOG>().await;
    assert_eq!(turn_in.QuestRewards[0].Exp, 7892);
    client.send(pick(&turn_in)).await;
    assert_eq!(client.receive_next::<S_USER_LEVELUP>().await.Level, 7);
    let xp = client.receive_next::<S_PLAYER_CHANGE_EXP>().await;
    assert_eq!(
        (xp.GainedTotalExp, xp.TotalExp, xp.LevelExp, xp.NextLevelExp),
        (7892, 19554, 954, 6400)
    );
    let saved = db.lock().progression(1).unwrap().unwrap();
    assert_eq!((saved.level, saved.exp), (7, 954));
    assert!(db.lock().quest_journal(1).unwrap()[0].completed);
    drop(client);
    server.await.unwrap();
}
