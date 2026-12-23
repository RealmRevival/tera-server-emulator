// SPDX-License-Identifier: AGPL-3.0-only
//! Warrior Edge: built by landed hits, spent by Scythe for more power.

use super::*;

/// Gives 1 Edge.
const TORRENT: u32 = 30_100;
/// Gives 4 Edge with its targeting 12.
const RAIN: u32 = 360_130;
/// Gives 1 Edge with each of its two hits.
const BLADE_WALTZ: u32 = 400_100;
const SCYTHE: u32 = 300_100;
/// A Scythe that strikes far behind its caster.
const SHORT_SCYTHE: u32 = 300_200;

/// The skills above: both Scythes have 1,000 power.
const SKILLS: &str = r#"[
    {"TemplateId":10101,"SkillId":30100,"StageDurationsMs":[100],"AttackRange":300.0,
     "Impacts":[{"DelayMs":0,"Power":1.0,"Areas":[{"Radius":300.0,"Atk":1.0}]}]},
    {"TemplateId":10101,"SkillId":360130,"StageDurationsMs":[100],"AttackRange":300.0,
     "Impacts":[{"DelayMs":0,"Power":1.0,"TargetingId":-1,"TargetingIndex":11,
                 "Areas":[{"Radius":300.0,"Atk":1.0,"MaxTargets":20}]},
                {"DelayMs":10,"Power":1.0,"TargetingId":-1,"TargetingIndex":12,
                 "Areas":[{"Radius":300.0,"Atk":1.0,"MaxTargets":20}]}]},
    {"TemplateId":10101,"SkillId":400100,"StageDurationsMs":[100],"AttackRange":300.0,
     "Impacts":[{"DelayMs":0,"Power":1.0,"TargetingId":1,"TargetingIndex":0,
                 "Areas":[{"Radius":300.0,"Atk":1.0,"MaxTargets":20}]},
                {"DelayMs":30,"Power":1.0,"TargetingId":2,"TargetingIndex":1,
                 "Areas":[{"Radius":300.0,"Atk":1.0,"MaxTargets":20}]}]},
    {"TemplateId":10101,"SkillId":300100,"StageDurationsMs":[100],"AttackRange":300.0,
     "Categories":[1030,161],"TotalAtk":1000.0,
     "Impacts":[{"DelayMs":0,"Power":1000.0,"Areas":[{"Radius":300.0,"Atk":1.0,"MaxTargets":20}]}]},
    {"TemplateId":10101,"SkillId":300200,"StageDurationsMs":[100],"AttackRange":300.0,
     "Categories":[1030,161],"TotalAtk":1000.0,
     "Impacts":[{"DelayMs":0,"Power":1000.0,"Areas":[{"Radius":1.0,"Offset":-250.0,"Atk":1.0}]}]}]"#;

fn cast(skill: u32) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1u64 << 28) | u64::from(skill),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    }
}

/// What one cast did until its action ended.
struct Cast {
    hits: Vec<S_EACH_SKILL_RESULT>,
    stats: Vec<S_PLAYER_STAT_UPDATE>,
}

impl Cast {
    /// Edge as each stat update shows it.
    fn edge(&self) -> Vec<i32> {
        self.stats.iter().map(|stats| stats.Edge).collect()
    }
}

async fn play(client: &mut TestClient, skill: u32) -> Cast {
    client.send(cast(skill)).await;
    let mut done = Cast {
        hits: Vec::new(),
        stats: Vec::new(),
    };
    loop {
        let frame = client.read().await;
        match field_u16(&frame, 2).unwrap() {
            S_EACH_SKILL_RESULT::OPCODE => {
                done.hits.push(S_EACH_SKILL_RESULT::decode(&frame).unwrap());
            }
            S_PLAYER_STAT_UPDATE::OPCODE => {
                done.stats
                    .push(S_PLAYER_STAT_UPDATE::decode(&frame).unwrap());
            }
            S_ACTION_END::OPCODE => return done,
            _ => {}
        }
    }
}

/// What each of three targets of one strike takes.
const SHARE: f64 = 0.7;

/// Every hit of `cast` has `plain` damage, twice as much when it is critical.
fn assert_hits(cast: &Cast, count: usize, plain: f64, explodes: bool) {
    assert_eq!(cast.hits.len(), count);
    for hit in &cast.hits {
        let expected = plain * if hit.Crit { 2.0 } else { 1.0 };
        assert_eq!(hit.StackExplode, explodes);
        assert!(
            (hit.Value as f64 - expected).abs() <= 1.0,
            "{} for {expected}",
            hit.Value
        );
    }
}

/// A level 1 Warrior before `count` monsters with 100 defence.
async fn warrior(count: usize) -> (TestClient, tokio::task::JoinHandle<()>, tempfile::TempDir) {
    let temp = tempfile::tempdir().unwrap();
    let db = empty_inventory_fixture(&temp.path().join("test.db"));
    let row = "5\t9\t92\t16280.0\t1253.0\t-4410.0\n";
    for (name, text) in [
        (
            "npcs.tsv",
            "header\n9\t92\t31\t1\t100000000\t1\t0\tDummy\t0\t0\t0\t0\t0\t0\t0\t100\t0\t0\t0\t0\t\t0\t0\t0\t0\t0\t0\n"
                .to_owned(),
        ),
        ("spawns.tsv", format!("header\n{}", row.repeat(count))),
        ("player_skills.json", SKILLS.to_owned()),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    for _ in 0..count {
        client.receive_next::<S_SPAWN_NPC>().await;
    }
    (client, server, temp)
}

/// 1 x 3 x 1.58 x 1,000 / 100, times 1.2 for the class and 1.44 for its level.
const PLAIN: f64 = 47.4 * 1.2 * 1.44;

#[tokio::test]
async fn scythe_explodes_on_every_target_and_spends_ten_edge_once() {
    let (mut client, server, _temp) = warrior(3).await;
    assert_hits(&play(&mut client, SCYTHE).await, 3, PLAIN * SHARE, false);
    // Only one of the two targetings gives Edge, once for its three targets, and ten is the most.
    for edge in [4, 8, 10] {
        let rain = play(&mut client, RAIN).await;
        assert_eq!((rain.hits.len(), rain.edge()), (6, vec![edge]));
        let stats = &rain.stats[0];
        assert_eq!(stats.EdgeMin, 3);
        assert!((stats.EdgePercentage - edge as f32 / 10.0).abs() < 1e-6);
        assert!((7_000..=8_000).contains(&stats.EdgeTimeRemaining));
    }
    // Its own power and 12.5 times as much, on each of the three.
    let scythe = play(&mut client, SCYTHE).await;
    assert_hits(&scythe, 3, PLAIN * 13.5 * SHARE, true);
    assert_eq!(scythe.edge(), [0]);
    assert_eq!(scythe.stats[0].EdgeTimeRemaining, 0);
    assert_hits(&play(&mut client, SCYTHE).await, 3, PLAIN * SHARE, false);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn both_hits_of_blade_waltz_give_edge_once_for_all_their_targets() {
    let (mut client, server, _temp) = warrior(3).await;
    for edge in [[1, 2], [3, 4]] {
        let waltz = play(&mut client, BLADE_WALTZ).await;
        assert_eq!((waltz.hits.len(), waltz.edge()), (6, edge.to_vec()));
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn too_little_edge_and_a_miss_spend_nothing() {
    let (mut client, server, _temp) = warrior(1).await;
    assert_eq!(play(&mut client, TORRENT).await.edge(), [1]);
    // Below three Edge a Scythe is an ordinary hit.
    let scythe = play(&mut client, SCYTHE).await;
    assert_hits(&scythe, 1, PLAIN, false);
    assert_eq!(scythe.edge(), [0; 0]);
    assert_eq!(play(&mut client, RAIN).await.edge(), [5]);
    let missed = play(&mut client, SHORT_SCYTHE).await;
    assert_eq!((missed.hits.len(), missed.edge()), (0, Vec::new()));
    // Five Edge: 1 + 1.1 and two sevenths of the 11.4 that ten add.
    let scythe = play(&mut client, SCYTHE).await;
    assert_hits(&scythe, 1, PLAIN * (2.1 + 11.4 * 2.0 / 7.0), true);
    assert_eq!(scythe.edge(), [0]);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn edge_runs_out_after_eight_seconds_without_a_hit() {
    let (mut client, server, _temp) = warrior(1).await;
    assert_eq!(play(&mut client, RAIN).await.edge(), [4]);
    let started = tokio::time::Instant::now();
    // Longer than the read deadline of the test client.
    tokio::time::sleep(Duration::from_secs(5)).await;
    // Leaving combat may show the stats once more, with the Edge still there.
    let stats = loop {
        let stats = client.receive_next::<S_PLAYER_STAT_UPDATE>().await;
        if stats.Edge != 4 {
            break stats;
        }
    };
    assert_eq!((stats.Edge, stats.EdgeTimeRemaining), (0, 0));
    assert!(started.elapsed() >= Duration::from_millis(7_500));
    assert_hits(&play(&mut client, SCYTHE).await, 1, PLAIN, false);
    drop(client);
    server.await.unwrap();
}
