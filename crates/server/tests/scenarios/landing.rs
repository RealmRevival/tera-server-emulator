// SPDX-License-Identifier: AGPL-3.0-only
//! Whether debuffs land on what a skill strikes, and what both sides are told.

use super::*;

const SURE: u32 = 62_000;
const HOPELESS: u32 = 62_001;
/// A weakening effect of the client (category 1).
const WEAKENING: u32 = 101_200;

fn begins(client_frame: &[u8]) -> Option<u32> {
    (field_u16(client_frame, 2).unwrap() == opcode::S_ABNORMALITY_BEGIN)
        .then(|| S_ABNORMALITY_BEGIN::decode(client_frame).unwrap().Id)
}

/// A world with a monster beside the players, and a Combo Attack that carries three debuffs.
async fn beside_a_target(
    temp: &tempfile::TempDir,
    (hunting_zone, template): (u16, u32),
    players: usize,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "player_skills.json",
        &format!(
            r#"[{{"TemplateId":10101,"SkillId":10100,"AttackRange":150,"AttackAngle":90,
                 "TargetAbnormalities":[
                    {{"DelayMs":0,"AbnormalityId":{SURE},"Landing":{{"Rate":10.0}}}},
                    {{"DelayMs":0,"AbnormalityId":{HOPELESS},"Landing":{{"Rate":0.000001}}}},
                    {{"DelayMs":0,"AbnormalityId":{WEAKENING},"Landing":{{"Rate":10.0}}}}]}}]"#
        ),
    );
    let slow = r#""DurationMs":10000,"StatEffects":[{"Type":5,"Method":3,"Value":0.5}]"#;
    write(
        "abnormalities.json",
        &format!(
            r#"[{{"Id":{SURE},{slow}}},{{"Id":{HOPELESS},{slow}}},{{"Id":{WEAKENING},{slow}}}]"#
        ),
    );
    write(
        "npcs.tsv",
        &format!(
            "header\n{hunting_zone}\t{template}\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t{}\n",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#
        ),
    );
    write(
        "spawns.tsv",
        &format!("header\n5\t{hunting_zone}\t{template}\t16300\t1253\t-4410\n"),
    );
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    host_test_world(db, Arc::new(catalog), None, players).await
}

fn combo_attack() -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | 10100,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    }
}

/// What the attack does to the monster: the debuffs that began, and the notices.
async fn struck(hunting_zone: u16, template: u32) -> (Vec<u32>, Vec<(u32, u16)>) {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = beside_a_target(&temp, (hunting_zone, template), 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    client.send(combo_attack()).await;
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let (mut begun, mut failed) = (Vec::new(), Vec::new());
    loop {
        let packet = client.read().await;
        begun.extend(begins(&packet));
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_FAIL => {
                let notice = S_ABNORMALITY_FAIL::decode(&packet).unwrap();
                assert_eq!(notice.Target, hit.Target);
                failed.push((notice.Id, notice.Reason));
            }
            opcode::S_RESPONSE_GAMESTAT_PONG => break,
            _ => {}
        }
    }
    drop(client);
    server.await.unwrap();
    (begun, failed)
}

#[tokio::test]
async fn a_debuff_lands_or_is_resisted_and_the_attacker_is_told() {
    let (begun, failed) = struck(9, 92).await;
    assert_eq!(begun, [SURE, WEAKENING]);
    assert_eq!(failed, [(HOPELESS, 2)]);
}

#[tokio::test]
async fn who_comes_later_sees_what_a_monster_carries() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = beside_a_target(&temp, (9, 92), 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    alice.receive_next::<S_SPAWN_NPC>().await;
    alice.send(combo_attack()).await;
    while alice.receive_next::<S_ABNORMALITY_BEGIN>().await.Id != WEAKENING {}
    let mut boris = TestClient::connect(address, "second", 2).await;
    let monster = boris.receive_next::<S_SPAWN_NPC>().await.GameId;
    let mut carried = Vec::new();
    for _ in 0..2 {
        let begin = boris.receive_next::<S_ABNORMALITY_BEGIN>().await;
        assert_eq!((begin.Target, begin.Stacks), (monster, 1));
        assert!((1..10_000).contains(&begin.Duration), "{}", begin.Duration);
        carried.push(begin.Id);
    }
    assert_eq!(carried, [SURE, WEAKENING]);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_boss_is_immune_to_categories_of_debuffs() {
    // Immune to the categories 1, 2, 3 and 20.
    let (begun, failed) = struck(759, 75_941).await;
    assert_eq!(begun, [SURE]);
    assert_eq!(failed, [(HOPELESS, 2), (WEAKENING, 3)]);
}

#[tokio::test]
async fn a_player_is_told_what_it_resisted() {
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":1,"MaxHp":5000,
            "Behavior":{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,"AttackDamage":10,
            "AttackCooldownMs":60000},
            "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":9,"TemplateId":502,"Skills":[{{"SkillId":1106,"DurationMs":1400,
                "AttackRange":250.0,"TargetAbnormalities":[
                    {{"DelayMs":0,"AbnormalityId":{HOPELESS},"Landing":{{"Rate":0.000001}}}},
                    {{"DelayMs":0,"AbnormalityId":{WEAKENING},"Landing":{{"Rate":0.0}}}},
                    {{"DelayMs":0,"AbnormalityId":{SURE},"Landing":{{"Rate":0.0,"Forced":true,
                        "Time":[0.0,0.0,0.0,0.5]}}}}]}}]}}]"#
        ),
    );
    write(
        "abnormalities.json",
        &format!(
            r#"[{{"Id":{SURE},"DurationMs":10000}},{{"Id":{HOPELESS},"DurationMs":10000}},
                {{"Id":{WEAKENING},"DurationMs":10000}}]"#
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut resisted = Vec::new();
    // One without a rate never lands and nobody is told; a forced one needs no rate.
    let forced = loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_RESIST => {
                resisted.push(S_ABNORMALITY_RESIST::decode(&packet).unwrap().Id);
            }
            opcode::S_ABNORMALITY_BEGIN => break S_ABNORMALITY_BEGIN::decode(&packet).unwrap(),
            _ => {}
        }
    };
    assert_eq!((forced.Id, forced.Duration), (SURE, 5_000));
    if resisted.is_empty() {
        resisted.push(client.receive_next::<S_ABNORMALITY_RESIST>().await.Id);
    }
    assert_eq!(resisted, [HOPELESS]);
    drop(client);
    server.await.unwrap();
}

/// Which of three players a wolf beside Alice puts a debuff on with an area as wide as the room:
/// Boris stands 4,000 units away, where he cannot see it, and Chandra in another zone.
async fn debuffed_across_the_room(solo_zone: Option<i32>) -> [bool; 3] {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    db.lock()
        .create(
            "third",
            &C_CREATE_USER {
                Name: "Chandra".into(),
                ..Default::default()
            },
        )
        .unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "UPDATE characters SET zone_id=5,x=16260,y=1253,z=-4410;
             UPDATE characters SET x=20260 WHERE id=2;
             UPDATE characters SET zone_id=6 WHERE id=3;",
        )
        .unwrap();
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":1,"MaxHp":5000,
            "Behavior":{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,"AttackDamage":0,
            "AttackCooldownMs":60000},
            "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":9,"TemplateId":502,"Skills":[{{"SkillId":1308,"DurationMs":1400,
                "AttackRange":250.0,"TargetAbnormalities":[
                    {{"DelayMs":400,"AbnormalityId":{SURE},"Landing":{{"Forced":true}}}}],
                "Impacts":[{{"DelayMs":400,"Areas":[{{"Radius":20000.0,"MaxTargets":1000,
                    "NeedsSight":true,"OnGround":true,"Height":[0.0,60.0]}}]}}]}}]}}]"#
        ),
    );
    write(
        "abnormalities.json",
        &format!(
            r#"[{{"Id":{SURE},"DurationMs":60000,"StatEffects":[{{"Type":5,"Method":3,"Value":0.5}}]}}]"#
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), solo_zone, 3).await;
    // Alice comes last, so everybody is there when the wolf attacks her.
    let mut chandra = TestClient::connect(address, "third", 3).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    loop {
        if begins(&alice.read().await) == Some(SURE) {
            break;
        }
    }
    let mut debuffed = [true, false, false];
    for (index, client) in [(1, &mut boris), (2, &mut chandra)] {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let frames = client.frames_so_far().await;
        debuffed[index] = frames.iter().any(|packet| begins(packet) == Some(SURE));
    }
    drop((alice, boris, chandra));
    server.await.unwrap();
    debuffed
}

#[tokio::test]
async fn a_room_wide_debuff_reaches_the_whole_room_and_nobody_elsewhere() {
    assert_eq!(debuffed_across_the_room(None).await, [true, true, false]);
    // Each player has an instance of the zone.
    assert_eq!(
        debuffed_across_the_room(Some(5)).await,
        [true, false, false]
    );
}
