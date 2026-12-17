// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use tera_database::QuestStart;

async fn run_work_outcome(solo: bool) {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    db.lock()
        .accept_quest(
            1,
            QuestStart {
                id: 4012,
                step: 1,
                target_count: 2,
            },
        )
        .unwrap();
    std::fs::write(
        temp.path().join("quests.json"),
        r#"[{
        "QuestId":4012,"IsMission":true,"AutoComplete":true,
        "Tasks":[{"Id":1,"Kind":3,"Objectives":[{"WorkObjectId":8100,"RequiredCount":2}]}]
    }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("work_objects.json"),
        r#"[{
        "TemplateId":8100,"QuestId":4012,"FirstTask":1,"LastTask":1,"PrepareMs":50,
        "Locations":[{"ZoneId":5,"X":16270,"Y":1253,"Z":-4410}]
    }]"#,
    )
    .unwrap();
    std::fs::write(
        temp.path().join("npcs.tsv"),
        concat!(
            "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n",
            "77\t24\t101\t1\t1000\t1\t0\tTest NPC\n",
        ),
    )
    .unwrap();
    std::fs::write(
        temp.path().join("abnormalities.json"),
        r#"[{"Id":888,"DurationMs":1200}]"#,
    )
    .unwrap();
    let overlay = temp.path().join("world-content.json");
    std::fs::write(&overlay, r#"{"workEffects":[{
        "templateId":8100,"questId":4012,"firstTask":1,"lastTask":1,
        "outcomes":[{"probability":1.0,
            "spawns":[{"npc":{"huntingZoneId":77,"templateId":24},"count":1,"minDistance":0,"maxDistance":0}],
            "abnormalities":[{"id":888,"radius":150}]}]
    }]}"#).unwrap();
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog.load_world_content(&overlay).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), solo.then_some(5), 2).await;
    let mut first = TestClient::connect(address, "first", 1).await;
    let mut second = TestClient::connect(address, "second", 2).await;
    let work = first.receive::<S_SPAWN_WORKOBJECT>().await;
    first.expect(opcode::S_SET_WORKOBJECT).await;

    first
        .send(C_PREPARE_WORKOBJECT {
            GameId: work.GameId,
        })
        .await;
    let effect = receive_matching::<S_ABNORMALITY_BEGIN>(&mut first, |effect| {
        effect.Target == player_game_id(1)
    })
    .await;
    assert_eq!((effect.Id, effect.Duration), (888, 1200));
    let spawned = receive_matching::<S_SPAWN_NPC>(&mut first, |npc| npc.TemplateId == 24).await;
    assert_eq!(
        (spawned.X, spawned.Y, spawned.Z),
        (16270.0, 1253.0, -4410.0)
    );

    if solo {
        second
            .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
            .await;
        loop {
            let frame = read_packet(&mut second).await;
            match field_u16(&frame, 2).unwrap() {
                opcode::S_RESPONSE_GAMESTAT_PONG => break,
                opcode::S_SPAWN_NPC | opcode::S_ABNORMALITY_BEGIN => {
                    panic!("Effect leaked into another instance")
                }
                _ => {}
            }
        }
    } else {
        let mut got_abnormality = false;
        let mut got_npc = false;
        while !got_abnormality || !got_npc {
            let frame = read_packet(&mut second).await;
            match field_u16(&frame, 2).unwrap() {
                opcode::S_ABNORMALITY_BEGIN => {
                    let effect = S_ABNORMALITY_BEGIN::decode(&frame).unwrap();
                    got_abnormality |= effect.Id == 888 && effect.Target == player_game_id(2);
                }
                opcode::S_SPAWN_NPC => {
                    got_npc |= S_SPAWN_NPC::decode(&frame).unwrap().GameId == spawned.GameId
                }
                _ => {}
            }
        }
        second
            .send(C_PLAYER_LOCATION {
                X: 16500.0,
                Y: 1253.0,
                Z: -4410.0,
                ..Default::default()
            })
            .await;
        second
            .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
            .await;
        while field_u16(&read_packet(&mut second).await, 2).unwrap()
            != opcode::S_RESPONSE_GAMESTAT_PONG
        {}
    }

    first
        .send(C_PREPARE_WORKOBJECT {
            GameId: work.GameId,
        })
        .await;
    let refresh = receive_matching::<S_ABNORMALITY_REFRESH>(&mut first, |effect| {
        effect.Target == player_game_id(1)
    })
    .await;
    assert_eq!(refresh.Id, 888);
    if !solo {
        loop {
            let frame = read_packet(&mut second).await;
            match field_u16(&frame, 2).unwrap() {
                opcode::S_ABNORMALITY_END
                    if S_ABNORMALITY_END::decode(&frame).unwrap().Target == player_game_id(2) =>
                {
                    break;
                }
                opcode::S_ABNORMALITY_REFRESH => assert_ne!(
                    S_ABNORMALITY_REFRESH::decode(&frame).unwrap().Target,
                    player_game_id(2)
                ),
                _ => {}
            }
        }
    }
    loop {
        let frame = read_packet(&mut first).await;
        match field_u16(&frame, 2).unwrap() {
            opcode::S_ABNORMALITY_END
                if S_ABNORMALITY_END::decode(&frame).unwrap().Target == player_game_id(1) =>
            {
                break;
            }
            opcode::S_SPAWN_NPC => panic!("Repeated work spawned a duplicate NPC"),
            _ => {}
        }
    }
    drop(first);
    drop(second);
    server.await.unwrap();
}

async fn read_packet(client: &mut TestClient) -> Vec<u8> {
    tokio::time::timeout(
        Duration::from_secs(3),
        read_frame(&mut client.stream, &mut client.crypto.inbound),
    )
    .await
    .expect("response deadline")
    .unwrap()
}

async fn receive_matching<P: Packet>(client: &mut TestClient, matches: impl Fn(&P) -> bool) -> P {
    loop {
        let bytes = read_packet(client).await;
        if field_u16(&bytes, 2).unwrap() == P::OPCODE {
            let packet = P::decode(&bytes).unwrap();
            if matches(&packet) {
                return packet;
            }
        }
    }
}

#[tokio::test]
async fn weighted_work_outcome_reaches_peers_and_reuses_live_npcs() {
    run_work_outcome(false).await;
}

#[tokio::test]
async fn weighted_work_outcome_stays_in_the_owners_solo_instance() {
    run_work_outcome(true).await;
}
