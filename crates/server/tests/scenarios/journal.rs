// SPDX-License-Identifier: AGPL-3.0-only

use tera_protocol::sysmsg;

use super::*;

#[tokio::test]
async fn party_quest_offer_requires_a_matching_reply_from_a_current_member() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    db.lock()
        .create(
            "third",
            &C_CREATE_USER {
                Name: "Chandra".into(),
                ..Default::default()
            },
        )
        .unwrap();
    const QUEST: i32 = 825201;
    db.lock()
        .accept_quest(
            1,
            tera_database::QuestStart {
                id: QUEST,
                step: 1,
                target_count: 2,
            },
        )
        .unwrap();
    put(
        &temp,
        "quests.json",
        r#"[{
            "QuestId":825201,"IsMission":false,"Title":"Shared patrol",
            "Tasks":[{"Id":1,"Kind":2,"Objectives":[{}]}],
            "StartingItems":[{"ItemId":81258,"Amount":1}]
        }]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 3).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let mut chandra = TestClient::connect(address, "third", 3).await;

    alice.send(C_REQUEST_SHARE_QUEST { QuestId: QUEST }).await;
    assert!(
        alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message
            == sysmsg::format("SMT_QUEST_SHARE_MESSAGE4", &[])
    );
    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: 4,
            ..Default::default()
        })
        .await;
    let invite = boris.receive_next::<S_REQUEST_CONTRACT>().await;
    boris
        .send(C_ACCEPT_CONTRACT {
            Type: 4,
            Id: invite.Id,
        })
        .await;
    alice.receive_next::<S_PARTY_MEMBER_LIST>().await;
    boris.receive_next::<S_PARTY_MEMBER_LIST>().await;

    async fn offer(alice: &mut TestClient, boris: &mut TestClient) {
        alice.send(C_REQUEST_SHARE_QUEST { QuestId: QUEST }).await;
        // The client names the quest itself, in its own language.
        for (client, text, name) in [
            (alice, "SMT_QUEST_SHARE_MESSAGE2", "Boris"),
            (boris, "SMT_QUEST_SHARE_MESSAGE1", "Alice"),
        ] {
            let told = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
            assert!(told.starts_with(&sysmsg::format(text, &[])), "{told}");
            for (key, value) in [("QuestName", "@quest:825201001"), ("UserName", name)] {
                assert!(told.contains(&format!("\u{b}{key}\u{b}{value}")), "{told}");
            }
        }
    }

    async fn answer(client: &mut TestClient, accept: bool) {
        client.send(C_ANS_QUEST_SHARE { Accept: accept }).await;
        client
            .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
            .await;
        client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
    }

    // Only the recipient's native answer counts, and a declined offer is gone.
    offer(&mut alice, &mut boris).await;
    answer(&mut chandra, true).await;
    answer(&mut boris, false).await;
    answer(&mut boris, true).await;
    assert!(db.lock().quest_journal(2).unwrap().is_empty());
    assert!(db.lock().quest_journal(3).unwrap().is_empty());

    // Leaving the party revokes the offer.
    offer(&mut alice, &mut boris).await;
    alice.send(C_LEAVE_PARTY::default()).await;
    boris.receive_next::<S_LEAVE_PARTY>().await;
    answer(&mut boris, true).await;
    assert!(db.lock().quest_journal(2).unwrap().is_empty());

    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: 4,
            ..Default::default()
        })
        .await;
    let invite = boris.receive_next::<S_REQUEST_CONTRACT>().await;
    boris
        .send(C_ACCEPT_CONTRACT {
            Type: 4,
            Id: invite.Id,
        })
        .await;
    alice.receive_next::<S_PARTY_MEMBER_LIST>().await;
    boris.receive_next::<S_PARTY_MEMBER_LIST>().await;

    offer(&mut alice, &mut boris).await;
    boris.send(C_ANS_QUEST_SHARE { Accept: true }).await;
    let journal = boris.receive_next::<S_QUEST_INFO>().await;
    assert_eq!((journal.Quests[0].Id, journal.Quests[0].Step), (QUEST, 1));
    let inventory = boris.receive_next::<S_ITEMLIST>().await;
    assert!(inventory.Items.iter().any(|item| item.Id == 81258));
    // The answered offer is gone.
    answer(&mut boris, true).await;
    assert_eq!(db.lock().quest_journal(2).unwrap()[0].id, QUEST);
    assert!(db.lock().quest_journal(3).unwrap().is_empty());

    for client in [&mut chandra, &mut boris, &mut alice] {
        client.write(frame(opcode::C_EXIT, &[]).unwrap()).await;
        client.receive_next::<S_EXIT>().await;
        client.stream.shutdown().await.unwrap();
    }
    drop((alice, boris, chandra));
    server.await.unwrap();
}

#[tokio::test]
async fn journal_and_passives_restore_saved_state_and_abandon_only_active_owned_quests() {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = test_store(&database);
    {
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection
            .execute_batch(
                "INSERT INTO character_quests (character_id, quest_id, step, progress, completed)
             VALUES (1, 825001, 2, 6, 0), (1, 825002, 1, 1, 1), (2, 825001, 2, 4, 0),
                    (1, 825003, 0, 3, 0);
             INSERT INTO quest_objective_progress VALUES (1, 825001, 2, 0, 2), (1, 825001, 2, 1, 4);
             INSERT INTO character_learned_skills VALUES (1, 9100900), (1, 10200);",
            )
            .unwrap();
    }
    put(
        &temp,
        "quests.json",
        r#"[
            {"QuestId":825001,"IsMission":false,"Tasks":[{"Id":2,"Kind":2,"Objectives":[{},{}]}]},
            {"QuestId":825002,"IsMission":true,"Tasks":[]},
            {"QuestId":825003,"IsMission":false,"Tasks":[
                 {"Id":1,"NextId":5,"Kind":2,"Objectives":[]},
                 {"Id":5,"Kind":1,"Objectives":[{}]}
            ]}
        ]"#,
    );
    put(
        &temp,
        "class_skills.json",
        r#"{
          "0":[
            {"SkillId":10100,"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1},
            {"SkillId":10200,"RequiredLevel":1,"IsActive":false,"Race":-1,"Gender":-1},
            {"SkillId":10300,"RequiredLevel":5,"IsActive":true,"Race":-1,"Gender":-1}
          ],
          "-1":[
            {"SkillId":20100,"RequiredLevel":1,"IsActive":false,"Race":0,"Gender":0},
            {"SkillId":20200,"RequiredLevel":1,"IsActive":false,"Race":1,"Gender":-1}
          ]
        }"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 4).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let skills: Vec<_> = alice
        .skills
        .Skills
        .iter()
        .map(|skill| (skill.Id, skill.Active))
        .collect();
    assert_eq!(
        skills,
        [
            (10100, true),
            (10200, false),
            (20100, false),
            (9100900, true)
        ]
    );
    assert_eq!(alice.completed.Missions[0].QuestId, 825002);
    assert_eq!(
        (alice.journal.Quests[0].Id, alice.journal.Quests[0].Step),
        (825001, 2)
    );
    assert_eq!(
        alice.journal.Quests[0]
            .Goals
            .iter()
            .map(|goal| goal.Count)
            .collect::<Vec<_>>(),
        [2, 4]
    );
    assert_eq!(alice.journal.Quests[1].Step, 5);

    alice
        .send(C_TOGGLE_TASK_INFO_WINDOW {
            IsGroup: true,
            Show: false,
            ..Default::default()
        })
        .await;
    assert_eq!(
        alice.receive::<S_TOGGLE_TASK_INFO_WINDOW>().await.QuestId,
        825001
    );
    assert_eq!(
        alice.receive::<S_TOGGLE_TASK_INFO_WINDOW>().await.QuestId,
        825003
    );
    alice
        .send(C_TOGGLE_TASK_INFO_WINDOW {
            Id: 825003,
            Show: true,
            ..Default::default()
        })
        .await;
    assert!(alice.receive::<S_TOGGLE_TASK_INFO_WINDOW>().await.Show);
    alice
        .send(C_CANCEL_QUEST {
            Quests: vec![
                QuestCancelEntry { QuestId: 825002 },
                QuestCancelEntry { QuestId: 825003 },
            ],
        })
        .await;
    alice.expect(opcode::S_CLEAR_QUEST_INFO).await;
    alice
        .expect(opcode::S_CLEAR_WORLD_QUEST_VILLAGER_INFO)
        .await;
    assert_eq!(
        alice
            .receive::<S_COMPLETED_MISSION_INFO>()
            .await
            .Missions
            .len(),
        1
    );
    let active = alice.receive::<S_QUEST_INFO>().await.Quests;
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].Id, 825001);
    assert!(!active[0].ShowTracker);
    let abandoned = alice.receive::<S_DELETE_QUEST>().await;
    assert_eq!((abandoned.Id, abandoned.Cancelled), (825003, true));
    let quest = [("QuestName", "@quest:825003001")];
    assert_eq!(
        alice.receive::<S_SYSTEM_MESSAGE>().await.Message,
        sysmsg::format("SMT_CANCEL_QUEST", &quest)
    );
    // A reconnect must restore the hidden tracker state from SQLite.
    // The second character's preferences remain independent.
    alice
        .write(frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap())
        .await;
    alice.expect(opcode::S_PREPARE_RETURN_TO_LOBBY).await;
    alice.expect(opcode::S_RETURN_TO_LOBBY).await;
    drop(alice);
    let mut alice = TestClient::connect(address, "first", 1).await;
    assert_eq!(alice.journal.Quests.len(), 1);
    assert_eq!(alice.journal.Quests[0].Id, 825001);
    assert!(!alice.journal.Quests[0].ShowTracker);
    let mut boris = TestClient::connect(address, "second", 2).await;
    assert_eq!(boris.journal.Quests[0].Id, 825001);
    assert!(boris.journal.Quests[0].ShowTracker);
    alice.expect(opcode::S_SPAWN_USER).await;
    boris.expect(opcode::S_SPAWN_USER).await;
    drop(boris);
    alice.expect(opcode::S_DESPAWN_USER).await;
    alice
        .send(C_TOGGLE_TASK_INFO_WINDOW {
            Id: 825001,
            Show: true,
            ..Default::default()
        })
        .await;
    assert!(alice.receive::<S_TOGGLE_TASK_INFO_WINDOW>().await.Show);
    alice
        .write(frame(opcode::C_RETURN_TO_LOBBY, &[]).unwrap())
        .await;
    alice.expect(opcode::S_PREPARE_RETURN_TO_LOBBY).await;
    alice.expect(opcode::S_RETURN_TO_LOBBY).await;
    drop(alice);
    let mut alice = TestClient::connect(address, "first", 1).await;
    assert!(alice.journal.Quests[0].ShowTracker);
    alice
        .send(C_TOGGLE_TASK_INFO_WINDOW {
            Id: 825001,
            Show: false,
            ..Default::default()
        })
        .await;
    assert!(!alice.receive::<S_TOGGLE_TASK_INFO_WINDOW>().await.Show);

    alice
        .send(C_CANCEL_QUEST {
            Quests: vec![QuestCancelEntry { QuestId: 825001 }],
        })
        .await;
    alice.expect(opcode::S_CLEAR_QUEST_INFO).await;
    alice
        .expect(opcode::S_CLEAR_WORLD_QUEST_VILLAGER_INFO)
        .await;
    alice.expect(opcode::S_COMPLETED_MISSION_INFO).await;
    assert!(alice.receive::<S_QUEST_INFO>().await.Quests.is_empty());
    alice.expect(opcode::S_DELETE_QUEST).await;
    alice.expect(opcode::S_SYSTEM_MESSAGE).await;

    // The world session remains healthy after the tracker round trips.
    drop(alice);
    server.await.unwrap();
    let connection = rusqlite::Connection::open(&database).unwrap();
    let remaining: i32 = connection.query_row(
        "SELECT count(*) FROM quest_objective_progress WHERE character_id=1 AND quest_id=825001",
        [],
        |row| row.get(0),
    )
    .unwrap();
    assert_eq!(remaining, 0);
    let hidden: i32 = connection
        .query_row(
            "SELECT count(*) FROM character_hidden_quests WHERE character_id=1 AND quest_id=825001",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(hidden, 0);
}

#[tokio::test]
async fn new_character_gets_lobby_starter_gear_full_vitals_and_opening_quest() {
    for npc_count in [0, 12] {
        verify_onboarding(npc_count).await;
    }
}

async fn verify_onboarding(npc_count: usize) {
    let temp = tempfile::tempdir().unwrap();
    let database = temp.path().join("test.db");
    let db = Arc::new(Mutex::new(Store::open(&database).unwrap()));
    // The same loadout must be available regardless of NPC catalog size.
    let mut npcs_tsv = String::from(
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tunused\tisVillager\tname\n",
    );
    for id in 1..=npc_count {
        npcs_tsv.push_str(&format!("599\t{id}\t0\t1\t1000\t0\t1\tNpc{id}\n"));
    }
    put(&temp, "npcs.tsv", npcs_tsv);
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":59901,"IsMission":true,"Tasks":[{"Id":1,"NextId":2,"Kind":1,"Objectives":[{"RequiredCount":1}]}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let catalog = Arc::new(catalog);
    let (address, server) = host_test_world(db, catalog, None, 1).await;

    let mut client = TestClient::handshake(address).await;
    let mut login = vec![10, 0, 0, 0, 0, 0];
    login.extend("hero".encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    client
        .write(frame(opcode::C_LOGIN_ARBITER, &login).unwrap())
        .await;
    client.expect(opcode::S_LOADING_SCREEN_CONTROL_INFO).await;
    client.expect(opcode::S_REMAIN_PLAY_TIME).await;
    client.expect(opcode::S_LOGIN_ARBITER).await;
    client.expect(opcode::S_LOGIN_ACCOUNT_INFO).await;

    // Classes, races and genders that do not exist are refused.
    for (class, race, gender) in [(13, 0, 0), (-1, 0, 0), (40, 0, 0), (3, 6, 0), (3, 0, 2)] {
        client
            .send(C_CREATE_USER {
                Name: "Anothertest".into(),
                Class: class,
                Race: race,
                Gender: gender,
                ..Default::default()
            })
            .await;
        let refused = client.expect(opcode::S_CREATE_USER).await;
        assert_eq!(refused[4], 0);
    }

    // Create a Berserker (class 3) and immediately inspect Character Select.
    client
        .send(C_CREATE_USER {
            Name: "Anothertest".into(),
            Class: 3,
            ..Default::default()
        })
        .await;
    let created = client.expect(opcode::S_CREATE_USER).await;
    assert_eq!(created[4], 1);

    client
        .write(frame(opcode::C_GET_USER_LIST, &[]).unwrap())
        .await;
    let list = client.receive::<S_GET_USER_LIST>().await;
    assert_eq!(list.Characters.len(), 1);
    let ch = &list.Characters[0];
    let (max_hp, max_mp) = tera_database::class_max_vitals(3, 1);
    assert_eq!((ch.Hp, ch.Mp), (max_hp, max_mp));
    let eq = |index: usize| {
        u32::from_le_bytes(ch.Equipment[index * 4..index * 4 + 4].try_into().unwrap())
    };
    assert_eq!((eq(0), eq(3), eq(4), eq(5)), (10004, 15001, 15002, 15003));

    // Enter zone 5 and verify full HP/MP, starter gear + potions, intro movie 3001, and quest 59901.
    client
        .write(frame(opcode::C_SELECT_USER, &ch.Id.to_le_bytes()).unwrap())
        .await;
    client.expect(opcode::S_SELECT_USER).await;
    client.expect(opcode::S_LOGIN).await;
    client.expect(opcode::S_LOAD_TOPO).await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    client.expect(opcode::S_SPAWN_ME).await;
    client.expect(opcode::S_CURRENT_CHANNEL).await;
    client.expect(opcode::S_SERVER_TIME).await;
    client.expect(opcode::S_GUARD_PK_POLICY).await;
    let stats = client.receive::<S_PLAYER_STAT_UPDATE>().await;
    assert_eq!(
        (stats.Hp, stats.MaxHp, stats.Mp, stats.MaxMp),
        (max_hp, max_hp, max_mp, max_mp)
    );
    client.expect(opcode::S_PLAYER_CHANGE_STAMINA).await;
    let mp_pkt = client.receive::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!((mp_pkt.Current, mp_pkt.Max), (max_mp, max_mp));
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    assert_eq!(bag.Items.len(), 2);
    let gear = client.receive::<S_ITEMLIST>().await;
    assert_eq!(gear.Items.len(), 4);
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    client.expect(opcode::S_SKILL_LIST).await;
    let movie = client.receive::<S_PLAY_MOVIE>().await;
    assert_eq!(movie.Movie, 3001);
    client.expect(opcode::S_CLEAR_QUEST_INFO).await;
    client
        .expect(opcode::S_CLEAR_WORLD_QUEST_VILLAGER_INFO)
        .await;
    client.expect(opcode::S_COMPLETED_MISSION_INFO).await;
    let journal = client.receive::<S_QUEST_INFO>().await;
    assert_eq!(journal.Quests.len(), 1);
    assert_eq!((journal.Quests[0].Id, journal.Quests[0].Step), (59901, 1));
    client.expect(opcode::S_DAILY_QUEST_COMPLETE_COUNT).await;

    drop(client);
    server.await.unwrap();
}

async fn connect_party(address: std::net::SocketAddr) -> (TestClient, TestClient) {
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    alice
        .send(C_REQUEST_CONTRACT {
            Name: "Boris".into(),
            Type: 4,
            ..Default::default()
        })
        .await;
    let invite = boris.receive_next::<S_REQUEST_CONTRACT>().await;
    boris
        .send(C_ACCEPT_CONTRACT {
            Type: 4,
            Id: invite.Id,
        })
        .await;
    alice.receive_next::<S_PARTY_MEMBER_LIST>().await;
    boris.receive_next::<S_PARTY_MEMBER_LIST>().await;
    (alice, boris)
}

#[tokio::test]
async fn acknowledged_transfer_preserves_party_membership() {
    let (address, server) = start_test_world(None).await;
    let (mut alice, mut boris) = connect_party(address).await;
    alice.unstuck().await;
    alice.receive_next::<S_LOAD_TOPO>().await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    alice.receive_next::<S_SPAWN_ME>().await;
    let markers = vec![PartyMarker {
        Color: 2,
        Target: 42,
    }];
    alice
        .send(C_PARTY_MARKER {
            Markers: markers.clone(),
        })
        .await;
    assert_eq!(
        boris.receive_next::<S_PARTY_MARKER>().await.Markers,
        markers
    );
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn disconnect_during_transfer_reaches_the_party() {
    let (address, server) = start_test_world(None).await;
    let (mut alice, mut boris) = connect_party(address).await;
    alice.unstuck().await;
    alice.receive_next::<S_LOAD_TOPO>().await;
    // The old presence has gone, but the party still owns this session until disconnect.
    drop(alice);
    let gone = boris.receive_next::<S_LOGOUT_PARTY_MEMBER>().await;
    assert_eq!(gone.PlayerId, 1);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn party_members_see_each_others_abnormalities() {
    let (address, server) = start_test_world(None).await;
    let (mut alice, mut boris) = connect_party(address).await;

    alice
        .send(C_CHAT {
            Channel: 0,
            Message: "/@abnormality 98270001 300".into(),
        })
        .await;
    let update = boris.receive_next::<S_PARTY_MEMBER_BUFF_UPDATE>().await;
    assert_eq!(update.PlayerId, 1);
    assert_eq!(update.Abnormalities.len(), 1);
    let buff = &update.Abnormalities[0];
    assert_eq!(buff.Id, 98270001);
    assert!((1..=300).contains(&buff.Duration), "{}", buff.Duration);
    // The expiry clears the member's buff row.
    let cleared = boris.receive_next::<S_PARTY_MEMBER_BUFF_UPDATE>().await;
    assert_eq!((cleared.PlayerId, cleared.Abnormalities.len()), (1, 0));
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn complete_quest_query_answers_whether_the_quest_is_completed() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    for id in [7001, 7002] {
        db.lock()
            .accept_quest(
                1,
                tera_database::QuestStart {
                    id,
                    step: 1,
                    target_count: 1,
                },
            )
            .unwrap();
    }
    assert!(
        db.lock()
            .complete_quest_at_step(1, 7001, 1, &Default::default(), &[])
            .unwrap()
    );
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":7001,"IsMission":false,"Tasks":[{"Id":1,"Kind":1}]},
            {"QuestId":7002,"IsMission":false,"Tasks":[{"Id":1,"Kind":1}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    for (quest, completed) in [(7001, true), (7002, false), (7003, false)] {
        client.send(C_COMPLETE_QUEST { QuestId: quest }).await;
        let reply = client.receive_next::<S_COMPLETE_QUEST>().await;
        assert_eq!(reply.Completed, completed, "quest {quest}");
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn leader_party_markers_reach_every_member_and_others_are_ignored() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(&temp, "quests.json", "[]");
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 3).await;
    let (mut alice, mut boris) = connect_party(address).await;

    let markers = vec![
        PartyMarker {
            Color: 1,
            Target: 0x0101_0000_0000_0042,
        },
        PartyMarker {
            Color: 3,
            Target: 0x0101_0000_0000_0043,
        },
    ];
    alice
        .send(C_PARTY_MARKER {
            Markers: markers.clone(),
        })
        .await;
    assert_eq!(
        alice.receive_next::<S_PARTY_MARKER>().await.Markers,
        markers
    );
    assert_eq!(
        boris.receive_next::<S_PARTY_MARKER>().await.Markers,
        markers
    );

    // Only the leader marks targets.
    boris
        .send(C_PARTY_MARKER {
            Markers: Vec::new(),
        })
        .await;
    for frame in boris.frames_after(&mut alice).await {
        assert_ne!(field_u16(&frame, 2).unwrap(), S_PARTY_MARKER::OPCODE);
    }

    // Who goes to another map or comes back into the game still sees them.
    console(&mut boris, "/@teleport 7001 100 200 300").await;
    arrive(&mut boris).await;
    let shown = boris.receive_next::<S_PARTY_MARKER>().await;
    assert_eq!(shown.Markers, markers);
    drop(boris);
    alice.receive_next::<S_LOGOUT_PARTY_MEMBER>().await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let shown = boris.receive_next::<S_PARTY_MARKER>().await;
    assert_eq!(shown.Markers, markers);

    // An endless list changes nothing.
    let many = vec![markers[0].clone(); 33];
    alice.send(C_PARTY_MARKER { Markers: many }).await;
    for frame in alice.frames_after(&mut boris).await {
        assert_ne!(field_u16(&frame, 2).unwrap(), S_PARTY_MARKER::OPCODE);
    }
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn tutorial_tips_stay_hidden_once_the_character_declines_them() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(&temp, "quests.json", "[]");
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.send(C_SIMPLE_TIP_REPEAT_CHECK { Tip: 42 }).await;
    let shown = client.receive_next::<S_SIMPLE_TIP_REPEAT_CHECK>().await;
    assert_eq!((shown.Tip, shown.Hide), (42, false));
    client.send(C_SIMPLE_TIP_DONT_REPEAT { Tip: 42 }).await;
    client.send(C_SIMPLE_TIP_REPEAT_CHECK { Tip: 42 }).await;
    assert!(
        client
            .receive_next::<S_SIMPLE_TIP_REPEAT_CHECK>()
            .await
            .Hide
    );
    client.send(C_SIMPLE_TIP_REPEAT_CHECK { Tip: 43 }).await;
    assert!(
        !client
            .receive_next::<S_SIMPLE_TIP_REPEAT_CHECK>()
            .await
            .Hide
    );
    assert!(db.lock().tip_hidden(1, 42).unwrap());
    assert!(!db.lock().tip_hidden(2, 42).unwrap());
    drop(client);
    server.await.unwrap();
}

/// "Skip this for now" finishes the rest of the quest's jump group with its rewards, but only on
/// an account that already has a level 70 character.
#[tokio::test]
async fn skipping_the_opening_quests_completes_their_group_and_pays_the_rewards() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    for (id, done) in [(59901, true), (59902, false)] {
        db.lock()
            .accept_quest(
                1,
                tera_database::QuestStart {
                    id,
                    step: 1,
                    target_count: 1,
                },
            )
            .unwrap();
        if done {
            assert!(
                db.lock()
                    .complete_quest_at_step(1, id, 1, &Default::default(), &[])
                    .unwrap()
            );
        }
    }
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":59901,"IsMission":false,"Tasks":[{"Id":1,"Kind":1}],
             "Rewards":[{"Exp":0,"Money":1000,"Items":[]}]},
            {"QuestId":59902,"IsMission":false,"Tasks":[{"Id":1,"Kind":1}],
             "Rewards":[{"Exp":0,"Money":20,"Items":[]}]},
            {"QuestId":59911,"IsMission":false,"RequiredQuestId":59902,
             "Tasks":[{"Id":1,"Kind":1}],
             "Rewards":[{"Exp":0,"Money":3,"Items":[{"ItemId":143,"Amount":1}]}]},
            {"QuestId":59999,"IsMission":false,"RequiredQuestId":59911,
             "Tasks":[{"Id":1,"Kind":1,"Objectives":[{}]}]}]"#,
    );
    let completed = |db: &Database| {
        db.lock()
            .quest_journal(1)
            .unwrap()
            .into_iter()
            .map(|row| (row.id, row.completed))
            .collect::<Vec<_>>()
    };
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let money = |db: &Database| db.lock().progression(1).unwrap().unwrap().money;
    let before = money(&db);

    // No veteran character on the account: nothing happens.
    client.send(C_JUMP_QUEST { QuestId: 59902 }).await;
    client.send(C_COMPLETE_QUEST { QuestId: 59902 }).await;
    assert!(!client.receive_next::<S_COMPLETE_QUEST>().await.Completed);

    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET level=70 WHERE id=1", [])
        .unwrap();
    client.send(C_JUMP_QUEST { QuestId: 59902 }).await;
    client.send(C_COMPLETE_QUEST { QuestId: 59911 }).await;
    assert_eq!(client.receive_next::<S_DELETE_QUEST>().await.Id, 59902);
    assert!(client.receive_next::<S_COMPLETE_QUEST>().await.Completed);
    assert_eq!(money(&db) - before, 23);
    assert_eq!(
        completed(&db),
        [(59901, true), (59902, true), (59911, true), (59999, false)]
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn lost_quest_items_are_handed_out_again_only_for_the_active_task() {
    use tera_database::Container;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    // Task 4 of quest 605 delivers item 5062.
    let start = tera_database::QuestStart {
        id: 605,
        step: 3,
        target_count: 1,
    };
    db.lock().accept_quest(1, start).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::default(), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let sql = |sql: &str| {
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch(sql)
            .unwrap()
    };
    let owned = |container| {
        let items = db.lock().items(1, container).unwrap();
        items.iter().filter(|item| item.template == 5062).count()
    };
    async fn ask(client: &mut TestClient, quest: i32, task: i32) {
        client
            .send(C_REQUEST_QUEST_BACKUP_ITEM {
                QuestId: quest,
                TaskId: task,
            })
            .await;
    }
    /// The server has nothing to say to the requests before.
    async fn silence(client: &mut TestClient) {
        client
            .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
            .await;
        client.expect(opcode::S_RESPONSE_GAMESTAT_PONG).await;
    }

    // Not yet at that task, a task without such items, and a quest the player does not have.
    ask(&mut client, 605, 4).await;
    ask(&mut client, 605, 3).await;
    ask(&mut client, 903, 7).await;
    silence(&mut client).await;
    assert_eq!(owned(Container::Inventory), 0);

    sql("UPDATE character_quests SET step=4 WHERE quest_id=605");
    // A full bag is named, and nothing changes.
    let slots = db.lock().container_slots(1, Container::Inventory).unwrap();
    let stock: Vec<_> = (0..slots).map(|slot| (100 + slot, 1)).collect();
    db.lock().exchange(1, &stock, 0).unwrap().unwrap();
    ask(&mut client, 605, 4).await;
    assert_eq!(
        client.receive::<S_SYSTEM_MESSAGE>().await.Message,
        format!("@{}", tera_protocol::sysmsg::id("SMT_INVEN_FULL").unwrap())
    );
    assert_eq!(owned(Container::Inventory), 0);

    // With a free slot the item comes back, once.
    db.lock().exchange(1, &[(103, -1)], 0).unwrap().unwrap();
    ask(&mut client, 605, 4).await;
    ask(&mut client, 605, 4).await;
    client.expect(opcode::S_INVEN_USERDATA).await;
    let bag = client.receive::<S_ITEMLIST>().await;
    let item = bag.Items.iter().find(|item| item.Id == 5062).unwrap();
    assert_eq!((item.Amount, item.Slot), (1, 3));
    client.expect(opcode::S_ITEMLIST).await;
    client.expect(opcode::S_USER_ITEMLEVEL_INFO).await;
    let changed = client.receive::<S_INVEN_CHANGEDSLOT>().await;
    assert_eq!(changed.Slots.len(), 1);
    assert_eq!(changed.Slots[0].Slot, 3);
    silence(&mut client).await;
    assert_eq!(owned(Container::Inventory), 1);

    // An item in the bank is not lost.
    sql("UPDATE inventory_items SET container=100 WHERE item_id=5062");
    ask(&mut client, 605, 4).await;
    silence(&mut client).await;
    assert_eq!(
        (owned(Container::Inventory), owned(Container::Vault)),
        (0, 1)
    );

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_recovered_item_players_could_trade_is_bound_and_cannot_be_mailed() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    // Both quests are at a task that hands items out again; only 5062 is untradable.
    for (id, step) in [(605, 4), (50532, 3)] {
        let start = tera_database::QuestStart {
            id,
            step,
            target_count: 1,
        };
        db.lock().accept_quest(1, start).unwrap();
    }
    put(
        &temp,
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},"untradable":[5062]}"#,
    );
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut bag = S_ITEMLIST::default();
    for (quest, task) in [(605, 4), (50532, 3)] {
        client
            .send(C_REQUEST_QUEST_BACKUP_ITEM {
                QuestId: quest,
                TaskId: task,
            })
            .await;
        bag = client.receive_next::<S_ITEMLIST>().await;
        client.expect(opcode::S_ITEMLIST).await;
    }
    let bound: Vec<_> = bag
        .Items
        .iter()
        .map(|item| (item.Id, item.SoulboundStatus))
        .collect();
    assert_eq!(bound, [(5062, 0), (80407, 1)]);

    client
        .send(C_REQUEST_CONTRACT {
            Type: 8,
            ..Default::default()
        })
        .await;
    let contract = client.receive_next::<S_REQUEST_CONTRACT>().await.Id;
    client
        .send(C_SET_SEND_PARCEL_TYPE {
            ContractId: contract,
            Type: 1,
        })
        .await;
    client
        .send(C_SET_SEND_PARCEL_ITEM {
            ContractId: contract,
            DbId: bag.Items[1].DbId,
            ItemId: 80407,
            Amount: 1,
        })
        .await;
    let refused =
        tera_protocol::sysmsg::format("SMT_CANNOT_PARCEL_THISITEM", &[("ItemName", "@item:80407")]);
    assert_eq!(
        client.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        refused
    );
    assert!(!client.receive::<S_SET_SEND_PARCEL_ITEM>().await.Success);
    drop(client);
    server.await.unwrap();
}
