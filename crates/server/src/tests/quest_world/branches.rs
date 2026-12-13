// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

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
