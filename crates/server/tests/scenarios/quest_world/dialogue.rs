// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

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
    // One completion bar for the turn-in conversation.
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
    // The new level fills HP and MP to the maxima that the character really has.
    let stats = client.receive::<S_PLAYER_STAT_UPDATE>().await;
    let hp = client.receive::<S_CREATURE_CHANGE_HP>().await;
    let mp = client.receive::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!((stats.Hp, stats.Mp), (stats.MaxHp, stats.MaxMp));
    assert_eq!((hp.CurHp, hp.MaxHp), (stats.MaxHp, stats.MaxHp));
    assert_eq!((mp.Current, mp.Max), (stats.MaxMp, stats.MaxMp));
    // A level may bring glyphs and points for them.
    client.expect(opcode::S_CREST_INFO).await;
    let exp = client.receive::<S_PLAYER_CHANGE_EXP>().await;
    let level1_next = tera_assets::exp_to_next(1).unwrap();
    let expected_level2_exp = 900 - level1_next;
    assert_eq!(exp.GainedTotalExp, 900);
    assert_eq!(exp.LevelExp, expected_level2_exp);
    assert_eq!(exp.TotalExp, 900);
    assert_eq!(exp.NextLevelExp, tera_assets::exp_to_next(2).unwrap());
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
async fn a_round_of_visits_ends_the_quest_at_the_last_npc() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: 2030,
                step: 1,
                target_count: 2,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{"QuestId":2030,"IsMission":false,"Rewards":[{"Exp":0,"Money":70}],
        "Tasks":[{"Id":1,"Kind":1,"RewardGroup":1,"DialogTextId":2,"Objectives":[
        {"Targets":[{"HuntingZoneId":9,"TemplateId":93}],"RequiredCount":1,"DialogTextId":3},
        {"Targets":[{"HuntingZoneId":9,"TemplateId":94}],"RequiredCount":1,"DialogTextId":4}]}]}]"#,
    )
    .unwrap();
    let rules = temp.path().join("gameplay.json");
    std::fs::write(
        &rules,
        r#"{"QuestActors":[{"Name":"First","Template":{"HuntingZoneId":9,"TemplateId":93},
        "Position":{"ZoneId":5,"X":16260,"Y":1253,"Z":-4410},"Radius":350},
        {"Name":"Second","Template":{"HuntingZoneId":9,"TemplateId":94},
        "Position":{"ZoneId":5,"X":16300,"Y":1253,"Z":-4410},"Radius":350}]}"#,
    )
    .unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_gameplay_rules(&rules).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let first = client.receive_next::<S_SPAWN_NPC>().await;
    let second = client.receive_next::<S_SPAWN_NPC>().await;
    let before = db.lock().money(1).unwrap();
    for (npc, text, rewards) in [(first, 3, 0), (second, 4, 1)] {
        client.send(C_NPC_CONTACT { GameId: npc.GameId }).await;
        let menu = client.receive_next::<S_DIALOG>().await;
        client
            .send(C_DIALOG {
                Id: menu.Id,
                Index: 1,
                ..Default::default()
            })
            .await;
        let story = client.receive_next::<S_DIALOG>().await;
        // Each NPC speaks for itself, and only the last one shows the reward.
        assert_eq!((story.TextId, story.QuestRewards.len()), (text, rewards));
        assert_eq!(db.lock().money(1).unwrap(), before);
        client
            .send(C_DIALOG {
                Id: story.Id,
                Index: 1,
                ..Default::default()
            })
            .await;
        client.receive_next::<S_DIALOG_CLOSE>().await;
    }
    assert!(db.lock().quest_journal(1).unwrap()[0].completed);
    assert_eq!(db.lock().money(1).unwrap(), before + 70);
    drop(client);
    server.await.unwrap();
}
