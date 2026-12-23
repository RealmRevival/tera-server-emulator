// SPDX-License-Identifier: AGPL-3.0-only
//! Fixed losses of HP that monster skills cause besides their attack.

use super::*;

const HELD: u32 = 20_100;
const WALL: u32 = 290_100;

/// A character of `class` beside a wolf whose bite has no attack but this change of HP, and
/// comes twice a second. A block absorbs everything.
async fn beside_a_wolf(
    class: i32,
    change: &str,
) -> (tempfile::TempDir, TestClient, tokio::task::JoinHandle<()>) {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    let db: Database = Arc::new(Mutex::new(
        Store::open(&temp.path().join("test.db")).unwrap(),
    ));
    db.lock()
        .create(
            "first",
            &C_CREATE_USER {
                Name: "Alice".into(),
                Class: class,
                ..Default::default()
            },
        )
        .unwrap();
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Wolf","Level":5,
            "MaxHp":5000,"Behavior":{"Aggressive":true,"AggroRadius":300.0,"AttackRange":250.0,
            "AttackDamage":0,"AttackCooldownMs":500},
            "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":9,"TemplateId":502,"Skills":[{{"SkillId":1106,"DurationMs":700,
                "AttackRange":250.0,"Impacts":[{{"DelayMs":100,"Areas":[
                    {{"Radius":250.0,"HpChange":{change}}}]}}]}}]}}]"#
        ),
    );
    let template = 10_101 + class;
    write(
        "player_skills.json",
        &format!(
            r#"[{{"TemplateId":{template},"SkillId":{HELD},"Defence":{{}}}},
                {{"TemplateId":{template},"SkillId":{WALL},"Defence":{{}}}}]"#
        ),
    );
    blocks::grant_block_value(&temp, 1_000_000);
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let client = TestClient::connect(address, "first", 1).await;
    (temp, client, server)
}

/// The next hit on the player: what it shows, and the change of HP that follows.
async fn bitten(client: &mut TestClient) -> (S_EACH_SKILL_RESULT, S_CREATURE_CHANGE_HP) {
    loop {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Target == player_game_id(1) {
            let change = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
            assert_eq!(change.Target, hit.Target);
            return (hit, change);
        }
    }
}

async fn hold(client: &mut TestClient, skill: u32) {
    client
        .send(C_PRESS_SKILL {
            SkillId: (1u64 << 28) | u64::from(skill),
            Press: true,
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            Heading: 0,
        })
        .await;
    let held = client.receive_next::<S_ACTION_STAGE>();
    assert_eq!(held.await.SkillId & 0x0FFF_FFFF, u64::from(skill));
}

#[tokio::test]
async fn a_share_of_the_maximum_goes_through_a_block_and_can_kill() {
    let (_temp, mut client, server) = beside_a_wolf(0, r#"{"Share":-0.3}"#).await;
    let (hit, change) = bitten(&mut client).await;
    let loss = (change.MaxHp as f64 * 0.3) as i64;
    assert_eq!((hit.Type, hit.Value, hit.Crit), (1, loss, false));
    assert_eq!((change.CurHp, change.Diff), (change.MaxHp - loss, -loss));
    // The block absorbs any attack, but not this.
    hold(&mut client, HELD).await;
    let mut left = change.CurHp;
    loop {
        let (hit, change) = bitten(&mut client).await;
        assert_eq!(hit.Value, loss);
        assert_eq!(change.CurHp, (left - loss).max(0));
        left = change.CurHp;
        if left == 0 {
            break;
        }
    }
    let life = client.receive_next::<S_CREATURE_LIFE>().await;
    assert_eq!((life.GameId, life.Alive), (player_game_id(1), false));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn only_a_shield_wall_keeps_fixed_points_off() {
    let (_temp, mut client, server) = beside_a_wolf(1, r#"{"Points":-15.0}"#).await;
    let (hit, change) = bitten(&mut client).await;
    assert_eq!((hit.Value, change.Diff), (15, -15));
    hold(&mut client, WALL).await;
    // A bite may have come before the wall stood.
    tokio::time::sleep(Duration::from_millis(1_600)).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    client.receive_next::<S_RESPONSE_GAMESTAT_PONG>().await;
    tokio::time::sleep(Duration::from_millis(1_600)).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let mut bites = 0;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ACTION_STAGE => bites += 1,
            opcode::S_EACH_SKILL_RESULT => panic!("the wall let the loss through"),
            opcode::S_RESPONSE_GAMESTAT_PONG => break,
            _ => {}
        }
    }
    assert!(bites > 0, "the wolf stopped biting");
    drop(client);
    server.await.unwrap();
}
