// SPDX-License-Identifier: AGPL-3.0-only
//! Projectiles and second hits among several monsters, and one with a big body.

use super::placed::{cast, decoded, until};
use super::*;

/// How many hits each of the monsters takes that stand at these places around a character of
/// `class`, `radius` wide, until `ms` after the last request. The requests go out one after the
/// other, each after its pause.
async fn hits(
    class: i32,
    (radius, at): (f32, &[(i32, i32)]),
    skills: &str,
    requests: &[(u64, u64)],
    ms: u64,
) -> Vec<usize> {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET class=?1 WHERE id=1", [class])
        .unwrap();
    put(
        &temp,
        "npcs.tsv",
        format!(
            "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\t\
             appear_quest_id\tappear_quest_task_id\thide_quest_id\thide_quest_task_id\texp\t\
             hide_at_task_start\tattack\tdefence\tsize\twide_broadcaster\twalk_speed\t\
             run_speed\thit_cylinders\tanger_gauge\n\
             38\t34\t300930\t70\t900000000\t1.0\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t160\t2\t0\t\
             0\t0\t[{{\"radius\":{radius:.1},\"angle\":0.0,\"distance\":0.0,\"z\":0.0,\
             \"height\":120.0}}]\t0\n"
        ),
    );
    let mut spawns = "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n".to_string();
    for (x, y) in at {
        let (x, y) = (16_260 + x, 1_253 + y);
        spawns += &format!("5\t38\t34\t{x}.0\t{y}.0\t-4410.0\n");
    }
    put(&temp, "spawns.tsv", spawns);
    put(&temp, "player_skills.json", skills);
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
    for &(pause, skill) in requests {
        tokio::time::sleep(Duration::from_millis(pause)).await;
        client
            .send(C_START_SKILL {
                DestX: 16_900.0,
                ..cast(skill)
            })
            .await;
    }
    tokio::time::sleep(Duration::from_millis(ms)).await;
    client
        .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
        .await;
    let frames = until::<S_RESPONSE_GAMESTAT_PONG>(&mut client).await;
    drop(client);
    server.await.unwrap();
    let results = decoded::<S_EACH_SKILL_RESULT>(&frames);
    let hurt = |mob| {
        results
            .iter()
            .filter(move |hit| hit.Target == mob && hit.Value > 0)
    };
    mobs.into_iter().map(|mob| hurt(mob).count()).collect()
}

/// A shell that flies through everybody. A blast waits in it for the second button.
const WAITING: &str = r#"[
    {"TemplateId":10110,"SkillId":71101,"StageDurationsMs":[100],"AttackRange":10.0,
     "Launches":[{"SkillId":71120,"Speed":200.0,"Range":550.0,"Radius":60.0,"Height":30.0}]},
    {"TemplateId":10110,"SkillId":71103,"StageDurationsMs":[100],"AttackRange":10.0,
     "SparesEnemies":true,"SetsOff":true},
    {"TemplateId":10110,"SkillId":71120,"LifeMs":6000,"TotalAtk":5.0,"Collides":true,
     "WaitsForShot":true,"Placements":[{"SkillId":71121,"AtEnd":true}],
     "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":5.0,
                 "Areas":[{"Radius":0.0,"Angle":0.0,"MaxTargets":20,"Atk":1.0}]}]},
    {"TemplateId":10110,"SkillId":71121,"LifeMs":5000,"TotalAtk":50.0,"Collides":true,
     "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":0.0,"Areas":[{"Radius":10.0,"MaxTargets":20}]},
                {"DelayMs":0,"TargetingId":-1,"TargetingIndex":1,"SecondHit":true,"Power":50.0,
                 "Areas":[{"Radius":125.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;

#[tokio::test]
async fn a_waiting_blast_goes_off_only_when_its_caster_presses_again() {
    let at = [(100, 0), (150, 0), (500, 0)];
    let row = (20.0, &at[..]);
    assert_eq!(
        hits(9, row, WAITING, &[(0, 71_101)], 3_300).await,
        [1, 1, 1]
    );
    // After a second it is 200 units ahead: it has passed the first two, which take the blast
    // as well as long as it is between 130 and 245. The third takes neither that nor the shell.
    let twice = [(0, 71_101), (900, 71_103)];
    assert_eq!(hits(9, row, WAITING, &twice, 1_800).await, [2, 2, 0]);
}

#[tokio::test]
async fn a_shell_that_goes_off_at_the_first_strikes_everybody_around_once() {
    // Detonate: the area of its strike has a radius.
    let shell = r#"[
        {"TemplateId":10110,"SkillId":420101,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":420120,"Speed":1500.0,"Range":750.0,"Radius":60.0,"Height":30.0}]},
        {"TemplateId":10110,"SkillId":420120,"LifeMs":5000,"TotalAtk":10.0,"Collides":true,
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":10.0,
                     "Areas":[{"Radius":60.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    let at = [(150, 0), (230, 0), (400, 0)];
    let row = (20.0, &at[..]);
    assert_eq!(hits(9, row, shell, &[(0, 420_101)], 900).await, [1, 1, 0]);
}

#[tokio::test]
async fn a_shell_strikes_the_edge_of_a_big_body() {
    let shell = r#"[
        {"TemplateId":10105,"SkillId":350100,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":350120,"Speed":1000.0,"Range":300.0,"Radius":10.0,"Height":30.0}]},
        {"TemplateId":10105,"SkillId":350120,"LifeMs":2000,"TotalAtk":10.0,"Collides":true,
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":10.0,
                     "Areas":[{"Radius":0.0,"Angle":0.0,"MaxTargets":1,"Atk":1.0}]}]}]"#;
    let request = [(0, 350_100)];
    // Its edge is 250 units away, its middle 550.
    let boss = [(550, 0)];
    assert_eq!(hits(4, (300.0, &boss), shell, &request, 800).await, [1]);
    assert_eq!(hits(4, (200.0, &boss), shell, &request, 800).await, [0]);
    // It passes the middle at a distance of 280 units.
    assert_eq!(
        hits(4, (300.0, &[(200, 280)]), shell, &request, 800).await,
        [1]
    );
}

#[tokio::test]
async fn everybody_struck_first_starts_a_second_hit() {
    let skill = r#"[{"TemplateId":10101,"SkillId":31130,"AttackRange":100.0,"StageDurationsMs":[600],
        "TotalAtk":10.0,"Impacts":[
        {"DelayMs":100,"Power":8.0,"TargetingId":1,"Areas":[{"Radius":120.0,"MaxTargets":20,"Atk":0.8}]},
        {"DelayMs":0,"Power":2.0,"TargetingId":1,"TargetingIndex":1,"SecondHit":true,
         "Areas":[{"Radius":120.0,"MaxTargets":20,"Atk":0.2}]}]}]"#;
    let crowd = [(60, 0), (60, 40), (60, -40)];
    assert_eq!(
        hits(0, (20.0, &crowd), skill, &[(0, 31_130)], 700).await,
        [4, 4, 4]
    );
}

#[tokio::test]
async fn a_hit_does_not_wait_for_the_database() {
    let skill = r#"[{"TemplateId":10101,"SkillId":31130,"AttackRange":100.0,
        "StageDurationsMs":[600],"TotalAtk":10.0,"Impacts":[
        {"DelayMs":100,"Power":10.0,"TargetingId":1,
         "Areas":[{"Radius":120.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    let temp = tempfile::tempdir().unwrap();
    let db = test_store(&temp.path().join("test.db"));
    std::fs::write(
        temp.path().join("npcs.tsv"),
        "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
         38\t34\t300930\t70\t900000000\t1.0\t0\tTarget\n",
    )
    .unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         5\t38\t34\t16320.0\t1253.0\t-4410.0\n",
    )
    .unwrap();
    std::fs::write(temp.path().join("player_skills.json"), skill).unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db.clone(), catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive::<S_SPAWN_NPC>().await;
    // What the entry still writes is done.
    tokio::time::sleep(Duration::from_millis(500)).await;
    // Somebody else's work keeps the database busy until the hit has arrived.
    let (release, released) = std::sync::mpsc::channel::<()>();
    let (hold, held) = std::sync::mpsc::channel();
    let busy = std::thread::spawn(move || {
        let _store = db.lock();
        hold.send(()).unwrap();
        released
            .recv_timeout(Duration::from_secs(5))
            .expect("the hit waited for the database");
    });
    held.recv().unwrap();
    client.send(cast(31_130)).await;
    let frames = until::<S_EACH_SKILL_RESULT>(&mut client).await;
    assert!(decoded::<S_EACH_SKILL_RESULT>(&frames)[0].Value > 0);
    release.send(()).ok();
    busy.join().unwrap();
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_cut_does_not_stop_a_second_hit_that_comes_later() {
    // One-Inch Punch: the other 80% come half a second after the strike.
    let punch = r#"[
        {"TemplateId":10111,"SkillId":240101,"AttackRange":100.0,"StageDurationsMs":[2000],
         "RearCancelMs":200,"TotalAtk":10.0,"Impacts":[
         {"DelayMs":200,"Power":2.0,"TargetingId":1,"Areas":[{"Radius":120.0,"MaxTargets":1,"Atk":0.2}]},
         {"DelayMs":0,"Power":8.0,"TargetingId":1,"TargetingIndex":1,"SecondHit":true,
          "Areas":[{"Radius":120.0,"MaxTargets":30,"Atk":0.8}]}]},
        {"TemplateId":10111,"SkillId":10100,"AttackRange":10.0,"StageDurationsMs":[300],
         "SparesEnemies":true}]"#;
    let mob = [(70, 0)];
    let cut_after = |ms| [(0, 240_101), (ms, 10_100)];
    assert_eq!(
        hits(10, (20.0, &mob), punch, &cut_after(400), 800).await,
        [2]
    );
}

#[tokio::test]
async fn a_late_shell_leaves_from_where_its_caster_is_by_then() {
    // The caster is thrown 300 units back before the shell leaves; it flies 200.
    let shell = |back: f32| {
        format!(
            r#"[
        {{"TemplateId":10106,"SkillId":31130,"StageDurationsMs":[800],"AttackRange":10.0,
         "StageAnimSeqs":[[{{"DurationMs":300,"XyRate":1.0,"ZRate":1.0,"Distance":{back:.1},
                            "MoveDir":-32768}}]],
         "Launches":[{{"SkillId":31140,"DelayMs":500,"Speed":1000.0,"Range":200.0,"Radius":10.0}}]}},
        {{"TemplateId":10106,"SkillId":31140,"LifeMs":2000,"TotalAtk":10.0,"Collides":true,
         "Impacts":[{{"DelayMs":0,"TargetingId":-1,"Power":10.0,
                     "Areas":[{{"Radius":0.0,"Angle":0.0,"MaxTargets":1,"Atk":1.0}}]}}]}}]"#
        )
    };
    let mob = [(150, 0)];
    let request = [(0, 31_130)];
    assert_eq!(
        hits(5, (20.0, &mob), &shell(0.0), &request, 1_100).await,
        [1]
    );
    assert_eq!(
        hits(5, (20.0, &mob), &shell(300.0), &request, 1_100).await,
        [0]
    );
}

#[tokio::test]
async fn a_shell_flies_no_farther_than_it_lives() {
    // The projectile of a Ninja skill: 2,000 units at 1,500 a second within 625 ms.
    let shell = r#"[
        {"TemplateId":10106,"SkillId":31130,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":31140,"Speed":1000.0,"Range":2000.0,"Radius":10.0,"Height":30.0}]},
        {"TemplateId":10106,"SkillId":31140,"LifeMs":300,"TotalAtk":10.0,"Collides":true,
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":10.0,
                     "Areas":[{"Radius":0.0,"Angle":0.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    let at = [(200, 0), (450, 0)];
    let request = [(0, 31_130)];
    assert_eq!(hits(5, (20.0, &at), shell, &request, 1_200).await, [1, 0]);
}
