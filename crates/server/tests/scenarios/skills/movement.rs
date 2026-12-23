// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const X: f32 = 16260.0;
const Y: f32 = 1253.0;
const Z: f32 = -4410.0;

fn action(id: u32) -> u64 {
    (1u64 << 28) | u64::from(id)
}

/// A world with one monster 100 units ahead of the player and the given skills.
async fn world_with_mob(
    skills: &str,
) -> (
    tempfile::TempDir,
    TestClient,
    tokio::task::JoinHandle<()>,
    u64,
) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16360.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    std::fs::write(temp.path().join("player_skills.json"), skills).unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mob = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    (temp, client, server, mob)
}

/// Collects the frames that arrive within `window`.
async fn frames_within(client: &mut TestClient, window: Duration) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let deadline = tokio::time::Instant::now() + window;
    while let Ok(frame) = tokio::time::timeout_at(deadline, client.read()).await {
        frames.push(frame);
    }
    frames
}

fn cast(id: u32, target: u64) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: action(id),
        X,
        Y,
        Z,
        DestX: X,
        DestY: Y,
        DestZ: Z,
        Target: target,
        ..Default::default()
    }
}

#[tokio::test]
async fn dash_rushes_to_its_target_and_strikes_with_its_redirect() {
    // Like Charging Slash 160100: `Dash@speed` 440 and `dashRedirectSkill` 160101.
    let (_temp, mut client, server, mob) = world_with_mob(
        r#"[{"TemplateId":10101,"SkillId":27000,"StageDurationsMs":[650],"AttackRange":600.0,
             "Dash":{"Speed":440.0,"RedirectSkillId":27001}},
            {"TemplateId":10101,"SkillId":27001,"IsNonDamaging":true,"StageDurationsMs":[300]}]"#,
    )
    .await;

    client.send(cast(27_000, mob)).await;
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        action(27_000)
    );
    let dash = client.receive_next::<S_INSTANT_DASH>().await;
    assert_eq!(dash.Target, mob);
    // The rush stops short of the target's body, facing it.
    assert!((dash.X - 16335.0).abs() < 1.0, "dash end {}", dash.X);
    assert_eq!(dash.Heading, 0);
    let end = client.receive_next::<S_ACTION_END>().await;
    assert_eq!((end.SkillId, end.Type), (action(27_000), 0));
    assert!((end.X - dash.X).abs() < 1.0);
    let strike = client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(strike.SkillId, action(27_001));

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn catch_back_moves_the_caster_behind_its_target() {
    // Like Backstab 220101 (`type="catchBack"`).
    let (_temp, mut client, server, mob) = world_with_mob(
        r#"[{"TemplateId":10101,"SkillId":28000,"IsNonDamaging":true,"StageDurationsMs":[300],
             "AttackRange":250.0,"CatchBack":true}]"#,
    )
    .await;

    client.send(cast(28_000, mob)).await;
    let moved = client.receive_next::<S_INSTANT_MOVE>().await;
    // The monster faces +X (away from the player), so its back is on the player's side;
    // the caster lands there facing it.
    assert!((moved.X - 16335.0).abs() < 1.0, "moved to {}", moved.X);
    assert_eq!(moved.Heading, 0);
    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    assert!((stage.X - moved.X).abs() < 1.0);

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn summon_skills_call_an_owned_npc_and_replace_it_on_recast() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    // Smoke Aggressor 240100 calls shadow 1023:1010100 (`combat/skills/player_summons.tsv`)
    // and gives its owner abnormality 102600 for the shadow's 20 s.
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         1023\t1010100\t701000\t18\t1\t1.0\t1\tShadow\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":240100,"IsNonDamaging":true,"HpCostRate":0.2,"StageDurationsMs":[300]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":102600,"DurationMs":20000,"IsBuff":true}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    client.send(cast(240_100, 0)).await;
    let mut frames = frames_until_end(&mut client).await;
    // The shadow comes from a queue of its own, on a slow machine after the end of the cast.
    let is_spawn = |frame: &Vec<u8>| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_NPC;
    while !frames.iter().any(is_spawn) {
        frames.push(client.read().await);
    }
    let shadow = frames
        .iter()
        .find(|frame| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_NPC)
        .map(|frame| S_SPAWN_NPC::decode(frame).unwrap())
        .expect("the shadow spawns");
    assert_eq!(
        (shadow.HuntingZoneId, shadow.TemplateId, shadow.Owner),
        (1023, 1010100, player_game_id(1))
    );
    // The cast costs 20% of maximum HP; the shadow adds 15 HP per HP paid to its own 1.
    let paid = frames
        .iter()
        .find(|frame| field_u16(frame, 2).unwrap() == opcode::S_CREATURE_CHANGE_HP)
        .map(|frame| S_CREATURE_CHANGE_HP::decode(frame).unwrap())
        .expect("the cast costs HP");
    let price = (paid.MaxHp as f32 * 0.2) as i64;
    assert_eq!(paid.CurHp, paid.MaxHp - price);
    assert_eq!(shadow.MaxHp, 1 + price * 15);
    assert!(
        ((shadow.X - X) - 25.0).abs() < 1.0,
        "placed at {}",
        shadow.X
    );
    let buff = frames
        .iter()
        .find(|frame| field_u16(frame, 2).unwrap() == opcode::S_ABNORMALITY_BEGIN)
        .map(|frame| S_ABNORMALITY_BEGIN::decode(frame).unwrap())
        .expect("the owner buff begins");
    assert_eq!((buff.Id, buff.Duration), (102600, 20000));

    // A second cast replaces the first shadow. The two frames come from separate queues, so
    // either can arrive first.
    client.send(cast(240_100, 0)).await;
    let (mut gone, mut next) = (None, None);
    while gone.is_none() || next.is_none() {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            opcode::S_DESPAWN_NPC => gone = Some(S_DESPAWN_NPC::decode(&frame).unwrap().GameId),
            opcode::S_SPAWN_NPC => next = Some(S_SPAWN_NPC::decode(&frame).unwrap().GameId),
            _ => {}
        }
    }
    assert_eq!(gone, Some(shadow.GameId));
    assert_ne!(next, Some(shadow.GameId));

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_single_far_movement_report_is_only_logged() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(temp.path().join("player_skills.json"), "[]").unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let mut config = ServerConfig::new(db, catalog).unwrap();
    config.name = "Test".into();
    config.scenario_connections = Some(1);
    let running = spawn_server(config).await.unwrap();
    let address = running.game_addr;
    let server =
        tokio::spawn(async move { running.run_until(std::future::pending()).await.unwrap() });
    let mut client = TestClient::connect(address, "first", 1).await;
    let step = |x: f32| C_PLAYER_LOCATION {
        X: x,
        Y,
        Z,
        DestX: x,
        DestY: Y,
        DestZ: Z,
        ..Default::default()
    };
    let instant_moves = |frames: &[Vec<u8>]| {
        frames
            .iter()
            .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_INSTANT_MOVE)
            .map(|frame| S_INSTANT_MOVE::decode(frame).unwrap())
            .collect::<Vec<_>>()
    };

    client.send(step(X)).await;
    client.send(step(X + 40.0)).await;
    assert!(
        instant_moves(&frames_within(&mut client, Duration::from_millis(300)).await).is_empty()
    );
    // 5,000 units in an instant: the gap is only logged; the
    // speed check disconnects only over a sustained window (see its unit tests).
    client.send(step(X + 5_040.0)).await;
    client.send(step(X + 5_080.0)).await;
    assert!(
        instant_moves(&frames_within(&mut client, Duration::from_millis(300)).await).is_empty()
    );

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_leap_carries_its_caster_to_the_target_before_it_strikes() {
    // Leaping Strike: the landing strikes a small circle at the caster's feet, far out of
    // reach from where the leap began.
    let (_temp, mut client, server, mob) = world_with_mob(
        r#"[{"TemplateId":10101,"SkillId":12010,"StageDurationsMs":[600],"AttackRange":25.0,
             "StageAnimSeqs":[[{"DurationMs":600,"XyRate":5.0,"ZRate":1.0,"Distance":100.0,
                                "Pace":[0.15,0.66,1.0,1.0,1.0,1.0]}]],
             "Impacts":[{"DelayMs":400,"Power":10.0,
                         "Areas":[{"Radius":25.0,"Angle":360.0,"Offset":10.0,"MaxTargets":15,
                                   "Atk":1.0,"Height":[-15.0,50.0]}]}]}]"#,
    )
    .await;
    client.send(cast(12_010, 0)).await;
    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    // The client plays the clip's own distance; only a shortened one is sent.
    assert!(stage.AnimSeq.is_empty());
    assert!((stage.DestX - (X + 100.0)).abs() < 1.0);
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, mob);
    let end = client.receive_next::<S_ACTION_END>().await;
    assert!((end.X - (X + 100.0)).abs() < 1.0, "ended at {}", end.X);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_body_in_the_way_stops_the_caster_where_the_client_says() {
    let (_temp, mut client, server, _mob) = world_with_mob(
        r#"[{"TemplateId":10101,"SkillId":12010,"StageDurationsMs":[300,300],"AttackRange":25.0,
             "StageAnimSeqs":[[{"DurationMs":300,"XyRate":1.0,"ZRate":1.0,"Distance":100.0}],
                              [{"DurationMs":300,"XyRate":1.0,"ZRate":1.0,"Distance":20.0}]]}]"#,
    )
    .await;
    client.send(cast(12_010, 0)).await;
    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    client
        .send(C_NOTIFY_LOCATION_IN_ACTION {
            SkillId: stage.SkillId,
            Stage: 0,
            X: X + 30.0,
            Y,
            Z,
            ..Default::default()
        })
        .await;
    // The rest of the first stage is lost; the second goes on from there.
    let next = client.receive_next::<S_ACTION_STAGE>().await;
    // The timer may run late: the caster is somewhere on the 20 units of the second stage then.
    let start = next.X - X;
    assert!((29.0..50.5).contains(&start), "next from {start}");
    let end = client.receive_next::<S_ACTION_END>().await;
    assert!((end.X - (X + 50.0)).abs() < 1.0, "ended at {}", end.X);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn every_lunge_of_a_chained_flurry_stacks_its_buff() {
    // Poison Blade opens Traverse Cut's chain; each lunge that lands adds a stack.
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":101300,"DurationMs":27000,"IsBuff":true}]"#,
    )
    .unwrap();
    let lunge = |id: i32, ms: i32| {
        format!(
            r#"{{"DelayMs":{ms},"Power":5.0,"TargetingId":{id},"Areas":[
                {{"Radius":250.0,"MinRadius":125.0,"Angle":10.0,"Offset":-140.0,
                  "MaxTargets":15,"Atk":0.09,"Height":[-15.0,65.0]}}]}}"#
        )
    };
    let on_hit = |ms: i32| format!(r#"{{"DelayMs":{ms},"AbnormalityId":101300,"OnHit":true}}"#);
    let skills = format!(
        r#"[{{"TemplateId":10101,"SkillId":11010,"IsNonDamaging":true,"StageDurationsMs":[30000],
              "Categories":[110],"ChainFromMs":0,"RearCancelMs":30000}},
            {{"TemplateId":10101,"SkillId":28010,"IsNonDamaging":true,"IsConnect":true,
              "StageDurationsMs":[300],
              "Connections":[{{"SkillId":28013,"RequiredCategories":[110]}}]}},
            {{"TemplateId":10101,"SkillId":28013,"StageDurationsMs":[700],"AttackRange":250.0,
              "StageAnimSeqs":[[{{"DurationMs":700,"XyRate":1.0,"ZRate":1.0,"Distance":100.0}}]],
              "Impacts":[{},{},{}],"SelfAbnormalities":[{},{},{}]}}]"#,
        lunge(1, 100),
        lunge(2, 300),
        lunge(3, 500),
        on_hit(100),
        on_hit(300),
        on_hit(500),
    );
    let (mut client, server) = {
        std::fs::write(
            temp.path().join("npcs.tsv"),
            "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
             827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
        )
        .unwrap();
        std::fs::write(
            temp.path().join("spawns.tsv"),
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
             5\t827\t5017\t16360.0\t1253.0\t-4410.0\n",
        )
        .unwrap();
        std::fs::write(temp.path().join("player_skills.json"), skills).unwrap();
        let db = empty_inventory_fixture(&temp.path().join("test.db"));
        let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
        let (address, server) = host_test_world(db, catalog, None, 1).await;
        let mut client = TestClient::connect(address, "first", 1).await;
        client.receive_next::<S_SPAWN_NPC>().await;
        (client, server)
    };
    client.send(cast(11_010, 0)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    // The second press comes while the opener still locks other skills.
    client.send(cast(28_010, 0)).await;
    assert_eq!(client.receive_next::<S_ACTION_END>().await.Type, 4);
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        action(28_013)
    );
    let mut stacks = Vec::new();
    for frame in frames_until_end(&mut client).await {
        match field_u16(&frame, 2).unwrap() {
            opcode::S_ABNORMALITY_BEGIN => {
                stacks.push(S_ABNORMALITY_BEGIN::decode(&frame).unwrap().Stacks)
            }
            opcode::S_ABNORMALITY_REFRESH => {
                stacks.push(S_ABNORMALITY_REFRESH::decode(&frame).unwrap().Stacks)
            }
            _ => {}
        }
    }
    assert_eq!(stacks, [1, 2, 3]);
    drop(client);
    server.await.unwrap();
}
