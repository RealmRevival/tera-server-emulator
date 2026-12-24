// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[tokio::test]
async fn contact_area_at_cast_start_does_not_hit_a_target_in_skill_range() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    // The target stands 70 units ahead: inside the punch's 80-unit area, outside the
    // radius-1 contact area every Brawler punch opens with at t=0.
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16330.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101,
            "SkillId": 10100,
            "AttackRange": 80.0,
            "AttackAngle": 160.0,
            "StageDurationsMs": [600],
            "TotalAtk": 10.0,
            "Impacts": [
                {"DelayMs": 0, "Power": 4.0,
                 "Areas": [{"Radius": 1.0, "Angle": 360.0, "MaxTargets": 20, "Atk": 0.4}]},
                {"DelayMs": 250, "Power": 10.0,
                 "Areas": [{"Radius": 80.0, "Angle": 160.0, "MaxTargets": 10, "Atk": 1.0}]}
            ]
        }]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mob = client.receive::<S_SPAWN_NPC>().await;

    let started = tokio::time::Instant::now();
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16330.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            Target: mob.GameId,
            ..Default::default()
        })
        .await;
    client.receive_next::<S_ACTION_STAGE>().await;
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, mob.GameId);
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "the first hit landed {:?} after the request",
        started.elapsed()
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn projectile_hits_the_first_npc_on_its_path_when_it_arrives() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    // One mob 250 units to the side, closer than the one 300 units ahead on the aim line.
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16260.0\t1503.0\t-4410.0\n\
         5\t827\t5017\t16560.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    // A Fireball-like skill: its only area opens no angle and names the flight range.
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101,
            "SkillId": 10100,
            "AttackRange": 465.0,
            "AttackAngle": 0.0,
            "StageDurationsMs": [939],
            "TotalAtk": 10.0,
            "Impacts": [{"DelayMs": 636, "Power": 10.0,
                "Areas": [{"Radius": 465.0, "Angle": 0.0, "MaxTargets": 1, "Atk": 1.0}]}],
            "Projectile": {"Speed": 930.0, "Range": 465.0, "Radius": 45.0, "LaunchDelayMs": 136}
        }]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut mobs = [
        client.receive::<S_SPAWN_NPC>().await,
        client.receive::<S_SPAWN_NPC>().await,
    ];
    mobs.sort_by(|a, b| a.X.total_cmp(&b.X));
    let [side, ahead] = mobs.map(|mob| mob.GameId);

    let fire = |x: f32, y: f32| C_START_INSTANCE_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        Endpoints: vec![SkillEndpoint {
            X: x,
            Y: y,
            Z: -4380.0,
        }],
        ..Default::default()
    };
    let started = tokio::time::Instant::now();
    client.send(fire(16700.0, 1253.0)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(hit.Target, ahead);
    // Launch (136 ms) and 300 units at 930 units per second.
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "the projectile landed {:?} after the request",
        started.elapsed()
    );

    client.send(fire(16260.0, 1700.0)).await;
    client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(
        client.receive_next::<S_EACH_SKILL_RESULT>().await.Target,
        side
    );
    drop(client);
    server.await.unwrap();
}

/// Shoots an arrow at the crosshair 340 units ahead and tells which of the mobs that stand `at`
/// these places around the archer it struck, in the order they were struck. It goes through
/// two targets and flies 360 units. `named` are the mobs the request names; without it the
/// request aims at nobody. The shot throws its archer back. `cut` lets the archer jump back 350
/// units while the arrow flies.
async fn shoot(at: &[(i32, i32)], named: Option<&[usize]>, cut: bool) -> Vec<usize> {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    let mut spawns = "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n".to_string();
    for (x, y) in at {
        let (x, y) = (16_260 + x, 1_253 + y);
        spawns += &format!("5\t827\t5017\t{x}.0\t{y}.0\t-4410.0\n");
    }
    std::fs::write(temp.path().join("spawns.tsv"), spawns).unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101, "SkillId": 10100, "AttackRange": 360.0, "AttackAngle": 0.0,
            "StageDurationsMs": [1100], "TotalAtk": 10.0, "ShotLeavesMs": 100,
            "StageAnimSeqs": [[{"DurationMs": 600, "XyRate": 1.0, "ZRate": 1.0,
                "Distance": 20.0, "MoveDir": 32767}]],
            "Impacts": [{"DelayMs": 1000, "Power": 10.0, "TargetingId": -1,
                "Areas": [{"Radius": 360.0, "Angle": 0.0, "MaxTargets": 2, "Atk": 1.0}]}]
        }, {
            "TemplateId": 10101, "SkillId": 70100, "IsNonDamaging": true, "MovesCaster": true,
            "StageDurationsMs": [160],
            "StageAnimSeqs": [[{"DurationMs": 160, "XyRate": 1.0, "ZRate": 1.0,
                "Distance": 350.0, "MoveDir": -32768}]]
        }]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut mobs = vec![0; at.len()];
    for _ in at {
        let mob = client.receive::<S_SPAWN_NPC>().await;
        let from =
            |&(x, y): &(i32, i32)| (mob.X - 16_260.0 - x as f32).hypot(mob.Y - 1_253.0 - y as f32);
        let nearest = |a: &usize, b: &usize| from(&at[*a]).total_cmp(&from(&at[*b]));
        mobs[(0..at.len()).min_by(nearest).unwrap()] = mob.GameId;
    }
    if let Some(named) = named {
        client
            .send(C_START_INSTANCE_SKILL {
                SkillId: (1u64 << 28) | 10100,
                X: 16260.0,
                Y: 1253.0,
                Z: -4410.0,
                Targets: named
                    .iter()
                    .map(|&place| InstanceSkillTarget {
                        ArrowId: 0,
                        GameId: mobs[place],
                        HitCylinderId: 0,
                    })
                    .collect(),
                Endpoints: vec![SkillEndpoint {
                    X: 16620.0,
                    Y: 1253.0,
                    Z: -4380.0,
                }],
                ..Default::default()
            })
            .await;
    } else {
        client
            .send(C_START_SKILL {
                SkillId: (1u64 << 28) | 10100,
                X: 16260.0,
                Y: 1253.0,
                Z: -4410.0,
                ..Default::default()
            })
            .await;
    }
    let mut struck = Vec::new();
    if cut {
        tokio::time::sleep(Duration::from_millis(400)).await;
        client
            .send(C_START_SKILL {
                SkillId: (1u64 << 28) | 70100,
                X: 16260.0,
                Y: 1253.0,
                Z: -4410.0,
                DestX: 15910.0,
                DestY: 1253.0,
                DestZ: -4410.0,
                ..Default::default()
            })
            .await;
    }
    let wait = tokio::time::Instant::now() + Duration::from_millis(1_400);
    while tokio::time::Instant::now() < wait {
        tokio::time::sleep(Duration::from_millis(50)).await;
        client
            .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
            .await;
        loop {
            let frame = client.read().await;
            match field_u16(&frame, 2).unwrap() {
                S_EACH_SKILL_RESULT::OPCODE => {
                    let hit = S_EACH_SKILL_RESULT::decode(&frame).unwrap();
                    assert!(hit.Value > 0);
                    struck.push(mobs.iter().position(|&mob| mob == hit.Target).unwrap());
                }
                S_ACTION_END::OPCODE if cut => {
                    let end = S_ACTION_END::decode(&frame).unwrap();
                    if end.SkillId & 0xFFF_FFFF == 70_100 {
                        assert!(end.X < 15_950.0, "the archer stands at {}", end.X);
                    }
                }
                opcode::S_RESPONSE_GAMESTAT_PONG => break,
                _ => {}
            }
        }
    }
    drop(client);
    server.await.unwrap();
    struck
}

const IN_A_ROW: [(i32, i32); 4] = [(100, 0), (200, 0), (300, 0), (700, 0)];

#[tokio::test]
async fn a_shot_strikes_whom_the_crosshair_found() {
    // Not the nearest: the archer aimed over it.
    assert_eq!(shoot(&IN_A_ROW, Some(&[1]), false).await, [1]);
    // An arrow that goes through two targets spares the third.
    assert_eq!(shoot(&IN_A_ROW, Some(&[0, 1, 2]), false).await, [0, 1]);
    // It misses when the crosshair found nobody, and does not reach beyond its range.
    assert!(shoot(&IN_A_ROW, Some(&[]), false).await.is_empty());
    assert!(shoot(&IN_A_ROW, Some(&[3]), false).await.is_empty());
}

#[tokio::test]
async fn a_shot_strikes_nobody_beside_its_way() {
    // One behind the archer and one on each side do not stand in its way; a little beside is
    // where somebody has walked since.
    let around = [(-300, 0), (0, 300), (0, -300), (300, 30)];
    assert_eq!(shoot(&around, Some(&[0, 1, 2, 3, 3]), false).await, [3]);
}

#[tokio::test]
async fn a_shot_nobody_aimed_flies_ahead_although_it_throws_its_archer_back() {
    assert_eq!(shoot(&IN_A_ROW, None, false).await, [0, 1]);
}

#[tokio::test]
async fn an_arrow_that_has_left_lands_after_its_archer_jumped_away() {
    assert_eq!(shoot(&[(350, 0)], Some(&[0]), true).await, [0]);
}

#[tokio::test]
async fn skill_without_destination_starts_where_the_client_stands() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{
            "TemplateId": 10101,
            "SkillId": 70100,
            "IsNonDamaging": true,
            "MovesCaster": true,
            "RootMotionDistance": -200.0,
            "StageDurationsMs": [757],
            "StageAnimSeqs": [[{"DurationMs": 757, "XyRate": 2.0, "ZRate": 1.0, "Distance": 200.0, "MoveDir": 32767}]]
        }]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    // A Backstep arrives with a zero destination, a little ahead of the last reported position
    // and facing the other way.
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 70100,
            Heading: 32_480,
            X: 16_313.0,
            Y: 1_249.0,
            Z: -4_410.0,
            Moving: true,
            ..Default::default()
        })
        .await;
    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(
        (stage.X, stage.Y, stage.Heading),
        (16_313.0, 1_249.0, 32_480)
    );
    // The stage names where the Backstep ends and leaves the motion to the animation.
    assert!(stage.AnimSeq.is_empty());
    assert!(
        (stage.DestX - 16_513.0).abs() < 5.0,
        "the stage ends at {}",
        stage.DestX
    );
    let end = client.receive_next::<S_ACTION_END>().await;
    // 200 units backwards from a heading of about 178 degrees.
    assert!(
        (end.X - 16_513.0).abs() < 5.0,
        "the action ended at {}",
        end.X
    );
    drop(client);
    server.await.unwrap();
}

/// Hits one mob with two slices of the same punch, whose `Targeting@id`s are `ids`, and
/// counts the hit results of the cast.
async fn punch_hits(ids: [i32; 2]) -> usize {
    hits_of(&format!(
        r#"{{"DelayMs": 150, "Power": 10.0, "TargetingId": {},
             "Areas": [{{"Radius": 120.0, "Angle": 160.0, "MaxTargets": 10, "Atk": 1.0}}]}},
           {{"DelayMs": 200, "Power": 10.0, "TargetingId": {},
             "Areas": [{{"Radius": 120.0, "Angle": 160.0, "MaxTargets": 10, "Atk": 1.0}}]}}"#,
        ids[0], ids[1]
    ))
    .await
}

/// Hits one mob 70 units ahead with a skill of these impacts and counts the hit results.
async fn hits_of(impacts: &str) -> usize {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t827\t5017\t16330.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    // Brawler punches author an on-hit effect, which used to switch the per-cast check off.
    std::fs::write(
        temp.path().join("player_skills.json"),
        format!(
            r#"[{{
            "TemplateId": 10101, "SkillId": 10100, "AttackRange": 80.0, "AttackAngle": 160.0,
            "StageDurationsMs": [500], "TotalAtk": 10.0,
            "SelfAbnormalities": [{{"DelayMs": 0, "AbnormalityId": 10153060, "OnHit": true}}],
            "Impacts": [
                {{"DelayMs": 0, "Power": 4.0, "SuperArmorReflect": true,
                  "Areas": [{{"Radius": 200.0, "Angle": 360.0, "MaxTargets": 20, "Atk": 0.4}}]}},
                {impacts}
            ]
        }}]"#
        ),
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mob = client.receive::<S_SPAWN_NPC>().await;
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            DestX: 16330.0,
            DestY: 1253.0,
            DestZ: -4410.0,
            Target: mob.GameId,
            ..Default::default()
        })
        .await;
    let mut hits = 0;
    loop {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_EACH_SKILL_RESULT::OPCODE => {
                let hit = S_EACH_SKILL_RESULT::decode(&frame).unwrap();
                assert!(hit.Value > 0, "the super-armor reflection struck as a hit");
                hits += 1;
            }
            S_ACTION_END::OPCODE => break,
            _ => {}
        }
    }
    drop(client);
    server.await.unwrap();
    hits
}

#[tokio::test]
async fn slices_sharing_a_targeting_id_strike_a_target_once() {
    assert_eq!(punch_hits([1, 1]).await, 1);
}

#[tokio::test]
async fn independent_targetings_each_strike() {
    assert_eq!(punch_hits([-1, -1]).await, 2);
    assert_eq!(punch_hits([1, 2]).await, 2);
}

#[tokio::test]
async fn a_second_hit_starts_from_the_struck_target() {
    // The follow-up circle is far too small to reach the mob from the caster. It strikes the
    // mob again, whether it has an ID of its own or shares a positive one (One-Inch Punch).
    let slices = |id: i32, first_radius: f32| {
        format!(
            r#"{{"DelayMs": 100, "Power": 10.0, "TargetingId": {id},
                 "Areas": [{{"Radius": {first_radius}, "MaxTargets": 10, "Atk": 1.0}}]}},
               {{"DelayMs": 0, "Power": 5.0, "TargetingId": {id}, "SecondHit": true,
                 "Areas": [{{"Radius": 10.0, "MaxTargets": 10, "Atk": 0.5}}]}}"#
        )
    };
    assert_eq!(hits_of(&slices(-1, 120.0)).await, 2);
    assert_eq!(hits_of(&slices(1, 120.0)).await, 2);
    // Without a landed first hit there is no second one.
    assert_eq!(hits_of(&slices(-1, 5.0)).await, 0);
}
