// SPDX-License-Identifier: AGPL-3.0-only
//! What a skill and buffs for monsters add to a hit: critical rates, critical power and the
//! levels since it was learned.

use super::*;

const AT: [f32; 3] = [16260.0, 1253.0, -4410.0];

fn cast(skill: u32) -> C_START_SKILL {
    let [x, y, z] = AT;
    C_START_SKILL {
        SkillId: (1u64 << 28) | u64::from(skill),
        X: x,
        Y: y,
        Z: z,
        DestX: x + 20.0,
        DestY: y,
        DestZ: z,
        ..Default::default()
    }
}

/// A monster of level 1 with 100 defence, 20 units ahead of the first character.
fn dummy(dir: &std::path::Path) {
    std::fs::write(
        dir.join("npcs.tsv"),
        "header\n9\t92\t31\t1\t100000000\t1\t0\tDummy\t0\t0\t0\t0\t0\t0\t0\t100\t0\t0\t0\t0\t\t0\t0\t0\t0\t0\t0\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("spawns.tsv"),
        "header\n5\t9\t92\t16280.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
}

/// A Slayer whose skill 280101 hits critically 100 times as often, which is always.
async fn slayer(
    abnormalities: &str,
) -> (TestClient, tokio::task::JoinHandle<()>, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET class=2", [])
        .unwrap();
    dummy(temp.path());
    std::fs::write(temp.path().join("abnormalities.json"), abnormalities).unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10103,"SkillId":280101,"StageDurationsMs":[100],"AttackRange":300.0,
             "Impacts":[{"DelayMs":0,"Power":1000.0,"Areas":[{"Radius":300.0,"Atk":1.0}]}]}]"#,
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    (client, server, temp)
}

/// What the next hit of `skill` does, once the cast is over.
async fn strike(client: &mut TestClient, skill: u32) -> S_EACH_SKILL_RESULT {
    client.send(cast(skill)).await;
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    client.receive_next::<S_ACTION_END>().await;
    hit
}

#[tokio::test]
async fn the_rate_of_a_skill_makes_its_hits_critical() {
    let (mut client, server, _temp) = slayer("[]").await;
    for _ in 0..4 {
        let hit = strike(&mut client, 280_101).await;
        // 1 x 3 x 1.7 x 1,000 / 100, times 1.2 at level 1, times 2 as a critical hit.
        assert_eq!((hit.Crit, hit.Value), (true, 122));
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn critical_power_against_monsters_joins_that_of_the_holder() {
    // Dragon Power: +2 critical power against monsters (36).
    let (mut client, server, _temp) = slayer(
        r#"[{"Id":6002,"DurationMs":60000,"IsBuff":true,"StatEffects":[{"Type":36,"Method":2,"Value":2.0}]}]"#,
    )
    .await;
    assert_eq!(strike(&mut client, 280_101).await.Value, 122);
    client
        .send(C_CHAT {
            Channel: 0,
            Message: "/@abnormality 6002 60000".into(),
        })
        .await;
    assert_eq!(client.receive_next::<S_ABNORMALITY_BEGIN>().await.Id, 6002);
    // 61.2 x (2 + 2).
    assert_eq!(strike(&mut client, 280_101).await.Value, 244);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn levels_above_the_learn_level_strengthen_a_skill_and_its_chain() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = empty_inventory_fixture(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET level=11", [])
        .unwrap();
    dummy(temp.path());
    let skill = |id: u32, next: u32| {
        format!(
            r#"{{"TemplateId":10101,"SkillId":{id},"StageDurationsMs":[100],"AttackRange":300.0,"NextSkillId":{next},"LeadsTo":[{next}],
                "Impacts":[{{"DelayMs":0,"Power":1000.0,"Areas":[{{"Radius":300.0,"Atk":1.0}}]}}]}}"#
        )
    };
    for (name, text) in [
        (
            "player_skills.json",
            format!("[{},{},{}]", skill(20_100, 20_101), skill(20_101, 0), skill(20_120, 0)),
        ),
        (
            "class_skills.json",
            r#"{"0":[{"SkillId":20100,"IsActive":true,"RequiredLevel":1,"Race":0,"Gender":0,"AutoLearn":true},
                     {"SkillId":20100,"IsActive":true,"RequiredLevel":1,"Race":-1,"Gender":-1,"AutoLearn":false},
                     {"SkillId":20120,"IsActive":true,"RequiredLevel":1,"Race":0,"Gender":0,"AutoLearn":true}]}"#
                .to_owned(),
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    // Ten levels above the monster's: 47.4 x 1.2 x 1.44 x 1.3, and 35% more for ten levels above
    // the learn level. 20120 is a gift no trainer teaches.
    for (skill, more) in [(20_100, 1.35), (20_101, 1.35), (20_120, 1.0)] {
        let hit = strike(&mut client, skill).await;
        let expected = 47.4 * 1.2 * 1.44 * 1.3 * more * if hit.Crit { 2.0 } else { 1.0 };
        assert!(
            (hit.Value as f64 - expected).abs() <= 1.0,
            "{} for {expected}",
            hit.Value
        );
    }
    drop(client);
    server.await.unwrap();
}
