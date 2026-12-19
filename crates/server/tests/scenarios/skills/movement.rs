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
