// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn skill_learning_mounts_and_timed_abnormalities_work_over_encrypted_transport() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    db.lock()
        .accept_quest(
            1,
            QuestStart {
                id: 4015,
                step: 1,
                target_count: 1,
            },
        )
        .unwrap();
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":4015,"IsMission":false,"Tasks":[
            {"Id":1,"Kind":15,"Objectives":[{"SkillId":220100,"RequiredCount":1}]}
        ]}]"#,
    );
    put(
        &temp,
        "abnormalities.json",
        r#"[{"Id":98270001,"DurationMs":300,
             "TooltipValues":[{"EffectType":3,"Value":1.125},{"EffectType":4,"Value":25.0}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // A successful manual learn publishes the new rank, skills, bag and glyphs.
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 220100,
            Active: true,
            ..Default::default()
        })
        .await;
    let learned = client.receive::<S_SKILL_LEARN_RESULT>().await;
    assert!(learned.Success && learned.NewSkill == 220100);
    let skill_list = client.receive::<S_SKILL_LIST>().await;
    assert!(skill_list.Skills.iter().any(|s| s.Id == 220100));
    client.expect(opcode::S_INVEN_USERDATA).await;
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client.expect(opcode::S_CREST_INFO).await;
    // The learned skill finishes the condition task: only that quest is resent.
    let ready = client.receive::<S_QUEST_INFO>().await;
    assert_eq!((ready.Quests.len(), ready.Quests[0].Id), (1, 4015));

    // Apply the abnormality for longer than a slow machine needs for the questions, refresh it
    // with a short time, then observe timed expiration.
    client
        .send(C_CHAT {
            Message: "/@abnormality 98270001 60000".into(),
            Channel: 0,
        })
        .await;
    let begin = client.receive::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((begin.Id, begin.Duration), (98270001, 60_000));
    client.expect(opcode::S_CHAT).await;
    let tooltip_request = C_REQUEST_ABNORMALITY_TOOLTIP_VALUE {
        Target: player_game_id(1),
        Id: begin.Id,
    };
    client.send(tooltip_request.clone()).await;
    let tooltip = client.receive::<S_ABNORMALITY_TOOLTIP_VALUE>().await;
    assert_eq!(
        (tooltip.Target, tooltip.Id),
        (tooltip_request.Target, begin.Id)
    );
    assert_eq!(
        tooltip
            .Values
            .iter()
            .map(|value| (value.Type, value.Value))
            .collect::<Vec<_>>(),
        [(3, 1.125), (4, 25.0)]
    );
    client
        .send(C_CHAT {
            Message: "/@abnormality 98270001 300".into(),
            Channel: 0,
        })
        .await;
    let refresh = client.receive::<S_ABNORMALITY_REFRESH>().await;
    assert_eq!(refresh.Id, 98270001);
    client.expect(opcode::S_CHAT).await;
    let ended = client.receive::<S_ABNORMALITY_END>().await;
    assert_eq!((ended.Target, ended.Id), (player_game_id(1), 98270001));
    client.send(tooltip_request).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    assert!(store.learned_skills(1).unwrap().contains(&220100));
    assert_eq!(store.quest_journal(1).unwrap()[0].terminal_task, Some(1));
}

#[tokio::test]
async fn skill_window_lists_are_answered_over_encrypted_transport() {
    let db = test_store(Path::new(":memory:"));
    let (address, server) = host_test_world(db, Arc::default(), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // The client asks for these lists at login and whenever the skill window opens.
    for request in [
        opcode::C_RQ_SKILL_POLISHING_LIST,
        opcode::C_RQ_SKILL_POLISHING_EXP_INFO,
    ] {
        client.write(frame(request, &[]).unwrap()).await;
    }
    client.send(C_CLASS_ENHANCE_SKILL_LIST::default()).await;
    let polishing = client.receive::<S_RP_SKILL_POLISHING_LIST>().await;
    assert!(polishing.Options.is_empty() && polishing.Levels.is_empty());
    let exp = client.receive::<S_RP_SKILL_POLISHING_EXP_INFO>().await;
    assert_eq!((exp.Level, exp.Exp, exp.NextLevelExp), (0, 0, 1));
    let enhance = client.receive::<S_CLASS_ENHANCE_SKILL_LIST>().await;
    assert!(enhance.Skills.is_empty());
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn the_trainer_cannot_unlock_an_archer_enhancement() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    put(
        &temp,
        "class_skills.json",
        r#"{"5":[
        {"RequiredLevel":63,"SkillId":310100,"IsActive":true,"Race":-1,"Gender":-1,"AutoLearn":false,"Cost":575568},
        {"RequiredLevel":65,"SkillId":370100,"IsActive":true,"Race":-1,"Gender":-1,"AutoLearn":false,"Cost":0},
        {"RequiredLevel":65,"SkillId":380100,"IsActive":true,"Race":-1,"Gender":-1,"AutoLearn":false,"Cost":0}
    ]}"#,
    );
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET class=5, level=65 WHERE id=1", [])
        .unwrap();
    db.lock().learn_skill(1, 380100).unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    client
        .write(frame(opcode::C_SKILL_LEARN_LIST, &[]).unwrap())
        .await;
    let list = client.receive::<S_SKILL_LEARN_LIST>().await;
    assert_eq!(list.Skills.len(), 1);
    assert_eq!(list.Skills[0].Id, 310100);
    assert_eq!(list.Skills[0].Cost, 575_568);
    let money = db.lock().money(1).unwrap();
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 370100,
            Active: true,
            ..Default::default()
        })
        .await;
    assert!(!client.receive::<S_SKILL_LEARN_RESULT>().await.Success);
    drop(client);
    server.await.unwrap();
    let store = db.lock();
    assert_eq!(store.money(1).unwrap(), money);
    let learned = store.learned_skills(1).unwrap();
    assert!(!learned.contains(&370100));
    assert!(learned.contains(&380100));
}

#[tokio::test]
async fn manual_skills_require_learning_and_deduct_cost() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    put(
        &temp,
        "class_skills.json",
        r#"{
            "0": [
                {"RequiredLevel": 1, "SkillId": 10100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 0},
                {"RequiredLevel": 2, "SkillId": 20100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": false, "Cost": 35, "PrevSkillId": 0},
                {"RequiredLevel": 3, "SkillId": 20200, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": false, "Cost": 10, "PrevSkillId": 20100}
            ]
        }"#,
    );
    {
        let mut store = db.lock();
        let mut prog = store.progression(1).unwrap().unwrap();
        prog.level = 2;
        prog.money = 20;
        store.save_progression(1, prog).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    // Level 2 manual skill 20100 is not auto-granted on login, only starter skill 10100.
    client
        .write(frame(opcode::C_SKILL_LEARN_LIST, &[]).unwrap())
        .await;
    let list = client.receive::<S_SKILL_LEARN_LIST>().await;
    assert_eq!(list.Skills.len(), 2);
    assert!(
        list.Skills
            .iter()
            .any(|entry| entry.Id == 20200 && !entry.Available)
    );
    assert_eq!(
        (
            list.Skills[0].Id,
            list.Skills[0].Cost,
            list.Skills[0].Available
        ),
        (20100, 35, true)
    );

    // Unaffordable learn request is rejected and leaves balance and learned skills unchanged.
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 20100,
            Active: true,
            ..Default::default()
        })
        .await;
    assert!(!client.receive::<S_SKILL_LEARN_RESULT>().await.Success);
    assert_eq!(Store::open(&path).unwrap().money(1).unwrap(), 20);
    assert!(
        Store::open(&path)
            .unwrap()
            .learned_skills(1)
            .unwrap()
            .is_empty()
    );

    // Once affordable, learning succeeds and deducts the exact authored cost once.
    {
        let mut store = db.lock();
        let mut prog = store.progression(1).unwrap().unwrap();
        prog.money = 100;
        store.save_progression(1, prog).unwrap();
    }
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 20100,
            Active: true,
            ..Default::default()
        })
        .await;
    let result = client.receive::<S_SKILL_LEARN_RESULT>().await;
    assert!(result.Success && !result.Forced);
    assert_eq!((result.OldSkill, result.NewSkill), (0, 20100));
    let skill_list = client.receive::<S_SKILL_LIST>().await;
    assert!(skill_list.Skills.iter().any(|s| s.Id == 20100));
    client.expect(opcode::S_INVEN_USERDATA).await;
    assert_eq!(client.receive::<S_ITEMLIST>().await.Money, 65);
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client.expect(opcode::S_CREST_INFO).await;
    assert_eq!(Store::open(&path).unwrap().money(1).unwrap(), 65);

    // A replay must not insert a second shortcut or charge twice.
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 20100,
            Active: true,
            ..Default::default()
        })
        .await;
    assert!(!client.receive::<S_SKILL_LEARN_RESULT>().await.Success);
    assert_eq!(Store::open(&path).unwrap().money(1).unwrap(), 65);
    client
        .send(C_CHAT {
            Message: "/@level 3".into(),
            Channel: 0,
        })
        .await;
    client.receive_next::<S_CHAT>().await;
    client
        .send(C_SKILL_LEARN_REQUEST {
            Id: 20200,
            Active: true,
            ..Default::default()
        })
        .await;
    let upgraded = client.receive::<S_SKILL_LEARN_RESULT>().await;
    assert!(upgraded.Success && !upgraded.Forced);
    assert_eq!((upgraded.OldSkill, upgraded.NewSkill), (20100, 20200));
    let list = client.receive::<S_SKILL_LIST>().await;
    assert!(list.Skills.iter().any(|s| s.Id == 20200 && s.Active));
    assert!(!list.Skills.iter().any(|s| s.Id == 20100));
    client.expect(opcode::S_INVEN_USERDATA).await;
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client.expect(opcode::S_CREST_INFO).await;
    assert_eq!(Store::open(&path).unwrap().money(1).unwrap(), 55);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn passive_cooldown_resets_show_the_native_crest_banner() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    for (name, data) in [
        (
            "class_skills.json",
            r#"{"0":[{"SkillId":10002,"IsActive":false,"RequiredLevel":1,"Race":-1,"Gender":-1}]}"#,
        ),
        (
            "player_skills.json",
            r#"[
            {"TemplateId":10101,"SkillId":10100,"Categories":[1013],"CooldownMs":1000,"IsNonDamaging":true,"StageDurationsMs":[100]},
            {"TemplateId":10101,"SkillId":10200,"Categories":[2000],"CooldownMs":5000,"IsNonDamaging":true,"StageDurationsMs":[100]}]"#,
        ),
        // Casting a category 1013 skill resets the cooldown of category 2000 skills.
        (
            "passivities.json",
            r#"[{"Id":10002,"Type":76,"Method":2,"Value":2000,"Condition":0,"SkillCategory":1013}]"#,
        ),
    ] {
        put(&temp, name, data);
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cast = |skill: u64| C_START_SKILL {
        SkillId: (1 << 28) | skill,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(10200)).await;
    let started = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!(started.Milliseconds, 5000);
    client.receive_next::<S_ACTION_END>().await;

    client.send(cast(10100)).await;
    assert_eq!(
        client
            .receive_next::<S_START_COOLTIME_SKILL>()
            .await
            .Milliseconds,
        1000
    );
    let reset = client.receive_next::<S_START_COOLTIME_SKILL>().await;
    assert_eq!((reset.SkillId, reset.Milliseconds), (started.SkillId, 0));
    let banner = client.receive::<S_CREST_MESSAGE>().await;
    assert_eq!((banner.Type, banner.SkillId), (6, 10200));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn level_up_announces_granted_skills_so_the_client_fills_the_hotbar() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "class_skills.json",
        r#"{
            "0": [
                {"RequiredLevel": 1, "SkillId": 10100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 0},
                {"RequiredLevel": 2, "SkillId": 10200, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 10100},
                {"RequiredLevel": 2, "SkillId": 30100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 0},
                {"RequiredLevel": 2, "SkillId": 40100, "IsActive": true, "Race": -1, "Gender": -1, "AutoLearn": false, "Cost": 35, "PrevSkillId": 0},
                {"RequiredLevel": 2, "SkillId": 150002, "IsActive": false, "Race": -1, "Gender": -1, "AutoLearn": true, "Cost": 0, "PrevSkillId": 0}
            ]
        }"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    client
        .send(C_CHAT {
            Message: "/@level 2".into(),
            Channel: 0,
        })
        .await;
    let mut learned = Vec::new();
    let mut listed = None;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_SKILL_LEARN_RESULT => {
                assert!(listed.is_none(), "learn results precede the skill list");
                let result = S_SKILL_LEARN_RESULT::decode(&packet).unwrap();
                assert!(result.Success && !result.Forced);
                learned.push((result.OldSkill, result.NewSkill));
            }
            opcode::S_SKILL_LIST => listed = Some(S_SKILL_LIST::decode(&packet).unwrap()),
            opcode::S_CHAT => break,
            _ => {}
        }
    }
    learned.sort_unstable();
    // The new rank replaces rank 1 on the hotbar; the new skill takes a free slot. Passive and
    // manually learned skills are not announced.
    assert_eq!(learned, [(0, 30100), (10100, 10200)]);
    let listed = listed.expect("the skill list follows the level-up");
    assert!(listed.Skills.iter().any(|skill| skill.Id == 10200));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn learned_passives_work_once_at_their_current_rank() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    let skill = |id: u32, level: i32, more: &str| {
        format!(
            r#"{{"SkillId":{id},"IsActive":false,"RequiredLevel":{level},"Race":-1,"Gender":-1,"Cost":1{more}}}"#
        )
    };
    let skills = [
        skill(500, 1, r#","AutoLearn":false"#),
        skill(501, 3, r#","AutoLearn":false,"PrevSkillId":500"#),
        skill(502, 1, r#","AutoLearn":true"#),
    ];
    // Maximum HP: 100, then 300, and 7 for the granted one.
    let passive = |id: u32, hp: u32| {
        format!(r#"{{"Id":{id},"Type":1,"Method":2,"Value":{hp}.0,"Condition":0}}"#)
    };
    let passives = [passive(500, 100), passive(501, 300), passive(502, 7)];
    for (name, data) in [
        (
            "class_skills.json",
            format!(r#"{{"0":[{}]}}"#, skills.join(",")),
        ),
        ("passivities.json", format!("[{}]", passives.join(","))),
    ] {
        put(&temp, name, data);
    }
    // The granted one stands among the learned ones as well.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "UPDATE characters SET level=3,money=100;
             INSERT INTO character_learned_skills (character_id,skill_id) VALUES (1,502);",
        )
        .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let learn = |id: u32| C_SKILL_LEARN_REQUEST {
        Id: id,
        ..Default::default()
    };
    async fn max_hp(client: &mut TestClient) -> i64 {
        client.receive_next::<S_PLAYER_STAT_UPDATE>().await.MaxHp
    }
    client.send(learn(500)).await;
    let first = max_hp(&mut client).await;
    // The second rank takes the place of the first.
    client.send(learn(501)).await;
    assert_eq!(max_hp(&mut client).await, first + 200);
    let say = |text: &str| C_CHAT {
        Message: text.into(),
        Channel: 0,
    };
    client.send(say("/@forget_skill 501")).await;
    assert_eq!(max_hp(&mut client).await, first);
    client.send(say("/@forget_skill 500")).await;
    let plain = max_hp(&mut client).await;
    assert_eq!(first, plain + 100);
    // Forgetting the learned copy leaves the granted one, so nothing changes.
    client.send(say("/@forget_skill 502")).await;
    client.send(say("/@learn_skill 501")).await;
    assert_eq!(max_hp(&mut client).await, plain + 300);
    drop(client);

    // It works from the start of the next session, and not below its level.
    let mut client = crate::companions::relog(&db, address, "first", 1).await;
    client.send(say("/@forget_skill 501")).await;
    assert_eq!(max_hp(&mut client).await, plain);
    client.send(say("/@learn_skill 501")).await;
    assert_eq!(max_hp(&mut client).await, plain + 300);
    client.send(say("/@level 2")).await;
    let lower = loop {
        let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
        if stats.Level == 2 {
            break stats.MaxHp;
        }
    };
    client.send(say("/@forget_skill 501")).await;
    client.send(learn(500)).await;
    let result = client.receive_next::<S_SKILL_LEARN_RESULT>().await;
    assert!(result.Success);
    assert_eq!(max_hp(&mut client).await, lower + 100);
    drop(client);
    server.await.unwrap();
}
