// SPDX-License-Identifier: AGPL-3.0-only
//! Projectiles of monster skills and areas that strike again and again.

use super::*;

/// Where the character enters the world, and how high.
const AT: [f32; 3] = [16_260.0, 1_253.0, -4_410.0];
/// The packed skill IDs of the wolf: `skill` of template 502 in the hunting zone 9.
const fn of_wolf(skill: u64) -> u64 {
    (1 << 32) | (1 << 28) | (9 << 16) | skill
}

/// A world for this many clients with a wolf 400 units from where they enter. Its only skill 1101
/// has these fields and launches these `projectiles`; it attacks again after `pause_ms`.
async fn world_of_a_wolf(
    skill: &str,
    projectiles: &str,
    pause_ms: u32,
    clients: usize,
) -> (
    tempfile::TempDir,
    std::net::SocketAddr,
    tokio::task::JoinHandle<()>,
) {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| put(&temp, name, text);
    let db = test_store(&temp.path().join("test.db"));
    write(
        "gameplay.json",
        &format!(
            r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":502}},"Name":"Wolf","Level":5,
                "MaxHp":5000,"Behavior":{{"Aggressive":true,"AggroRadius":600.0,
                "AttackRange":600.0,"AttackDamage":0,"AttackCooldownMs":{pause_ms}}},
                "Spawns":[{{"ZoneId":5,"X":16660.0,"Y":1253.0,"Z":-4410.0}}]}}]}}"#
        ),
    );
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":9,"TemplateId":502,"Skills":[{{"SkillId":1101,"DurationMs":700,
                "AttackRange":600.0,{skill}}}],"Projectiles":[{projectiles}]}}]"#
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, clients).await;
    (temp, address, server)
}

/// Alice alone before that wolf, which attacks every ten seconds.
async fn before_a_wolf(
    skill: &str,
    projectiles: &str,
) -> (tempfile::TempDir, TestClient, tokio::task::JoinHandle<()>) {
    let (temp, address, server) = world_of_a_wolf(skill, projectiles, 10_000, 1).await;
    let client = TestClient::connect(address, "first", 1).await;
    (temp, client, server)
}

/// The next hit on Alice, whose value is checked, with the skill that struck.
async fn struck(client: &mut TestClient, value: i64) -> u64 {
    loop {
        let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
        if hit.Target == player_game_id(1) {
            assert_eq!(hit.Value, value);
            return hit.SkillId;
        }
    }
}

/// Reads until the projectile `id` ends; returns how often Alice was struck meanwhile, whether it
/// ended with a hit, and where it turned to.
async fn until_its_end(client: &mut TestClient, id: u64) -> (usize, bool, Vec<[f32; 3]>) {
    let (mut hits, mut turns) = (0, Vec::new());
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                hits += usize::from(hit.Target == player_game_id(1));
            }
            opcode::S_CHANGE_DESTPOS_PROJECTILE => {
                let turn = S_CHANGE_DESTPOS_PROJECTILE::decode(&packet).unwrap();
                assert_eq!(turn.Id, id);
                turns.push([turn.X, turn.Y, turn.Z]);
            }
            opcode::S_DESPAWN_PROJECTILE => {
                let end = S_DESPAWN_PROJECTILE::decode(&packet).unwrap();
                assert_eq!(end.Id, id);
                return (hits, end.Hit, turns);
            }
            _ => {}
        }
    }
}

/// Alice runs to `x`, `y`.
async fn run_to(client: &mut TestClient, [x, y]: [f32; 2]) {
    client
        .send(C_PLAYER_LOCATION {
            X: x,
            Y: y,
            Z: AT[2],
            DestX: x,
            DestY: y,
            DestZ: AT[2],
            MoveType: 7,
            ..Default::default()
        })
        .await;
}

const BOLT: &str = r#"{"Skill":{"SkillId":1102,"Impacts":[{"DelayMs":0,"IntervalMs":100,
    "UntilMs":100,"TargetingId":1,"Areas":[{"Radius":40.0,"Angle":360.0,
    "HpChange":{"Points":-7.0}}]}]},"Vanishes":true}"#;

#[tokio::test]
async fn a_straight_projectile_flies_to_where_its_target_stood() {
    let launch = r#""Launches":[{"SkillId":1102,"DelayMs":200,"Speed":500.0,"Range":900.0}]"#;
    let (_temp, mut client, server) = before_a_wolf(launch, BOLT).await;
    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!(stage.SkillId, of_wolf(1101));
    let shot = client.receive_next::<S_SPAWN_PROJECTILE>().await;
    assert_eq!((shot.Owner, shot.SkillId), (stage.GameId, of_wolf(1102)));
    assert_eq!((shot.HuntingZone, shot.TemplateId), (9, 502));
    assert!(shot.Moving && shot.Speed == 500.0 && shot.FlyingDistance == 900.0);
    assert!(shot.X > AT[0] + 300.0 && shot.DestX < AT[0]);
    let (hits, by_hit, turns) = until_its_end(&mut client, shot.Id).await;
    assert_eq!((hits, by_hit, turns.len()), (1, true, 0));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_player_leaves_the_line_of_a_straight_projectile_but_not_of_a_homing_one() {
    for (homing, struck) in [("", 0), (r#","Homing":true"#, 1)] {
        let launch =
            format!(r#""Launches":[{{"SkillId":1102,"Speed":250.0,"Range":2000.0{homing}}}]"#);
        let (_temp, mut client, server) = before_a_wolf(&launch, BOLT).await;
        let shot = client.receive_next::<S_SPAWN_PROJECTILE>().await;
        for step in 1..=4 {
            run_to(&mut client, [AT[0], AT[1] + 40.0 * step as f32]).await;
        }
        let (hits, by_hit, turns) = until_its_end(&mut client, shot.Id).await;
        assert_eq!((hits, by_hit), (struck, struck > 0), "{homing}");
        let last = turns.last().map(|turn| [turn[0], turn[1]]);
        let expected = (struck > 0).then_some([AT[0], AT[1] + 160.0]);
        assert_eq!(last, expected, "{homing}");
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_cloud_under_the_target_strikes_until_it_is_gone() {
    let launch = r#""Launches":[{"SkillId":1102,"DelayMs":100,"Homing":true}]"#;
    let cloud = r#"{"Skill":{"SkillId":1102,"Impacts":[{"DelayMs":200,"IntervalMs":300,
        "UntilMs":300,"TargetingId":-1,"Areas":[{"Radius":60.0,"Angle":360.0,
        "HpChange":{"Points":-7.0}}]}]},"LifeMs":1000}"#;
    let (_temp, mut client, server) = before_a_wolf(launch, cloud).await;
    let shot = client.receive_next::<S_SPAWN_PROJECTILE>().await;
    assert!(!shot.Moving);
    assert_eq!([shot.X, shot.Y], [AT[0], AT[1]]);
    // At 200, 500 and 800 ms.
    let (hits, by_hit, _) = until_its_end(&mut client, shot.Id).await;
    assert_eq!((hits, by_hit), (3, false));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn an_area_with_an_interval_strikes_again_and_a_shared_id_only_once() {
    for (id, again) in [(-1, true), (3, false)] {
        let breath = format!(
            r#""Impacts":[{{"DelayMs":100,"IntervalMs":200,"UntilMs":700,"TargetingId":{id},
                "Areas":[{{"Radius":500.0,"Angle":360.0,"HpChange":{{"Points":-7.0}}}}]}}]"#
        );
        let (_temp, mut client, server) = before_a_wolf(&breath, "").await;
        assert_eq!(struck(&mut client, 7).await, of_wolf(1101));
        let mut more = 0;
        loop {
            let packet = client.read().await;
            match field_u16(&packet, 2).unwrap() {
                opcode::S_EACH_SKILL_RESULT => more += 1,
                opcode::S_ACTION_END => break,
                _ => {}
            }
        }
        // At 300, 500 and 700 ms.
        assert_eq!(more, if again { 3 } else { 0 });
        drop(client);
        server.await.unwrap();
    }
}

/// Alice's client has loaded the map she is sent to.
async fn load(client: &mut TestClient) {
    client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    client.receive_next::<S_SPAWN_ME>().await;
}

async fn say(client: &mut TestClient, message: &str) {
    let chat = C_CHAT {
        Channel: 0,
        Message: message.into(),
    };
    client.send(chat).await;
}

#[tokio::test]
async fn who_dies_and_comes_back_sees_the_cloud_again() {
    let launch = r#""Launches":[{"SkillId":1102,"Homing":true}]"#;
    let cloud = r#"{"Skill":{"SkillId":1102,"Impacts":[{"DelayMs":100,"TargetingId":-1,
        "Areas":[{"Radius":60.0,"Angle":360.0,"HpChange":{"Points":-7.0}}]}]},"LifeMs":60000}"#;
    let (_temp, address, server) = world_of_a_wolf(launch, cloud, 60_000, 2).await;
    // Boris keeps the wolf busy meanwhile.
    let mut boris = TestClient::connect(address, "second", 2).await;
    let shot = boris.receive_next::<S_SPAWN_PROJECTILE>().await;
    let is_it = |seen: S_SPAWN_PROJECTILE| {
        assert_eq!((seen.Id, seen.X, seen.Y), (shot.Id, shot.X, shot.Y));
    };
    let mut alice = TestClient::connect(address, "first", 1).await;
    is_it(alice.receive_next().await);
    say(&mut alice, "/@killme").await;
    alice.receive_next::<S_SHOW_DEAD_UI>().await;
    alice.send(C_REVIVE_NOW::default()).await;
    load(&mut alice).await;
    let back = format!("/@teleport 5 {} {} {}", AT[0], AT[1], AT[2]);
    say(&mut alice, &back).await;
    load(&mut alice).await;
    is_it(alice.receive_next().await);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_shot_strikes_its_target_alone_wherever_it_went() {
    let shot = r#""ArrowMs":300,"Impacts":[{"DelayMs":1200,"TargetingId":1,"Areas":[
        {"Radius":50.0,"Angle":0.0,"MaxTargets":5,"HpChange":{"Points":-7.0}}]}]"#;
    let (_temp, address, server) = world_of_a_wolf(shot, "", 1_500, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    for y in [AT[1] - 250.0, AT[1] + 250.0] {
        let stage = alice.receive_next::<S_ACTION_STAGE>().await;
        let arrow = alice.receive_next::<S_INSTANCE_ARROW>().await;
        assert_eq!((arrow.Source, arrow.TemplateId), (stage.GameId, 502));
        let cast = (of_wolf(1101), stage.ActionId);
        assert_eq!((arrow.SkillId, arrow.ActionId), cast);
        assert_eq!((arrow.Targets.len(), arrow.Ends.len()), (1, 1));
        assert_eq!((arrow.Targets[0].Index, arrow.Ends[0].X), (0, AT[0]));
        // Whoever is aimed at runs out of the area; the other one stays.
        let target = arrow.Targets[0].Target;
        let runner = match target == player_game_id(1) {
            true => &mut alice,
            false => &mut boris,
        };
        run_to(runner, [AT[0], y]).await;
        let hit = alice.receive_next::<S_EACH_SKILL_RESULT>().await;
        assert_eq!((hit.Target, hit.Value), (target, 7));
        let end = alice.receive_next::<S_ACTION_END>().await;
        assert_eq!((end.GameId, end.ActionId), (stage.GameId, stage.ActionId));
    }
    drop((alice, boris));
    server.await.unwrap();
}

/// The Red Crabber (2000:1000) has no skills of its own in the client data; it uses those of
/// 2000:104, which nobody places. The client looks actions up by the template they name.
#[tokio::test]
async fn a_monster_strikes_with_the_skills_it_borrows() {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| put(&temp, name, text);
    let db = test_store(&temp.path().join("test.db"));
    write(
        "gameplay.json",
        r#"{"Npcs":[{"Npc":{"HuntingZoneId":2000,"TemplateId":1000},"Name":"Red Crabber",
            "Level":5,"MaxHp":1,"Behavior":{"Aggressive":true,"AggroRadius":600.0,
            "AttackRange":600.0,"AttackDamage":0,"AttackCooldownMs":2500},
            "Spawns":[{"ZoneId":5,"X":16330.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
    );
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":150,"AttackAngle":90}]"#,
    );
    let launch = r#""Launches":[{"SkillId":1102,"DelayMs":200,"Speed":500.0,"Range":900.0}]"#;
    write(
        "npc_skills.json",
        &format!(
            r#"[{{"HuntingZoneId":2000,"TemplateId":104,"Skills":[{{"SkillId":1101,
                "DurationMs":2000,"AttackRange":600.0,{launch}}}],"Projectiles":[{BOLT}]}}]"#
        ),
    );
    let mut catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    catalog
        .load_gameplay_rules(&temp.path().join("gameplay.json"))
        .unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;

    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    let of_lender = |skill: u64| (1 << 32) | (1 << 28) | (2000 << 16) | skill;
    assert_eq!((stage.TemplateId, stage.SkillId), (104, of_lender(1101)));
    let shot = client.receive_next::<S_SPAWN_PROJECTILE>().await;
    assert_eq!((shot.TemplateId, shot.SkillId), (104, of_lender(1102)));
    let hit = client.receive_next::<S_EACH_SKILL_RESULT>().await;
    assert_eq!(
        (hit.Source, hit.TemplateId, hit.Value),
        (stage.GameId, 104, 7)
    );
    let end = client.receive_next::<S_ACTION_END>().await;
    assert_eq!((end.GameId, end.TemplateId), (stage.GameId, 104));

    // Alice kills it in the middle of its next cast.
    let stage = client.receive_next::<S_ACTION_STAGE>().await;
    assert_eq!((stage.GameId, stage.TemplateId), (end.GameId, 104));
    client
        .send(C_START_SKILL {
            SkillId: (1u64 << 28) | 10100,
            X: AT[0],
            Y: AT[1],
            Z: AT[2],
            ..Default::default()
        })
        .await;
    let cut = loop {
        let end = client.receive_next::<S_ACTION_END>().await;
        if end.GameId == stage.GameId {
            break end;
        }
    };
    assert_eq!((cut.Type, cut.ActionId), (23, stage.ActionId));
    assert_eq!((cut.TemplateId, cut.SkillId), (104, of_lender(1101)));
    drop(client);
    server.await.unwrap();
}
