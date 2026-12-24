// SPDX-License-Identifier: AGPL-3.0-only
//! One player and the script of its dungeon: 59910 with the tracked events of map 9829, which
//! the tasks of the quest start.

use super::*;

const DUNGEON: i32 = 9829;
const PREDATOR: (u16, u32) = (829, 5001);

/// The people of the quest where they stand, the client's tasks of it, and a quick strike.
fn world(temp: &tempfile::TempDir) -> Arc<RuntimeCatalog> {
    let write = |file: &str, text: &str| put(temp, file, text);
    write(
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         599\t194\t530960\t40\t10000\t1.0\t1\tWalgrey\n\
         599\t907\t600920\t65\t10000\t0.625\t1\tCheckpoint Teleportal\n\
         829\t104\t522010\t65\t120000000\t1.0\t1\tDougal\n\
         829\t107\t522010\t65\t120000000\t1.0\t1\tDougal\n\
         829\t5001\t300722\t10\t5200\t1.0\t0\tArgon Predator\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t599\t194\t26307.0\t6314.0\t-1742.0\n\
         5\t599\t907\t33823.0\t8681.0\t-1421.0\n\
         9829\t829\t104\t52443.0\t-145456.0\t667.0\n\
         9829\t829\t107\t55909.0\t-144797.0\t972.0\n\
         9829\t829\t5001\t55747.0\t-145390.0\t972.0\n",
    );
    write(
        "teleport_destinations.json",
        r#"[{"Id":5990100,"Continent":9829,"Name":"@rgn:829001","Dungeon":true,"Conditions":[]}]"#,
    );
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":400.0,"AttackAngle":360.0,
             "DamageMultiplier":1000.0,"StageDurationsMs":[150]}]"#,
    );
    write(
        "work_objects.json",
        r#"[{"TemplateId":81815,"QuestId":59910,"FirstTask":11,"LastTask":11,
             "DespawnAfterWork":false,"PrepareMs":100,"SocialMotionId":78,
             "Locations":[{"ZoneId":9829,"X":56321.0,"Y":-144121.0,"Z":1001.0}]}]"#,
    );
    let visit = |id: i32, next: &str, zone: u16, npc: u32, text: i32| {
        format!(
            r#"{{"Id":{id},{next}"Kind":1,"DialogTextId":{text},"Objectives":[
                {{"Targets":[{{"HuntingZoneId":{zone},"TemplateId":{npc}}}],"RequiredCount":1}}]}}"#
        )
    };
    let tasks = [
        visit(7, r#""NextId":8,"#, 829, 104, 6),
        r#"{"Id":8,"NextId":9,"Kind":8,"Objectives":[{"RequiredCount":1,"TerritoryId":82900045}],
            "Area":{"ZoneId":9829,"TerritoryId":82900045,"MinZ":561.0,"MaxZ":1396.0,"Fence":[
             {"ZoneId":9829,"X":53757.0,"Y":-145674.0,"Z":1196.0},
             {"ZoneId":9829,"X":53634.0,"Y":-144930.0,"Z":1137.0},
             {"ZoneId":9829,"X":53370.0,"Y":-144995.0,"Z":791.0},
             {"ZoneId":9829,"X":53470.0,"Y":-145743.0,"Z":1161.0}]}}"#
            .into(),
        r#"{"Id":9,"NextId":10,"Kind":0}"#.into(),
        r#"{"Id":10,"NextId":11,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":829,"TemplateId":5001}],"RequiredCount":1}]}"#
            .into(),
        r#"{"Id":11,"NextId":12,"Kind":3,"Objectives":[{"WorkObjectId":81815,"RequiredCount":1}]}"#
            .into(),
        r#"{"Id":12,"NextId":13,"Kind":0}"#.into(),
        visit(13, r#""NextId":14,"#, 829, 107, 7),
        r#"{"Id":14,"NextId":15,"Kind":0}"#.into(),
        visit(15, "", 599, 194, 8),
    ];
    write(
        "quests.json",
        &format!(
            r#"[{{"QuestId":59910,"Title":"For the Children","IsMission":true,"Tasks":[{}]}}]"#,
            tasks.join(",")
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    Arc::new(catalog)
}

async fn go(client: &mut TestClient, [x, y, z]: [f32; 3]) {
    client
        .send(C_PLAYER_LOCATION {
            X: x,
            Y: y,
            Z: z,
            DestX: x,
            DestY: y,
            DestZ: z,
            ..Default::default()
        })
        .await;
}

/// Waits until somebody of `template` comes into sight.
async fn meet(client: &mut TestClient, (zone, template): (u16, u32)) -> S_SPAWN_NPC {
    loop {
        let npc = client.receive_next::<S_SPAWN_NPC>().await;
        if (npc.HuntingZoneId, npc.TemplateId) == (zone, template) {
            return npc;
        }
    }
}

/// Talks to `actor` through its menu to the end of the task.
async fn talk(client: &mut TestClient, actor: u64) {
    client.send(C_NPC_CONTACT { GameId: actor }).await;
    for _ in 0..2 {
        let page = client.receive_next::<S_DIALOG>().await;
        // The client reports every conversation it opens.
        client
            .send(C_DIALOG_EVENT {
                DialogId: page.Id as i32,
                Type: 0,
                Value: 0,
            })
            .await;
        client
            .send(C_DIALOG {
                Id: page.Id,
                Index: page.Buttons[0].Index,
                ..Default::default()
            })
            .await;
    }
}

/// Waits for the task the quest reaches.
async fn reach(client: &mut TestClient, step: i32) {
    loop {
        let journal = client.receive_next::<S_QUEST_INFO>().await;
        if journal.Quests.iter().any(|quest| quest.Step == step) {
            return;
        }
    }
}

/// Waits for the task the quest reaches and for the monster it brings, whichever comes first.
async fn reach_and_meet(client: &mut TestClient, step: i32, (zone, template): (u16, u32)) {
    let (mut reached, mut met) = (false, false);
    while !(reached && met) {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_QUEST_INFO::OPCODE => {
                let journal = S_QUEST_INFO::decode(&frame).unwrap();
                reached |= journal.Quests.iter().any(|quest| quest.Step == step);
            }
            S_SPAWN_NPC::OPCODE => {
                let npc = S_SPAWN_NPC::decode(&frame).unwrap();
                met |= (npc.HuntingZoneId, npc.TemplateId) == (zone, template);
            }
            _ => {}
        }
    }
}

async fn watch(client: &mut TestClient, movie: u32) {
    assert_eq!(client.receive_next::<S_PLAY_MOVIE>().await.Movie, movie);
    client
        .send(C_END_MOVIE {
            Movie: movie,
            ..Default::default()
        })
        .await;
}

async fn load(client: &mut TestClient) -> S_LOAD_TOPO {
    let topo = client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    topo
}

/// The character was saved where it was stuck before: in front of the boss that never came.
#[tokio::test]
async fn a_player_stuck_in_a_dungeon_comes_back_and_plays_its_script_to_the_end() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    let stuck = tera_database::QuestStart {
        id: 59910,
        step: 10,
        target_count: 1,
    };
    assert!(db.lock().accept_quest(1, stuck).unwrap());
    db.lock()
        .save_location(1, DUNGEON, [55_700.0, -145_300.0, 972.0], 0)
        .unwrap();
    let step = {
        let db = db.clone();
        move || db.lock().quest_journal(1).unwrap()[0].step
    };
    let (address, server) = host_test_world(db.clone(), world(&temp), None, 1).await;

    // It comes out at the entrance, and the quest is at the talk that starts the script.
    let mut alice = TestClient::select(address, "first", 1).await;
    assert_eq!((alice.entry.Zone, alice.entry.X), (5, 33_652.0));
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    reach(&mut alice, 7).await;
    let stone = meet(&mut alice, (599, 907)).await.GameId;
    go(&mut alice, [33_800.0, 8_660.0, -1_421.0]).await;
    talk(&mut alice, stone).await;
    assert_eq!(load(&mut alice).await.Zone, DUNGEON);
    let dougal = meet(&mut alice, (829, 104)).await.GameId;
    let device = alice.receive_next::<S_SPAWN_WORKOBJECT>().await;
    assert_eq!((device.TemplateId, device.Status), (81815, 0));
    assert_eq!(step(), 7, "entering changes nothing");

    go(&mut alice, [52_400.0, -145_430.0, 667.0]).await;
    talk(&mut alice, dougal).await;
    reach(&mut alice, 8).await;
    go(&mut alice, [53_560.0, -145_350.0, 900.0]).await;
    watch(&mut alice, 3004).await;
    reach(&mut alice, 10).await;

    // The talk has brought the boss.
    go(&mut alice, [55_700.0, -145_300.0, 972.0]).await;
    let predator = meet(&mut alice, PREDATOR).await;
    alice
        .attack(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 55_700.0,
            Y: -145_300.0,
            Z: 972.0,
            DestX: predator.X,
            DestY: predator.Y,
            DestZ: predator.Z,
            ..Default::default()
        })
        .await;

    // Its death makes the device ready.
    let ready = alice.receive_next::<S_SET_WORKOBJECT>().await;
    assert_eq!((ready.GameId, ready.State), (device.GameId, 2));
    assert_eq!(step(), 11);
    go(&mut alice, [56_321.0, -144_150.0, 1001.0]).await;
    alice
        .send(C_PREPARE_WORKOBJECT {
            GameId: device.GameId,
        })
        .await;
    watch(&mut alice, 3005).await;
    reach(&mut alice, 13).await;

    // The movie has brought Dougal once more, and he sends the player home.
    let dougal = meet(&mut alice, (829, 107)).await.GameId;
    go(&mut alice, [55_950.0, -144_760.0, 972.0]).await;
    talk(&mut alice, dougal).await;
    let home = load(&mut alice).await;
    assert_eq!((home.Zone, home.X), (5, 26_254.0));
    let walgrey = meet(&mut alice, (599, 194)).await.GameId;
    assert_eq!(step(), 15, "nothing goes back after the dungeon");
    talk(&mut alice, walgrey).await;
    alice.receive_next::<S_COMPLETED_MISSION_INFO>().await;
    assert!(db.lock().quest_journal(1).unwrap()[0].completed);
    drop(alice);
    server.await.unwrap();
}

/// Three quests of dungeons the player is not in: one goes back and returns what its tasks took,
/// one goes back, and one stays, since its task is the way out.
#[tokio::test]
async fn quests_go_back_outside_their_dungeons_but_not_from_the_way_out() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let task = |id: i32, more: &str| {
        format!(
            r#"{{"Id":{id},"NextId":{},"Kind":1,{more}"Objectives":[
                {{"Targets":[{{"HuntingZoneId":9,"TemplateId":93}}],"RequiredCount":1}}]}}"#,
            id + 1
        )
    };
    let quest = |id: i32, tasks: Vec<String>| {
        format!(
            r#"{{"QuestId":{id},"IsMission":true,"Tasks":[{}]}}"#,
            tasks.join(",")
        )
    };
    // The repeated tasks give 88705 themselves, and 88700 came with an earlier one.
    let took = r#""ConsumedItems":[{"ItemId":88700,"Amount":1},{"ItemId":88705,"Amount":1}],"#;
    let gives = r#""GrantedItems":[{"ItemId":88705,"Amount":1}],"#;
    let outside = r#"{"Id":5,"Kind":8,"Objectives":[{"RequiredCount":1,"TerritoryId":1}],
        "Area":{"ZoneId":7001,"TerritoryId":1,"MinZ":0,"MaxZ":1,"Fence":[]}}"#;
    let quests = [
        quest(604, vec![task(2, ""), outside.to_owned()]),
        quest(904, vec![task(4, ""), task(8, "")]),
        quest(50531, vec![task(3, gives), task(6, took), task(7, "")]),
    ];
    put(&temp, "quests.json", format!("[{}]", quests.join(",")));
    for (id, step) in [(604, 5), (904, 8), (50531, 7)] {
        let start = tera_database::QuestStart {
            id,
            step,
            target_count: 1,
        };
        assert!(db.lock().accept_quest(1, start).unwrap());
    }
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let alice = TestClient::connect(address, "first", 1).await;
    let rows = db.lock().quest_journal(1).unwrap();
    let steps: Vec<_> = rows.iter().map(|row| (row.id, row.step)).collect();
    assert_eq!(steps, [(604, 5), (904, 4), (50531, 3)]);
    let bag = db.lock().items(1, Container::Inventory).unwrap();
    let bag: Vec<_> = bag
        .iter()
        .map(|item| (item.template, item.amount))
        .collect();
    assert_eq!(bag, [(88700, 1)], "88705 comes again with its task");
    drop(alice);
    server.await.unwrap();
}

/// 5602: Kelsaik strikes back in earnest once he is hurt, and only that skill marks the player.
#[tokio::test]
async fn an_event_gives_a_boss_another_ai_and_its_skill_ends_the_task() {
    let temp = tempfile::tempdir().unwrap();
    let write = |file: &str, text: &str| put(&temp, file, text);
    write(
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         474\t5009\t301521\t1\t100000\t1.0\t0\tKelsaik\n",
    );
    write(
        "npc_skills.json",
        r#"[{"HuntingZoneId":474,"TemplateId":5009,"Skills":[{"SkillId":1301,"DurationMs":600,
             "AttackRange":100.0,"MotionOnly":true,
             "Impacts":[{"DelayMs":100,"Areas":[{"Radius":3000.0,"Angle":360.0,"Atk":0.0}]}],
             "TargetAbnormalities":[{"DelayMs":100,"AbnormalityId":99000070,
                                     "Landing":{"Rate":10.0}}]}]}]"#,
    );
    write(
        "abnormalities.json",
        r#"[{"Id":99000070,"DurationMs":60000}]"#,
    );
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":400.0,"AttackAngle":360.0,
             "DamageMultiplier":1.0,"StageDurationsMs":[150]}]"#,
    );
    write(
        "quests.json",
        r#"[{"QuestId":5602,"IsMission":true,"Tasks":[
             {"Id":3,"NextId":8,"Kind":1,"Objectives":[
              {"Targets":[{"HuntingZoneId":474,"TemplateId":1007}],"RequiredCount":1}]},
             {"Id":8,"NextId":10,"Kind":19,"Objectives":[{"Targets":[
              {"HuntingZoneId":474,"TemplateId":5009}],"AbnormalityId":99000070,"RequiredCount":1}]},
             {"Id":10,"Kind":1,"Objectives":[
              {"Targets":[{"HuntingZoneId":474,"TemplateId":1009}],"RequiredCount":1}]}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let start = tera_database::QuestStart {
        id: 5602,
        step: 3,
        target_count: 1,
    };
    assert!(db.lock().accept_quest(1, start).unwrap());
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    gm::run(&mut alice, "/@teleport 9074 69400 -100034 -9788").await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    alice.receive_next::<S_SPAWN_ME>().await;
    gm::run(&mut alice, "/@jump_task 5602 8").await;
    // The task calls for him on arrival, also on one from inside.
    gm::run(&mut alice, "/@teleport 9074 69400 -100034 -9788").await;
    arrive(&mut alice).await;
    alice.receive_next::<S_SPAWN_ME>().await;
    // The task brings him; a step shows him.
    tokio::time::sleep(Duration::from_millis(500)).await;
    go(&mut alice, [69_410.0, -100_034.0, -9_788.0]).await;
    let kelsaik = meet(&mut alice, (474, 5009)).await;
    let marks = |frame: &Vec<u8>| {
        field_u16(frame, 2).unwrap() == opcode::S_ABNORMALITY_BEGIN
            && S_ABNORMALITY_BEGIN::decode(frame).unwrap().Id == 99_000_070
    };
    // Unhurt he does not know the skill.
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(!alice.frames_so_far().await.iter().any(marks));
    let step = || db.lock().quest_journal(1).unwrap()[0].step;
    assert_eq!(step(), 8);
    for _ in 0..40 {
        alice
            .attack(C_START_SKILL {
                SkillId: (1u64 << 28) | 10100,
                X: 69_410.0,
                Y: -100_034.0,
                Z: -9_788.0,
                DestX: kelsaik.X,
                DestY: kelsaik.Y,
                DestZ: kelsaik.Z,
                ..Default::default()
            })
            .await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        if alice.frames_so_far().await.iter().any(marks) {
            break;
        }
    }
    assert_eq!(step(), 10);
    drop(alice);
    server.await.unwrap();
}

/// Boethia of 2801: the talk to her brings both monsters of the next task, once in a copy. The
/// dungeon is kept for nobody outside.
const VISIONS: i32 = 9002;
const BOETHIA: (u16, u32) = (402, 1003);
const RIVAL: (u16, u32) = (402, 3000);

fn visions_world(temp: &tempfile::TempDir) -> Arc<RuntimeCatalog> {
    let write = |file: &str, text: &str| put(temp, file, text);
    write(
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         402\t1003\t530960\t40\t10000\t1.0\t1\tBoethia\n\
         402\t3000\t300722\t10\t5200\t1.0\t0\tRival\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         9002\t402\t1003\t52538.0\t-69411.0\t5212.0\n",
    );
    write(
        "quests.json",
        r#"[{"QuestId":2801,"Title":"Visions of Destiny","IsMission":true,"Tasks":[
            {"Id":7,"NextId":8,"Kind":1,"DialogTextId":6,"Objectives":[
                {"Targets":[{"HuntingZoneId":402,"TemplateId":1003}],"RequiredCount":1}]},
            {"Id":8,"NextId":9,"Kind":2,"Objectives":[
                {"Targets":[{"HuntingZoneId":402,"TemplateId":3000}],"RequiredCount":1}]},
            {"Id":9,"Kind":1,"Objectives":[
                {"Targets":[{"HuntingZoneId":402,"TemplateId":1003}],"RequiredCount":1}]}]}]"#,
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let script = r#"{"dungeonEvents": [{"zoneId": 9002,
            "trigger": {"talkNpc": {"huntingZoneId": 402, "templateId": 1003}},
            "tasks": [{"action": {"spawn": 1}}]}],
        "eventTerritories": [{"id": 1, "eventOnly": true, "npcs": [
            {"npc": {"huntingZoneId": 402, "templateId": 3000},
             "x": 52600.0, "y": -69380.0, "z": 5212.0}]}]}"#;
    catalog.apply_world_content(script).unwrap();
    Arc::new(catalog)
}

/// Whoever stays in its copy of a dungeon has played its script, so the quest must not ask for it
/// again. In the next copy nobody has, and the quest does.
#[tokio::test]
async fn a_quest_goes_back_only_once_the_copy_of_its_dungeon_has_ended() {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let start = tera_database::QuestStart {
        id: 2801,
        step: 7,
        target_count: 1,
    };
    assert!(db.lock().accept_quest(1, start).unwrap());
    let step = || db.lock().quest_journal(1).unwrap()[0].step;
    let catalog = visions_world(&temp);
    let inside = format!("/@teleport {VISIONS} 52520 -69400 5212");

    let (address, server) = host_test_world(db.clone(), catalog, None, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    gm::run(&mut alice, &inside).await;
    arrive(&mut alice).await;
    let boethia = meet(&mut alice, BOETHIA).await.GameId;
    talk(&mut alice, boethia).await;
    go(&mut alice, [52_540.0, -69_400.0, 5_212.0]).await;
    reach_and_meet(&mut alice, 8, RIVAL).await;
    assert_eq!(step(), 8);

    // A way through the dungeon changes nothing: the monster still stands there.
    gm::run(&mut alice, &inside).await;
    arrive(&mut alice).await;
    meet(&mut alice, RIVAL).await;
    assert_eq!(step(), 8);

    // Out: nobody has talked to her in the next copy.
    gm::run(&mut alice, "/@teleport 5 16260 1253 -4410").await;
    arrive(&mut alice).await;
    alice.receive_next::<S_SPAWN_ME>().await;
    assert_eq!(step(), 7);
    gm::run(&mut alice, &inside).await;
    arrive(&mut alice).await;
    let boethia = meet(&mut alice, BOETHIA).await.GameId;
    talk(&mut alice, boethia).await;
    go(&mut alice, [52_540.0, -69_400.0, 5_212.0]).await;
    reach_and_meet(&mut alice, 8, RIVAL).await;
    assert_eq!(step(), 8);

    // Logging out ends it as well.
    alice.write(frame(opcode::C_EXIT, &[]).unwrap()).await;
    alice.receive_next::<S_EXIT>().await;
    drop(alice);
    let mut alice = companions::relog(&db, address, "first", 1).await;
    assert_ne!(alice.entry.Zone, VISIONS);
    alice.frames_so_far().await;
    assert_eq!(step(), 7);
    drop(alice);
    server.await.unwrap();
}

/// 46901 leads into 9069, which is kept for half an hour. Its script runs once in a copy, so
/// whoever gives the quest up finds a new one.
#[tokio::test]
async fn giving_up_a_quest_renews_the_dungeon_of_it() {
    const TOWER: i32 = 9069;
    let temp = tempfile::tempdir().unwrap();
    let write = |file: &str, text: &str| std::fs::write(temp.path().join(file), text).unwrap();
    write(
        "npcs.tsv",
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         569\t1000\t300722\t10\t5200\t1.0\t0\tGuard\n",
    );
    write(
        "spawns.tsv",
        "continentId\thuntingZoneId\ttemplateId\tx\ty\tz\n\
         9069\t569\t1000\t-32500\t-71500\t8509\n",
    );
    write("teleports.json", "[]");
    write("work_objects.json", "[]");
    write(
        "quests.json",
        r#"[{"QuestId":46901,"IsMission":false,"Title":"Tower","Tasks":[
            {"Id":1,"Kind":2,"Objectives":[
                {"Targets":[{"HuntingZoneId":569,"TemplateId":1000}],"RequiredCount":5}]}]}]"#,
    );
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let quest = tera_database::QuestStart {
        id: 46901,
        step: 1,
        target_count: 5,
    };
    assert!(db.lock().accept_quest(1, quest).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut guards = Vec::new();
    for visit in 0..3 {
        let inside = format!("/@teleport {TOWER} -32559 -71507 8509");
        gm::run(&mut alice, &inside).await;
        arrive(&mut alice).await;
        guards.push(meet(&mut alice, (569, 1000)).await.GameId);
        gm::run(&mut alice, "/@teleport 5 16260 1253 -4410").await;
        arrive(&mut alice).await;
        alice.receive_next::<S_SPAWN_ME>().await;
        if visit == 1 {
            let quests = vec![QuestCancelEntry { QuestId: 46901 }];
            alice.send(C_CANCEL_QUEST { Quests: quests }).await;
            alice.receive_next::<S_DELETE_QUEST>().await;
        }
    }
    assert_eq!(guards[0], guards[1], "it is kept");
    assert_ne!(guards[1], guards[2]);
    drop(alice);
    server.await.unwrap();
}

/// 901 goes back to the way to its dungeon. Who comes in through the door has that behind it, and
/// would fight inside for nothing.
#[tokio::test]
async fn who_enters_a_new_run_goes_on_with_the_first_task_inside() {
    let temp = tempfile::tempdir().unwrap();
    let quests = r#"[{"QuestId":901,"IsMission":true,"Tasks":[
        {"Id":17,"NextId":18,"Kind":8,"Objectives":[{"RequiredCount":1,"TerritoryId":1}],
         "Area":{"ZoneId":7004,"TerritoryId":1,"MinZ":0,"MaxZ":1,"Fence":[]}},
        {"Id":18,"NextId":19,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":438,"TemplateId":1}],"RequiredCount":3}]},
        {"Id":19,"Kind":2,"Objectives":[
            {"Targets":[{"HuntingZoneId":438,"TemplateId":3}],"RequiredCount":4}]}]}]"#;
    put(&temp, "quests.json", quests);
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let far = tera_database::QuestStart {
        id: 901,
        step: 19,
        target_count: 1,
    };
    assert!(db.lock().accept_quest(1, far).unwrap());
    let steps = || {
        let row = &db.lock().quest_journal(1).unwrap()[0];
        (row.step, row.progress)
    };
    let [x, y, z] = tera_assets::dungeon_place(9038).unwrap().start.unwrap().0;
    gm::run(&mut alice, &format!("/@teleport 9038 {x} {y} {z}")).await;
    arrive(&mut alice).await;
    alice.receive_next::<S_SPAWN_ME>().await;
    assert_eq!(steps(), (18, 0));
    drop(alice);
    server.await.unwrap();
}
