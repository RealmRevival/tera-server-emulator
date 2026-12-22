// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const X: f32 = 16260.0;
const Y: f32 = 1253.0;
const Z: f32 = -4410.0;

fn cast(id: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | u64::from(id),
        X,
        Y,
        Z,
        DestX: X,
        DestY: Y,
        DestZ: Z,
        ..Default::default()
    }
}

fn action(id: u32) -> u64 {
    (1u64 << 28) | u64::from(id)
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

fn has(frames: &[Vec<u8>], opcode: u16) -> bool {
    frames
        .iter()
        .any(|frame| field_u16(frame, 2).unwrap() == opcode)
}

#[tokio::test]
async fn cancel_windows_gate_movement_and_new_casts() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    // 21000 never yields to movement and locks other skills for 600 ms; 22000 yields to
    // movement at once. 23000 is an evasive roll and 24000 an ordinary skill.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[
            {"TemplateId":10101,"SkillId":21000,"IsNonDamaging":true,"StageDurationsMs":[1500],"RearCancelMs":600},
            {"TemplateId":10101,"SkillId":22000,"IsNonDamaging":true,"StageDurationsMs":[1500],"MoveCancelMs":0},
            {"TemplateId":10101,"SkillId":23000,"IsNonDamaging":true,"MovesCaster":true,"RootMotionDistance":150.0,"StageDurationsMs":[300]},
            {"TemplateId":10101,"SkillId":24000,"IsNonDamaging":true,"StageDurationsMs":[300]}
        ]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let cancel = |id, kind| C_CANCEL_SKILL {
        SkillId: action(id),
        Type: kind,
        ..Default::default()
    };

    // Moving does not cancel a skill without `moveCancelStartTime`.
    client.send(cast(21_000)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    client.send(cancel(21_000, 2)).await;
    // Inside the rear-cancel lock an ordinary skill is refused and the cast keeps playing.
    client.send(cast(24_000)).await;
    let refused = client.receive_next::<S_CANNOT_START_SKILL>().await;
    assert_eq!(refused.SkillId, action(24_000));
    let frames = frames_within(&mut client, Duration::from_millis(200)).await;
    assert!(!has(&frames, opcode::S_ACTION_END));
    // An evasive roll still cuts in.
    client.send(cast(23_000)).await;
    let end = client.receive_next::<S_ACTION_END>().await;
    assert_eq!((end.SkillId, end.Type), (action(21_000), 4));
    assert_eq!(
        client.receive_next::<S_ACTION_STAGE>().await.SkillId,
        action(23_000)
    );
    client.receive_next::<S_ACTION_END>().await;

    // After the lock another skill interrupts normally.
    client.send(cast(21_000)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    tokio::time::sleep(Duration::from_millis(650)).await;
    client.send(cast(24_000)).await;
    let end = client.receive_next::<S_ACTION_END>().await;
    assert_eq!((end.SkillId, end.Type), (action(21_000), 4));
    client.receive_next::<S_ACTION_END>().await;

    // A skill with `moveCancelStartTime` 0 yields to movement at once.
    client.send(cast(22_000)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    client.send(cancel(22_000, 2)).await;
    let end = client.receive_next::<S_ACTION_END>().await;
    assert_eq!((end.SkillId, end.Type), (action(22_000), 2));

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn move_invincibility_does_not_lengthen_the_action() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    // Leaping Strike and Rising Fury author a 5,000 ms `MoveInvincible` collision window.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":25000,"IsNonDamaging":true,"StageDurationsMs":[400],"InvincibleMs":5000}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    client.send(cast(25_000)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    let end = tokio::time::timeout(
        Duration::from_millis(1_500),
        client.receive_next::<S_ACTION_END>(),
    )
    .await
    .expect("the action ends with its stage, not its collision window");
    assert_eq!((end.SkillId, end.Type), (action(25_000), 0));

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn authored_zero_power_targetings_deal_no_damage() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t5000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16360.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    // Like Charging Slash (template skill 160100), the targeting authors `Effect@atk` 0.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":26000,"StageDurationsMs":[300],"AttackRange":300.0,
             "Impacts":[{"DelayMs":50,"Power":0.0,"Areas":[{"Radius":300.0,"Atk":0.0}]}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;

    client.send(cast(26_000)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    let frames = frames_within(&mut client, Duration::from_millis(600)).await;
    assert!(has(&frames, opcode::S_ACTION_END));
    assert!(!has(&frames, opcode::S_EACH_SKILL_RESULT));
    assert!(!has(&frames, opcode::S_CREATURE_CHANGE_HP));

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn landed_combo_hits_restore_mp_and_stack_their_buff() {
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
    // Warrior Combo Attack 10100 restores 19 MP per landed targeting
    // (`combat/skills/on_hit_gains.tsv`); Traverse Cut's buff 101300 stacks up to 13
    // (`combat/abnormality_max_stacks.tsv`).
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"MpCost":100,"StageDurationsMs":[300],"AttackRange":300.0,
             "Impacts":[{"DelayMs":50,"Power":1.0,"Areas":[{"Radius":300.0,"Atk":1.0}]}],
             "SelfAbnormalities":[{"DelayMs":50,"AbnormalityId":101300,"OnHit":true}]}]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":101300,"DurationMs":27000,"IsBuff":true}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;

    let mut gains = Vec::new();
    let mut stacks = Vec::new();
    for _ in 0..2 {
        client.send(cast(10_100)).await;
        for frame in frames_within(&mut client, Duration::from_millis(500)).await {
            match field_u16(&frame, 2).unwrap() {
                opcode::S_PLAYER_CHANGE_MP => {
                    gains.push(S_PLAYER_CHANGE_MP::decode(&frame).unwrap().Diff)
                }
                opcode::S_ABNORMALITY_BEGIN => {
                    stacks.push(S_ABNORMALITY_BEGIN::decode(&frame).unwrap().Stacks)
                }
                opcode::S_ABNORMALITY_REFRESH => {
                    stacks.push(S_ABNORMALITY_REFRESH::decode(&frame).unwrap().Stacks)
                }
                _ => {}
            }
        }
    }
    assert!(gains.contains(&19), "MP changes: {gains:?}");
    assert_eq!(stacks, [1, 2]);

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn edge_builds_on_hits_and_scythe_spends_it() {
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
    // Torrent of Blows 30100 gives 1 Edge per struck target (`combat/skills/edge_gain.tsv`);
    // Scythe (category 161) spends it.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":30100,"StageDurationsMs":[300],"AttackRange":300.0,
             "Impacts":[{"DelayMs":50,"Power":1.0,"Areas":[{"Radius":300.0,"Atk":1.0}]}]},
            {"TemplateId":10101,"SkillId":300100,"IsNonDamaging":true,"StageDurationsMs":[300],
             "Categories":[1030,161]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;

    let edges = |frames: &[Vec<u8>]| -> Vec<i32> {
        frames
            .iter()
            .filter(|frame| field_u16(frame, 2).unwrap() == opcode::S_PLAYER_STAT_UPDATE)
            .map(|frame| S_PLAYER_STAT_UPDATE::decode(frame).unwrap().Edge)
            .collect()
    };
    let mut seen = Vec::new();
    for _ in 0..2 {
        client.send(cast(30_100)).await;
        seen.extend(edges(
            &frames_within(&mut client, Duration::from_millis(500)).await,
        ));
    }
    assert_eq!(seen.last(), Some(&2), "Edge updates: {seen:?}");
    client.send(cast(300_100)).await;
    let spent = edges(&frames_within(&mut client, Duration::from_millis(400)).await);
    assert_eq!(spent.last(), Some(&0), "Edge updates: {spent:?}");

    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn brawler_punches_build_rage_that_decays_once_hits_stop() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET class=10, level=20", [])
        .unwrap();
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
    // Punch 10100 gives 30 rage per landed targeting (`combat/skills/on_hit_gains.tsv`).
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10111,"SkillId":10100,"StageDurationsMs":[300],"AttackRange":300.0,
             "Impacts":[{"DelayMs":50,"Power":1.0,"Areas":[{"Radius":300.0,"Atk":1.0}]}]}]"#,
    )
    .unwrap();
    // Every landed hit applies the passive's abnormality, which stops the decay while it lasts.
    for (name, data) in [
        (
            "class_skills.json",
            r#"{"10":[{"SkillId":92003,"IsActive":false,"RequiredLevel":1,"Race":-1,"Gender":-1}]}"#,
        ),
        (
            "passivities.json",
            r#"[{"Id":92003,"Type":157,"Method":4,"Value":10153052,"Condition":25}]"#,
        ),
        (
            "abnormalities.json",
            r#"[{"Id":10153052,"DurationMs":1500,"TooltipValues":[{"EffectType":33,"Value":0}]}]"#,
        ),
    ] {
        std::fs::write(temp.path().join(name), data).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    let mut rage = Vec::new();
    for _ in 0..2 {
        client.send(cast(10_100)).await;
        for frame in frames_within(&mut client, Duration::from_millis(500)).await {
            if field_u16(&frame, 2).unwrap() == opcode::S_PLAYER_CHANGE_STAMINA {
                rage.push(S_PLAYER_CHANGE_STAMINA::decode(&frame).unwrap().Current);
            }
        }
    }
    assert_eq!(rage, [30, 60]);
    let held = tokio::time::Instant::now();
    // 10 % of the 3,000 maximum per second empties the pool at the first tick after it.
    assert_eq!(
        client
            .receive_next::<S_PLAYER_CHANGE_STAMINA>()
            .await
            .Current,
        0
    );
    assert!(held.elapsed() > Duration::from_millis(900));
    drop(client);
    server.await.unwrap();
}
