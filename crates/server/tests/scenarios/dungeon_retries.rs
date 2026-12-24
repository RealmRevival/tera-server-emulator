// SPDX-License-Identifier: AGPL-3.0-only

//! Getting up for gold in the middle of a dungeon ("Neophyte Resuscitation").
use super::*;

/// Velik's Dream: the only one whose price grows with each use. It is for one player.
const DREAM: i32 = 9681;
const DREAM_DOOR: [f32; 3] = [38_292.0, -114_217.0, 17_211.0];
/// Akasha's Trial, whose copies are kept for a while. A retry costs 30 gold.
const TRIAL: i32 = 9031;
const TRIAL_DOOR: [f32; 3] = [68_482.0, 125_779.0, 776.0];
const OUTSIDE: [f32; 3] = [16_260.0, 1_253.0, -4_410.0];
const GOLD: i64 = 10_000;
const RETRY: u32 = 6;
const ELIXIR: u32 = 4_020;

/// A monster that kills with one blow stands at the door of each dungeon. Alice has `gold`.
async fn world(gold: i64, connections: usize) -> World {
    let spawn = |zone: i32, [x, y, z]: [f32; 3]| {
        format!(
            r#"{{"ZoneId":{zone},"X":{},"Y":{y:?},"Z":{z:?}}}"#,
            x + 20.0
        )
    };
    let monster = format!(
        r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":502}},"Name":"Reaper","Level":60,
            "MaxHp":100000,"Behavior":{{"Aggressive":true,"AggroRadius":500.0,"AttackRange":300.0,
            "AttackDamage":100000000,"AttackCooldownMs":500}},"Spawns":[{},{}]}}]}}"#,
        spawn(DREAM, DREAM_DOOR),
        spawn(TRIAL, TRIAL_DOOR)
    );
    let attack = r#"[{"HuntingZoneId":9,"TemplateId":502,"Skills":[
        {"SkillId":1106,"DurationMs":400,"AttackRange":300.0}]}]"#;
    let gifts = r#"[{"Id":4020,"DurationMs":1800000,"IsBuff":true,"Kind":9661,"Level":3},
        {"Id":4022,"DurationMs":1800000,"IsBuff":true,"Kind":9662,"Level":6},
        {"Id":60950514,"DurationMs":5000,"IsBuff":true,"Kind":48002,"Level":3,"Immunity":9}]"#;
    Setup::new()
        .level(60)
        .file("quests.json", "[]")
        .file("gameplay.json", monster)
        .file("npc_skills.json", attack)
        .file("abnormalities.json", gifts)
        .sql(&format!("UPDATE characters SET money={}", gold * GOLD))
        .host(connections)
        .await
}

fn gold(world: &World) -> i64 {
    let sql = "SELECT money FROM characters WHERE id=1";
    let money: i64 = world.sql.query_row(sql, [], |row| row.get(0)).unwrap();
    money / GOLD
}

async fn go(client: &mut TestClient, zone: i32, [x, y, z]: [f32; 3]) {
    console(client, &format!("/@teleport {zone} {x} {y} {z}")).await;
    assert_eq!(client.receive_next::<S_LOAD_TOPO>().await.Zone, zone);
    arrive(client).await;
}

/// Waits for the offer that comes with the next death: price in gold and how often it was used.
async fn offered(client: &mut TestClient) -> (i32, i64, i32) {
    let offer = client.receive_next::<S_SHOW_DUNGEON_RETRY_UI>().await;
    (offer.Retry, offer.Price / GOLD, offer.Used)
}

async fn revive(client: &mut TestClient, kind: u32) -> Vec<Vec<u8>> {
    let request = C_REVIVE_NOW { Type: kind, Id: 0 };
    ask(client, request).await
}

/// Whether the client heard that the player lives again.
fn lives(frames: &[Vec<u8>]) -> bool {
    all::<S_CREATURE_LIFE>(frames)
        .iter()
        .any(|life| life.GameId == player_game_id(1) && life.Alive)
}

#[tokio::test]
async fn the_dead_get_up_for_gold_and_pay_more_each_time() {
    let world = world(1_300, 1).await;
    let mut alice = world.alice().await;
    go(&mut alice, DREAM, DREAM_DOOR).await;
    assert_eq!(offered(&mut alice).await, (8, 500, 0));

    // No, thank you: the ordinary window, and the offer once more after five seconds.
    let asked = tokio::time::Instant::now();
    send_empty(&mut alice, opcode::C_CANCEL_DUNGEON_RETRY).await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    told(&mut alice, "SMT_SHOW_DUNGEON_RETRY_CANCEL_REACTION").await;
    assert_eq!(offered(&mut alice).await, (8, 500, 0));
    assert_eq!(asked.elapsed().as_secs(), 5);

    // Two clicks pay once.
    let twice = C_REVIVE_NOW { Type: RETRY, Id: 0 };
    alice.send(twice.clone()).await;
    let frames = ask(&mut alice, twice).await;
    assert!(lives(&frames));
    assert_eq!(gold(&world), 800);
    let hp = all::<S_CREATURE_CHANGE_HP>(&frames).pop().unwrap();
    assert_eq!(hp.CurHp, hp.MaxHp);
    let gifts = all::<S_ABNORMALITY_BEGIN>(&frames);
    let gifts: Vec<u32> = gifts.iter().map(|gift| gift.Id).collect();
    assert_eq!(gifts, [ELIXIR, 4_022, 60_950_514]);

    // The monster has not gone, but it cannot hurt her for five seconds.
    let up = tokio::time::Instant::now();
    assert_eq!(offered(&mut alice).await, (8, 750, 1));
    assert!(up.elapsed().as_secs() >= 5, "{:?}", up.elapsed());
    assert!(lives(&revive(&mut alice, RETRY).await));
    assert_eq!(gold(&world), 50);

    // The third time is too much for her. She may still go back.
    assert_eq!(offered(&mut alice).await, (8, 1_125, 2));
    let frames = revive(&mut alice, RETRY).await;
    assert!(!lives(&frames) && says(&frames, "SMT_NOT_ENOUGH_MONEY"));
    assert_eq!(all::<S_SHOW_DUNGEON_RETRY_UI>(&frames).len(), 1);
    assert_eq!(gold(&world), 50);
    alice.send(C_REVIVE_NOW { Type: 0, Id: 0 }).await;
    assert!(alice.receive_next::<S_CREATURE_LIFE>().await.Alive);
    assert_ne!(alice.receive_next::<S_LOAD_TOPO>().await.Zone, DREAM);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn going_out_and_in_gives_no_uses_back() {
    let world = world(100, 1).await;
    let mut alice = world.alice().await;
    go(&mut alice, TRIAL, TRIAL_DOOR).await;
    assert_eq!(offered(&mut alice).await, (3, 30, 0));
    assert!(lives(&revive(&mut alice, RETRY).await));
    // While she cannot be hurt.
    go(&mut alice, 5, OUTSIDE).await;
    go(&mut alice, TRIAL, TRIAL_DOOR).await;
    assert_eq!(offered(&mut alice).await, (3, 30, 1));

    // Whoever knows the dungeon too well gets no offer, not even by asking.
    let clears = "INSERT INTO character_dungeon_clears(character_id,continent_id,clears)
        VALUES (1,9031,999)";
    world.sql.execute(clears, []).unwrap();
    let frames = revive(&mut alice, RETRY).await;
    assert!(!lives(&frames));
    assert_eq!(all::<S_SHOW_DEAD_UI>(&frames).len(), 1);
    assert_eq!(gold(&world), 70);
    drop(alice);
    world.end().await;
}
