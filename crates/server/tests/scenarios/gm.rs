// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Sends `command` through chat and reads until its confirmation line. Returns the opcodes sent
/// before the confirmation and the confirmation text.
pub(super) async fn run(client: &mut TestClient, command: &str) -> (Vec<u16>, String) {
    client
        .send(C_CHAT {
            Message: command.into(),
            Channel: 0,
        })
        .await;
    let mut seen = Vec::new();
    loop {
        let packet = client.read().await;
        let code = field_u16(&packet, 2).unwrap();
        if code == opcode::S_CHAT {
            let chat = S_CHAT::decode(&packet).unwrap();
            return (seen, chat.Message);
        }
        seen.push(code);
    }
}

#[tokio::test]
async fn gm_commands_change_level_quests_vitals_and_guards_over_encrypted_transport() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    put(
        &temp,
        "quests.json",
        r#"[{"QuestId":59901,"IsMission":false,"Tasks":[
            {"Id":1,"NextId":2,"Kind":15,"Objectives":[{"SkillId":220100,"RequiredCount":1}]},
            {"Id":2,"NextId":3,"Kind":15,"Objectives":[{"SkillId":220100,"RequiredCount":1}]},
            {"Id":3,"Kind":15,"Objectives":[{"SkillId":220100,"RequiredCount":1}]}
        ]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    let (seen, message) = run(&mut client, "/@level 70").await;
    assert!(message.contains("Level 1 -> 70"), "{message}");
    assert!(seen.contains(&opcode::S_USER_LEVELUP));
    assert!(seen.contains(&opcode::S_PLAYER_CHANGE_EXP));
    let (_, message) = run(&mut client, "/@level 71").await;
    assert!(message.contains("between 1 and 70"), "{message}");

    let (_, message) = run(&mut client, "/@start_quest 59901").await;
    assert!(message.contains("task 1"), "{message}");
    let (_, message) = run(&mut client, "/@next_task 59901").await;
    assert!(message.contains("task 2"), "{message}");
    let (_, message) = run(&mut client, "/@jump_task 59901 3").await;
    assert!(message.contains("task 3"), "{message}");
    let (_, message) = run(&mut client, "/@next_task 59901").await;
    assert!(message.contains("last task"), "{message}");
    let (_, message) = run(&mut client, "/@get_quest 59901").await;
    assert!(message.contains("task 3"), "{message}");
    let (_, message) = run(&mut client, "/@complete_all_quest").await;
    assert!(message.contains("Completed 1 of 1"), "{message}");

    let (_, message) = run(&mut client, "/@nodie on").await;
    assert!(message.contains("HP stays above 0"), "{message}");
    let (_, message) = run(&mut client, "/@nodie on").await;
    assert!(message.contains("HP stays above 0"), "{message}");
    let (_, message) = run(&mut client, "/@nocool maybe").await;
    assert!(message.contains("on or off"), "{message}");
    let (seen, _) = run(&mut client, "/@killme").await;
    assert!(seen.contains(&opcode::S_CREATURE_LIFE));
    assert!(seen.contains(&opcode::S_SHOW_DEAD_UI));
    let (seen, message) = run(&mut client, "/@resurrection").await;
    assert!(seen.contains(&opcode::S_CREATURE_LIFE), "{message}");

    let (_, message) = run(&mut client, "/@start_quest 59901").await;
    assert!(message.contains("task 1"), "{message}");
    let (_, message) = run(&mut client, "/@clear_quest").await;
    assert!(message.contains("Forgot 1 quests"), "{message}");
    let (_, message) = run(&mut client, "/@start_quest 59901").await;
    assert!(message.contains("task 1"), "{message}");
    let (_, message) = run(&mut client, "/@complete_all_quest").await;
    assert!(message.contains("Completed 1 of 1"), "{message}");
    let (_, message) = run(&mut client, "/@setmoney 5000").await;
    assert!(message.contains("5000 copper"), "{message}");
    let (_, message) = run(&mut client, "/@makemoney 250").await;
    assert!(message.contains("5250 copper"), "{message}");
    let (_, message) = run(&mut client, "/@dr_open").await;
    assert!(message.contains("not implemented yet"), "{message}");
    let (_, message) = run(&mut client, "/@no_such_command").await;
    assert!(message.contains("Unknown GM command"), "{message}");

    drop(client);
    server.await.unwrap();

    let store = Store::open(&path).unwrap();
    let progression = store.progression(1).unwrap().unwrap();
    assert_eq!((progression.level, progression.money), (70, 5250));
    let quest = &store.quest_journal(1).unwrap()[0];
    assert_eq!((quest.id, quest.completed), (59901, true));
}

#[tokio::test]
async fn saved_positions_teleport_players() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let catalog = Arc::new(RuntimeCatalog::default());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;

    for name in ["Home", "Camp"] {
        alice
            .send(C_ADD_TELEPORT_TO_POS_LIST { Name: name.into() })
            .await;
    }
    alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
    let list = alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
    assert_eq!(list.Locations.len(), 2);
    for (index, name) in [(0, " Cottage "), (0, "  "), (7, "Nowhere")] {
        alice
            .send(C_RENAME_TELEPORT_TO_POS_LIST {
                Name: name.into(),
                Index: index,
            })
            .await;
        let list = alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
        let names = Vec::from_iter(list.Locations.iter().map(|place| place.Name.as_str()));
        assert_eq!(names, ["Cottage", "Camp"]);
    }
    alice.send(C_DELETE_TELEPORT_TO_POS_LIST { Index: 0 }).await;
    let list = alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
    assert_eq!(list.Locations.len(), 1);
    assert_eq!(list.Locations[0].Name, "Camp");

    // The list holds 15 positions; the sixteenth is refused.
    for name in 2..=15 {
        alice
            .send(C_ADD_TELEPORT_TO_POS_LIST {
                Name: format!("Spot {name}"),
            })
            .await;
        let list = alice.receive_next::<S_LOAD_TELEPORT_TO_POS_LIST>().await;
        assert_eq!(list.Locations.len(), name);
    }
    alice
        .send(C_ADD_TELEPORT_TO_POS_LIST {
            Name: "One too many".into(),
        })
        .await;
    assert_eq!(
        alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        tera_protocol::sysmsg::format("SMT_TELEPORT_NO_MORE_TELEPORT_POSITION", &[])
    );

    alice.send(C_TELEPORT_TO_POS { Index: 0 }).await;
    assert_eq!(
        alice.receive_next::<S_LOAD_TOPO>().await.Zone,
        list.Locations[0].Zone
    );
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

/// Travels to continent 9017 and finishes loading it.
async fn enter_dungeon(client: &mut TestClient) {
    let (seen, _) = run(client, "/@teleport 9830 0 0 0").await;
    assert!(seen.contains(&opcode::S_LOAD_TOPO));
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
}

#[tokio::test]
async fn long_falls_hurt_on_landing_and_water_breaks_them() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let report = |z: f32, kind: i32| C_PLAYER_LOCATION {
        X: 16_260.0,
        Y: 1_253.0,
        Z: z,
        DestX: 16_260.0,
        DestY: 1_253.0,
        DestZ: z,
        MoveType: kind,
        ..Default::default()
    };
    // 410 down is within the free height, and water breaks any fall.
    for (z, kind) in [(1_000.0, 2), (590.0, 7), (3_000.0, 2), (0.0, 8), (0.0, 9)] {
        alice.send(report(z, kind)).await;
    }
    let (seen, _) = run(&mut alice, "/@set_pc_loc").await;
    assert!(!seen.contains(&opcode::S_CREATURE_CHANGE_HP));
    // 700 down is ten units of 30 past the free 400: 30% of the maximum HP.
    alice.send(report(1_000.0, 2)).await;
    alice.send(report(600.0, 10)).await;
    alice.send(report(300.0, 7)).await;
    let hurt = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
    let expected = (hurt.MaxHp as f64 * 0.3).ceil() as i64;
    assert_eq!(hurt.Diff, -expected);
    // A fall past the last unit of health kills.
    alice.send(report(9_000.0, 2)).await;
    alice.send(report(300.0, 7)).await;
    assert_eq!(alice.receive_next::<S_CREATURE_CHANGE_HP>().await.CurHp, 0);
    assert!(!alice.receive_next::<S_CREATURE_LIFE>().await.Alive);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn falling_below_a_floating_island_recalls_to_its_landing() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let (seen, _) = run(&mut alice, "/@teleport 2000 93000 -105000 13400").await;
    assert!(seen.contains(&opcode::S_LOAD_TOPO));
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let report = |z: f32| C_PLAYER_LOCATION {
        X: 93_000.0,
        Y: -105_000.0,
        Z: z,
        DestX: 93_000.0,
        DestY: -105_000.0,
        DestZ: z,
        ..Default::default()
    };
    // Just above the baseline (4000) nothing happens; past it the island takes the player
    // back to its landing (area/fall_teleport.tsv).
    alice.send(report(4_000.5)).await;
    let (seen, _) = run(&mut alice, "/@set_pc_loc").await;
    assert!(!seen.contains(&opcode::S_INSTANT_MOVE));
    alice.send(report(3_500.0)).await;
    let back = alice.receive_next::<S_INSTANT_MOVE>().await;
    assert_eq!([back.X, back.Y, back.Z], [93_020.0, -105_168.0, 13_381.0]);
    // Falling 2,000 above the baseline at 600 a second crosses it in about 3.3 s: the recall
    // comes then even though the client stops reporting.
    alice.send(report(6_000.0)).await;
    let started = tokio::time::Instant::now();
    alice.send(report(5_500.0)).await;
    let back = alice.receive_next::<S_INSTANT_MOVE>().await;
    assert_eq!(back.Z, 13_381.0);
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(3_000) && waited < Duration::from_millis(15_000),
        "{waited:?}"
    );
    drop(alice);
    server.await.unwrap();
}

/// 9830 allows two entries a day. Dying there leads back to its start without using one up.
#[tokio::test]
async fn revivals_inside_a_dungeon_are_not_new_entries() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    run(&mut alice, "/@teleport 9830 22984 -130320 12251").await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    assert_eq!(alice.receive_next::<S_ENTER_DUNGEON>().await.Id, 9830);

    for _ in 0..3 {
        run(&mut alice, "/@killme").await;
        alice.send(C_REVIVE_NOW::default()).await;
        let start = alice.receive_next::<S_LOAD_TOPO>().await;
        assert_eq!((start.Zone, start.X), (9830, 22_860.0));
        alice
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        alice.send(C_DUNGEON_COOL_TIME_LIST {}).await;
        let list = loop {
            let frame = alice.read().await;
            match field_u16(&frame, 2).unwrap() {
                opcode::S_ENTER_DUNGEON => panic!("the revival counted as an entry"),
                opcode::S_LOAD_TOPO => panic!("thrown out of the dungeon"),
                opcode::S_DUNGEON_COOL_TIME_LIST => {
                    break S_DUNGEON_COOL_TIME_LIST::decode(&frame).unwrap();
                }
                _ => {}
            }
        };
        let entry = list.Dungeons.iter().find(|row| row.Id == 9830).unwrap();
        assert_eq!(entry.EntriesDay, 1);
    }

    // Leaving and coming back is the second entry.
    for (zone, place) in [
        (5, "5 16260 1253 -4410"),
        (9830, "9830 22984 -130320 12251"),
    ] {
        run(&mut alice, &format!("/@teleport {place}")).await;
        alice
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        if zone == 9830 {
            assert_eq!(alice.receive_next::<S_ENTER_DUNGEON>().await.Id, 9830);
        }
    }
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn dungeon_entries_count_per_day_and_turn_away_the_extra_entry() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) =
        host_test_world(db.clone(), Arc::new(RuntimeCatalog::default()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // The profile window lists the clears of every dungeon with a clear condition.
    db.lock().record_dungeon_clear(1, 9781, 0).unwrap();
    alice
        .send(C_DUNGEON_CLEAR_COUNT_LIST {
            Name: "alice".into(),
            ..Default::default()
        })
        .await;
    let clears = alice.receive_next::<S_DUNGEON_CLEAR_COUNT_LIST>().await;
    assert_eq!(clears.PlayerId, 1);
    let lok = clears.Dungeons.iter().find(|row| row.Id == 9781).unwrap();
    assert_eq!((lok.Clears, lok.Rookie), (1, false));
    let other = clears.Dungeons.iter().find(|row| row.Id == 2105).unwrap();
    assert_eq!((other.Clears, other.Rookie), (0, true));
    // Celestial Arena allows two entries a day and counts them at the door.
    let left = async |alice: &mut TestClient| {
        alice.send(C_DUNGEON_COOL_TIME_LIST {}).await;
        let list = alice.receive_next::<S_DUNGEON_COOL_TIME_LIST>().await;
        let arena = list.Dungeons.iter().find(|dungeon| dungeon.Id == 9830);
        arena.unwrap().EntriesDay
    };
    let outside = async |alice: &mut TestClient| {
        let (seen, _) = run(alice, "/@teleport 5 16260 1253 -4410").await;
        assert!(seen.contains(&opcode::S_LOAD_TOPO));
        alice
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
    };
    // The client's button gives a new dungeon, but no entry.
    let reset = async |alice: &mut TestClient, answer: &str| {
        alice.send(C_RESET_ALL_DUNGEON {}).await;
        let answer = tera_protocol::sysmsg::format(answer, &[]);
        while alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message != answer {}
    };
    const DONE: &str = "SMT_RESET_DUNGEON_GET_OUT";
    reset(&mut alice, "SMT_YOU_CANT_RESET_DUNGEON_NO_NOTHING").await;
    // Whoever goes out and in again goes on with its run.
    for (anew, wanted) in [(false, 1), (false, 1), (true, 0)] {
        if anew {
            reset(&mut alice, DONE).await;
        }
        enter_dungeon(&mut alice).await;
        assert_eq!(alice.receive_next::<S_ENTER_DUNGEON>().await.Id, 9830);
        assert_eq!(left(&mut alice).await, wanted);
        // Not while somebody is inside.
        reset(&mut alice, "SMT_DUNGEON_CANT_RESET").await;
        outside(&mut alice).await;
    }
    reset(&mut alice, DONE).await;
    enter_dungeon(&mut alice).await;
    assert_eq!(
        alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message,
        tera_protocol::sysmsg::format("SMT_CANT_ENTER_DUNGEON_COUNT_LIMIT", &[])
    );
    // In front of the dungeon.
    assert_eq!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, 7031);
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;

    // A GM gives entries back.
    assert_eq!(left(&mut alice).await, 0);
    run(&mut alice, "/@reset_dungeon_enter_count").await;
    assert_eq!(left(&mut alice).await, 2);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn dungeons_turn_away_characters_below_their_level_or_item_level() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    // 3036 needs level 70 and item level 484.
    let try_enter = async |client: &mut TestClient| -> String {
        let (seen, _) = run(client, "/@teleport 3036 0 0 0").await;
        assert!(seen.contains(&opcode::S_LOAD_TOPO));
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        let refused = client.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        assert_eq!(client.receive_next::<S_LOAD_TOPO>().await.Zone, 7031);
        client
            .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
            .await;
        refused
    };
    let told = tera_protocol::sysmsg::format;
    let reason = told("SMT_ENTER_FAILED_REASON_LEVEL_OVER", &[("level", "70")]);
    assert_eq!(try_enter(&mut alice).await, reason);
    run(&mut alice, "/@level 70").await;
    let need = [("itemLevel", "484")];
    let reason = told("SMT_ENTER_FAILED_REASON_ITEMLEVEL_OVER", &need);
    assert_eq!(try_enter(&mut alice).await, reason);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn perfect_level_learns_the_skills_of_the_level_with_one_list() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "class_skills.json",
        r#"{"0":[
            {"SkillId":40100,"IsActive":true,"RequiredLevel":10,"Race":-1,"Gender":-1,"AutoLearn":false},
            {"SkillId":40200,"IsActive":true,"RequiredLevel":20,"Race":-1,"Gender":-1,"AutoLearn":false,"PrevSkillId":40100},
            {"SkillId":50100,"IsActive":true,"RequiredLevel":60,"Race":-1,"Gender":-1,"AutoLearn":false}]}"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let (_, message) = run(&mut client, "/@perfect_level 30").await;
    assert!(message.contains("-> 30. Learned 2 skills."), "{message}");
    assert_eq!(db.lock().learned_skills(1).unwrap(), [40100, 40200]);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_npc_commands_spawn_enrage_kill_and_remove_npcs() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "npcs.tsv",
        "header\n9\t92\t31\t1\t1000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t[]\n",
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let (_, message) = run(&mut alice, "/@spawnnpc 9:92 3").await;
    assert!(message.contains("Spawned 3 NPC(s)."), "{message}");
    let (_, message) = run(&mut alice, "/@spawnnpc 9:999").await;
    assert!(message.contains("not in the catalog"), "{message}");
    let (_, message) = run(&mut alice, "/@pausenpc 500").await;
    assert!(message.contains("3 NPC(s)"), "{message}");
    let (_, message) = run(&mut alice, "/@vaporize").await;
    assert!(message.contains("Removed NPC 9:92."), "{message}");
    let (_, message) = run(&mut alice, "/@kill 500").await;
    assert!(message.contains("2 NPC(s)"), "{message}");
    let (_, message) = run(&mut alice, "/@vaporize").await;
    assert!(message.contains("No NPC nearby."), "{message}");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_item_commands_list_delete_and_expand_the_inventory() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let (address, server) = host_test_world(db, Arc::new(RuntimeCatalog::default()), None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    run(&mut alice, "/@item_add 6552 5").await;
    let (_, message) = run(&mut alice, "/@item_list").await;
    assert!(message.contains("#6552x5"), "{message}");
    let (_, message) = run(&mut alice, "/@item_del 6552 3").await;
    assert!(message.contains("x3"), "{message}");
    let (_, message) = run(&mut alice, "/@item_list").await;
    assert!(message.contains("#6552x2"), "{message}");
    let (_, message) = run(&mut alice, "/@showinven Boris").await;
    assert!(message.contains("empty"), "{message}");
    let (_, message) = run(&mut alice, "/@increaseinvensize").await;
    assert!(message.contains("48 slots"), "{message}");
    let (_, message) = run(&mut alice, "/@increaseinvensize 72").await;
    assert!(message.contains("120 slots"), "{message}");
    let (_, message) = run(&mut alice, "/@increaseinvensize 8").await;
    assert!(message.contains("largest"), "{message}");
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_party_and_location_commands_form_parties_and_move_the_gm() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "npcs.tsv",
        "header\n9\t92\t31\t1\t1000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t[]\n",
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;

    let (_, message) = run(&mut alice, "/@make_party Boris").await;
    assert!(message.contains("1 member"), "{message}");
    assert_eq!(
        boris
            .receive_next::<S_PARTY_MEMBER_LIST>()
            .await
            .Members
            .len(),
        2
    );
    let (_, message) = run(&mut alice, "/@change_party_manager Boris").await;
    assert!(message.contains("done"), "{message}");
    assert_eq!(
        boris.receive_next::<S_CHANGE_PARTY_MANAGER>().await.Name,
        "Boris"
    );
    let (_, message) = run(&mut alice, "/@leave_party").await;
    assert!(message.contains("Left"), "{message}");

    let (_, message) = run(&mut alice, "/@set_pc_loc").await;
    assert!(message.contains("Saved location"), "{message}");
    // Coordinates may be pasted with their decimals, words may not.
    let (_, message) = run(&mut alice, "/@teleport 5 16260.75 -1253.5 x.5").await;
    assert!(message.contains("z must be a whole number"), "{message}");
    let (seen, message) = run(&mut alice, "/@teleport 5 16260.75 1253.5 -4410.0").await;
    assert!(message.contains("(16260, 1253, -4410)"), "{message}");
    assert!(seen.contains(&opcode::S_LOAD_TOPO));
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    alice.receive_next::<S_SPAWN_ME>().await;
    run(&mut alice, "/@spawnnpc 9:92").await;
    let (seen, message) = run(&mut alice, "/@jumpto 9 92").await;
    assert!(seen.contains(&opcode::S_LOAD_TOPO), "{message}");
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_damage_glyph_parcel_and_quest_failure_commands() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "npcs.tsv",
        "header\n9\t92\t31\t1\t1000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t[]\n",
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;

    run(&mut alice, "/@spawnnpc 9:92 2").await;
    let (_, message) = run(&mut alice, "/@damage 500 10").await;
    assert!(message.contains("to 2 NPC"), "{message}");

    let (seen, message) = run(&mut alice, "/@crest 25002").await;
    assert!(message.contains("25002"), "{message}");
    assert!(seen.contains(&opcode::S_CREST_INFO));
    let (_, message) = run(&mut alice, "/@clear_all_crest").await;
    assert!(message.contains("Forgot every glyph"), "{message}");

    let (_, message) = run(&mut alice, "/@parcel_send Boris 0 1 500").await;
    assert!(message.contains("to Boris"), "{message}");
    let (_, message) = run(&mut boris, "/@recv_all_parcel").await;
    assert!(message.contains("Received 1"), "{message}");
    let (_, message) = run(&mut boris, "/@recv_all_parcel").await;
    assert!(message.contains("No parcel"), "{message}");

    let (_, message) = run(&mut alice, "/@fail_quest 59901").await;
    assert!(message.contains("not active"), "{message}");
    drop(alice);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_character_bank_npc_and_dungeon_commands() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "npcs.tsv",
        "header\n9\t92\t31\t1\t1000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t[]\n",
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    let (seen, _) = run(&mut alice, "/@social 31").await;
    assert!(seen.contains(&opcode::S_SOCIAL));
    let (_, message) = run(&mut alice, "/@invisible on").await;
    assert!(message.contains("no longer notice"), "{message}");
    let (_, message) = run(&mut alice, "/@invisible off").await;
    assert!(message.contains("notice you again"), "{message}");
    let (_, message) = run(&mut alice, "/@recalc_stat").await;
    assert!(message.contains("recalculated"), "{message}");
    let (seen, _) = run(&mut alice, "/@msg_dungeon 9828008").await;
    assert!(seen.contains(&opcode::S_DUNGEON_EVENT_MESSAGE));
    let (_, message) = run(&mut alice, "/@view_channel").await;
    assert!(message.contains("channel 1: 1"), "{message}");

    let (_, message) = run(&mut alice, "/@ware_list").await;
    assert!(message.contains("0 stack(s)"), "{message}");
    let (_, message) = run(&mut alice, "/@clearware").await;
    assert!(message.contains("Emptied the bank"), "{message}");

    run(&mut alice, "/@spawnnpc 9:92 2").await;
    let (_, message) = run(&mut alice, "/@despawnallnpc").await;
    assert!(message.contains("Removed"), "{message}");
    let (_, message) = run(&mut alice, "/@spawnallnpc").await;
    assert!(message.contains("Placed"), "{message}");
    let (_, message) = run(&mut alice, "/@dungeon_flag mission 1").await;
    assert!(message.contains("mission = 1"), "{message}");
    let (_, message) = run(&mut alice, "/@reset_dungeon_enter_count").await;
    assert!(message.contains("reset"), "{message}");
    let (seen, _) = run(&mut alice, "/@leave_dungeon").await;
    assert!(seen.contains(&opcode::S_LOAD_TOPO));
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_achievement_commands_accomplish_reset_and_set_conditions() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    put(
        &temp,
        "achievements.json",
        r#"[
            {"Id":10,"Classes":"common","Active":true,"Points":10,
             "Conditions":[{"Id":0,"Count":true,"Template":1009,"Value":5}]},
            {"Id":11,"Classes":"common","Active":true,"Points":10,
             "Conditions":[{"Id":0,"Count":true,"Template":1001,"Value":3}]},
            {"Id":12,"Classes":"common","Active":true,"Points":10,
             "Conditions":[{"Id":0,"Count":true,"Template":1002,"Value":3}]},
            {"Id":13,"Classes":"common","Active":true,"Points":10,
             "Conditions":[{"Id":0,"Count":true,"Template":1018,"Value":3}]}
        ]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    let (seen, message) = run(&mut alice, "/@set_achievement_accomplished 11").await;
    assert!(message.contains("Accomplished 1"), "{message}");
    assert!(seen.contains(&opcode::S_ACCOMPLISH_ACHIEVEMENT));
    let (_, message) = run(&mut alice, "/@set_achievement_accomplished 99").await;
    assert!(message.contains("not available"), "{message}");
    let (_, message) = run(&mut alice, "/@set_achievement_cond_value 1009 0 5").await;
    assert!(message.contains("1009:0 = 5"), "{message}");
    let (_, message) = run(&mut alice, "/@set_achievement_accomplished 10").await;
    assert!(message.contains("Accomplished 0"), "{message}");
    let (_, message) = run(&mut alice, "/@clear_achievement 10").await;
    assert!(message.contains("Reset 1"), "{message}");
    let (_, message) = run(&mut alice, "/@accomplish_achievement_rate 50").await;
    assert!(message.contains("Accomplished 1"), "{message}");
    let (_, message) = run(&mut alice, "/@set_all_achievement_accomplished").await;
    assert!(message.contains("Accomplished 2"), "{message}");
    let (_, message) = run(&mut alice, "/@clear_all_achievement").await;
    assert!(message.contains("Reset 4"), "{message}");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_speed_stamina_recovery_and_item_creation_commands() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    let (seen, message) = run(&mut alice, "/@speed 2").await;
    assert!(message.contains("Movement speed x2"), "{message}");
    assert!(seen.contains(&opcode::S_PLAYER_STAT_UPDATE));
    let (_, message) = run(&mut alice, "/@speed 1").await;
    assert!(message.contains("back to normal"), "{message}");
    let (_, message) = run(&mut alice, "/@atk_speed 1.5").await;
    assert!(message.contains("Attack speed x1.5"), "{message}");
    let (_, message) = run(&mut alice, "/@stfull on").await;
    assert!(message.contains("stfull on"), "{message}");
    let (_, message) = run(&mut alice, "/@nonrecovery_st on").await;
    assert!(message.contains("nonrecovery_st on"), "{message}");
    let (_, message) = run(&mut alice, "/@add_st -10").await;
    assert!(message.contains("Stamina"), "{message}");
    let (_, message) = run(&mut alice, "/@nonrecovery_hp on").await;
    assert!(message.contains("HP recovery off"), "{message}");
    let (_, message) = run(&mut alice, "/@nonrecovery_mp off").await;
    assert!(message.contains("MP recovery on"), "{message}");

    let (_, message) = run(&mut alice, "/@makeitem_range 6552 6554").await;
    assert!(message.contains("Created 3"), "{message}");
    let (_, message) = run(&mut alice, "/@makeitems 6560 2 6561 1").await;
    assert!(message.contains("Created 2"), "{message}");
    let (_, message) = run(&mut alice, "/@show_items").await;
    assert!(
        message.contains("#6554x1") && message.contains("#6561x1"),
        "{message}"
    );
    let (_, message) = run(&mut alice, "/@lootitem 500").await;
    assert!(message.contains("Looted 0"), "{message}");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn gm_revival_action_drop_and_passivity_commands() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;

    let (_, message) = run(&mut alice, "/@accept_revival").await;
    assert!(message.contains("alive"), "{message}");
    run(&mut alice, "/@killme").await;
    let (_, message) = run(&mut alice, "/@accept_revival").await;
    assert!(message.contains("Revived"), "{message}");
    // The village is loaded anew.
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let (_, message) = run(&mut alice, "/@cancelaction").await;
    assert!(message.contains("No action"), "{message}");

    let (seen, message) = run(&mut alice, "/@dropitem 6552 3").await;
    assert!(message.contains("#6552 x3"), "{message}");
    assert!(seen.contains(&opcode::S_SPAWN_DROPITEM));
    let (_, message) = run(&mut alice, "/@lootitem 500").await;
    assert!(message.contains("Looted 1"), "{message}");

    let (_, message) = run(&mut alice, "/@passive_on 100100").await;
    assert!(message.contains("[100100]"), "{message}");
    let (_, message) = run(&mut alice, "/@passive_show").await;
    assert!(message.contains("100100"), "{message}");
    let (_, message) = run(&mut alice, "/@passive_off").await;
    assert!(message.contains("[]"), "{message}");
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn a_parcel_nobody_could_empty_is_not_sent() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    put(
        &temp,
        "item_metadata.json",
        r#"{"equipment":{},"categories":{},"cooldowns":{},"max_stacks":{"1":100}}"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // Item 299001 does not stack, so 200 of them never fit a bag.
    let (_, message) = run(&mut client, "/@parcel_send Alice 299001 200 50").await;
    assert!(message.contains("do not fit"), "{message}");
    assert!(db.lock().list_parcels(1).unwrap().is_empty());
    let (_, message) = run(&mut client, "/@parcel_send Alice 299001 2 50").await;
    assert!(message.contains("Sent parcel"), "{message}");
    let (_, message) = run(&mut client, "/@recv_all_parcel").await;
    assert!(message.contains("Received 1"), "{message}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn deadly_damage_of_a_gm_is_a_kill_for_quests_and_loot() {
    let hunt = r#"[{"QuestId":7001,"IsMission":true,"Tasks":[{"Id":1,"Kind":2,
        "Objectives":[{"Targets":[{"HuntingZoneId":9,"TemplateId":92}],"RequiredCount":5}]}]}]"#;
    let setup = Setup::new().file("quests.json", hunt).file(
        "npcs.tsv",
        "header\n9\t92\t31\t1\t1000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t[]\n",
    );
    let world = setup.host(1).await;
    let start = tera_database::QuestStart {
        id: 7001,
        step: 1,
        target_count: 5,
    };
    assert!(world.db.lock().accept_quest(1, start).unwrap());
    let progress = || world.db.lock().quest_journal(1).unwrap()[0].progress;
    let mut alice = world.alice().await;
    run(&mut alice, "/@spawnnpc 9:92 2").await;
    // Everybody sees what a blow leaves, and a wound is no kill.
    alice.frames_so_far().await;
    kit::console(&mut alice, "/@damage 500 400").await;
    for _ in 0..2 {
        let wound = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
        assert_eq!((wound.CurHp, wound.Diff), (600, -400));
    }
    assert_eq!(progress(), 0);

    let (_, message) = run(&mut alice, "/@damage 500 600").await;
    assert!(message.contains("to 2 NPC"), "{message}");
    alice.frames_so_far().await;
    assert_eq!(progress(), 2);
    // The dead are struck no more.
    let (_, message) = run(&mut alice, "/@damage 500 600").await;
    assert!(message.contains("to 0 NPC"), "{message}");
    drop(alice);
    world.end().await;
}
