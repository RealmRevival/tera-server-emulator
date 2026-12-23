// SPDX-License-Identifier: AGPL-3.0-only
//! How abnormalities on a player begin, stack, replace each other and end.

use super::*;

/// One abnormality frame about the player.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Begin(u32, i32),
    Refresh(u32, i32),
    End(u32),
}
use Change::{Begin, End, Refresh};

/// The next `count` abnormality frames, skipping everything else.
async fn changes(client: &mut TestClient, count: usize) -> Vec<Change> {
    let mut seen = Vec::new();
    while seen.len() < count {
        let frame = client.read().await;
        seen.extend(match field_u16(&frame, 2).unwrap() {
            opcode::S_ABNORMALITY_BEGIN => {
                let begin = S_ABNORMALITY_BEGIN::decode(&frame).unwrap();
                Some(Begin(begin.Id, begin.Stacks))
            }
            opcode::S_ABNORMALITY_REFRESH => {
                let refresh = S_ABNORMALITY_REFRESH::decode(&frame).unwrap();
                Some(Refresh(refresh.Id, refresh.Stacks))
            }
            opcode::S_ABNORMALITY_END => Some(End(S_ABNORMALITY_END::decode(&frame).unwrap().Id)),
            _ => None,
        });
    }
    seen
}

async fn console(client: &mut TestClient, line: &str) {
    client
        .send(C_CHAT {
            Channel: 0,
            Message: line.into(),
        })
        .await;
}

/// Applies `id` for `ms` through the console.
async fn apply(client: &mut TestClient, id: u32, ms: u32) {
    console(client, &format!("/@abnormality {id} {ms}")).await;
}

/// Waits until the logout of a dropped client has saved `count` abnormalities.
async fn saved(temp: &tempfile::TempDir, count: i32) {
    let store = rusqlite::Connection::open(temp.path().join("test.db")).unwrap();
    let rows = || {
        store.query_row("SELECT COUNT(*) FROM character_abnormalities", [], |row| {
            row.get::<_, i32>(0)
        })
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    // The server may hold the database at that moment.
    while rows().ok() != Some(count) {
        assert!(tokio::time::Instant::now() < deadline, "nothing was saved");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A world with these abnormalities (JSON) for `connections` logins of one character.
async fn world(
    temp: &tempfile::TempDir,
    abnormalities: &str,
    connections: usize,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    std::fs::write(temp.path().join("abnormalities.json"), abnormalities).unwrap();
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let db = test_store(&temp.path().join("test.db"));
    host_test_world(db, Arc::new(catalog), None, connections).await
}

#[tokio::test]
async fn companions_come_with_their_owner_and_leave_with_it_or_on_their_own() {
    let temp = tempfile::tempdir().unwrap();
    // Zenobia's Vortex brings a shorter immunity. A stance brings its bonus, and the next
    // stance, of the same kind and a higher level, replaces both; a weaker one is refused.
    let (address, server) = world(
        &temp,
        r#"[{"Id":801900,"DurationMs":700,"Companions":[{"AbnormalityId":801901}]},
            {"Id":801901,"DurationMs":300},
            {"Id":100100,"DurationMs":60000,"Kind":9,"Level":81,
             "Companions":[{"AbnormalityId":100150,"EndsWithOwner":true}]},
            {"Id":100150,"DurationMs":60000,"Kind":22501},
            {"Id":100201,"DurationMs":60000,"Kind":9,"Level":84}]"#,
        1,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    apply(&mut client, 801900, 700).await;
    assert_eq!(
        changes(&mut client, 4).await,
        [Begin(801900, 1), Begin(801901, 1), End(801901), End(801900)]
    );
    apply(&mut client, 100100, 60000).await;
    apply(&mut client, 100201, 60000).await;
    apply(&mut client, 100100, 60000).await;
    apply(&mut client, 801901, 300).await;
    assert_eq!(
        changes(&mut client, 6).await,
        [
            Begin(100100, 1),
            Begin(100150, 1),
            End(100150),
            End(100100),
            Begin(100201, 1),
            Begin(801901, 1),
        ]
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_visible_counter_triggers_at_its_threshold() {
    let temp = tempfile::tempdir().unwrap();
    // 4873 loses its stacks one by one, so all but one go; 101700 has no such rule and ends
    // whole; 101300 keeps its stacks.
    let (address, server) = world(
        &temp,
        r#"[{"Id":4873,"DurationMs":60000,
             "StackTriggers":[{"AbnormalityId":7,"Threshold":3,"Method":1}]},
            {"Id":101700,"DurationMs":60000,
             "StackTriggers":[{"AbnormalityId":8,"Threshold":2,"Method":1}]},
            {"Id":101300,"DurationMs":60000,
             "StackTriggers":[{"AbnormalityId":9,"Threshold":2}]},
            {"Id":7,"DurationMs":60000},{"Id":8,"DurationMs":60000},{"Id":9,"DurationMs":60000}]"#,
        1,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    for _ in 0..4 {
        apply(&mut client, 4873, 60000).await;
    }
    assert_eq!(
        changes(&mut client, 5).await,
        [
            Begin(4873, 1),
            Refresh(4873, 2),
            Begin(7, 1),
            Refresh(4873, 1),
            Refresh(4873, 2),
        ]
    );
    for _ in 0..3 {
        apply(&mut client, 101700, 60000).await;
    }
    assert_eq!(
        changes(&mut client, 4).await,
        [Begin(101700, 1), Begin(8, 1), End(101700), Begin(101700, 1)]
    );
    for _ in 0..3 {
        apply(&mut client, 101300, 60000).await;
    }
    assert_eq!(
        changes(&mut client, 4).await,
        [
            Begin(101300, 1),
            Begin(9, 1),
            Refresh(101300, 2),
            Refresh(101300, 3),
        ]
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn leaving_a_zone_cancels_what_it_should_and_shows_the_rest_again() {
    let temp = tempfile::tempdir().unwrap();
    // Ragnarok ends with a teleport and leaves its follow-up however it ends.
    let (address, server) = world(
        &temp,
        r#"[{"Id":10155130,"DurationMs":25000,
             "FollowUps":[{"AbnormalityId":10155131,"After":"AnyEnd"},{"AbnormalityId":5}]},
            {"Id":10155131,"DurationMs":60000},{"Id":5,"DurationMs":60000},
            {"Id":6,"DurationMs":2147483647,"Infinite":true}]"#,
        1,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    apply(&mut client, 10155130, 25000).await;
    apply(&mut client, 6, 3_600_000).await;
    assert_eq!(
        changes(&mut client, 2).await,
        [Begin(10155130, 1), Begin(6, 1)]
    );
    console(&mut client, "/@teleport 9017 0 0 0").await;
    assert_eq!(
        changes(&mut client, 2).await,
        [End(10155130), Begin(10155131, 1)]
    );
    client.receive_next::<S_LOAD_TOPO>().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    let first = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
    let second = client.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((first.Id, second.Id), (6, 10155131));
    assert!((55_000..60_000).contains(&second.Duration), "{second:?}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn timed_abnormalities_survive_a_logout_with_their_stacks() {
    let temp = tempfile::tempdir().unwrap();
    // 902 ends with a teleport or logout, 70291 with the next login, and the unlimited one is
    // not kept.
    let (address, server) = world(
        &temp,
        r#"[{"Id":46750,"DurationMs":27000},{"Id":902,"DurationMs":60000},
            {"Id":70291,"DurationMs":60000},
            {"Id":6,"DurationMs":2147483647,"Infinite":true,"KeptOnDeath":true}]"#,
        2,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    for (id, ms) in [
        (46750, 27000),
        (46750, 27000),
        (902, 60000),
        (70291, 60000),
        (6, 3_600_000),
    ] {
        apply(&mut client, id, ms).await;
    }
    assert_eq!(changes(&mut client, 5).await.last(), Some(&Begin(6, 1)));
    drop(client);
    saved(&temp, 2).await;
    let client = TestClient::connect(address, "first", 1).await;
    let kept: Vec<_> = client
        .abnormalities
        .iter()
        .map(|begin| (begin.Id, begin.Stacks))
        .collect();
    assert_eq!(kept, [(46750, 2)]);
    assert!((20_000..27_000).contains(&client.abnormalities[0].Duration));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn periodic_damage_drains_the_shield_first_and_can_kill() {
    let temp = tempfile::tempdir().unwrap();
    // The poison ticks every second although no interval is authored. The first tick empties
    // the shield of 2060, which ends at once; the second kills. Death takes everything but
    // what is kept.
    let (address, server) = world(
        &temp,
        r#"[{"Id":2060,"DurationMs":60000,"Shield":10},
            {"Id":45000027,"DurationMs":10000,
             "Ticks":[{"Resource":"Hp","IntervalMs":0,"Value":-0.6,"Percent":true}]},
            {"Id":3,"DurationMs":60000},{"Id":4,"DurationMs":60000,"KeptOnDeath":true}]"#,
        1,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    for id in [2060, 3, 4, 45000027] {
        apply(&mut client, id, 10000).await;
    }
    changes(&mut client, 4).await;
    assert_eq!(
        client
            .receive_next::<S_ABNORMALITY_DAMAGE_ABSORB>()
            .await
            .Damage,
        10
    );
    let hurt = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
    let share = (hurt.MaxHp as f64 * 0.6).round() as i64;
    assert_eq!(hurt.Diff, 10 - share);
    assert_eq!(changes(&mut client, 1).await, [End(2060)]);
    let killed = client.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert_eq!(killed.CurHp, 0);
    assert_eq!(changes(&mut client, 2).await, [End(3), End(45000027)]);
    assert!(!client.receive_next::<S_CREATURE_LIFE>().await.Alive);
    client.expect(opcode::S_SHOW_DEAD_UI).await;
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn skills_end_the_abnormalities_that_wait_for_them() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(
        temp.path().join("player_skills.json"),
        r#"[{"TemplateId":10101,"SkillId":10100,"IsNonDamaging":true,"StageDurationsMs":[150],
             "Categories":[3003]},
            {"TemplateId":10101,"SkillId":10200,"IsNonDamaging":true,"StageDurationsMs":[150],
             "Categories":[13]}]"#,
    )
    .unwrap();
    // A Glyph of Keenness lasts until a skill of category 3003 ends, Evasive Smash until one of
    // category 13 starts.
    let (address, server) = world(
        &temp,
        r#"[{"Id":23160,"DurationMs":2147483647,"Infinite":true},{"Id":400900,"DurationMs":60000}]"#,
        1,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    apply(&mut client, 23160, 60000).await;
    apply(&mut client, 400900, 60000).await;
    changes(&mut client, 2).await;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(10200)).await;
    assert_eq!(changes(&mut client, 1).await, [End(400900)]);
    client.receive_next::<S_ACTION_END>().await;
    client.send(cast(10100)).await;
    client.receive_next::<S_ACTION_END>().await;
    assert_eq!(changes(&mut client, 1).await, [End(23160)]);
    drop(client);
    server.await.unwrap();
}

/// Applies `id` and travels to `zone` right after it with a client that needs `loading` for
/// the zone, and expects no frame meanwhile. Returns what came before the journey.
async fn travel_slowly(
    client: &mut TestClient,
    id: u32,
    zone: i32,
    loading: Duration,
) -> Vec<Vec<u8>> {
    apply(client, id, 60000).await;
    console(client, &format!("/@teleport {zone} 0 0 0")).await;
    let mut before = Vec::new();
    loop {
        let packet = client.read().await;
        if field_u16(&packet, 2).unwrap() == opcode::S_LOAD_TOPO {
            break;
        }
        before.push(packet);
    }
    let begins = |packet: &Vec<u8>| {
        field_u16(packet, 2).unwrap() == opcode::S_ABNORMALITY_BEGIN
            && S_ABNORMALITY_BEGIN::decode(packet).unwrap().Id == id
    };
    assert!(before.iter().any(begins));
    client.expect(opcode::S_CHAT).await;
    let early = tokio::time::timeout(loading, client.read()).await;
    assert!(early.is_err(), "a frame came while the zone was loading");
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    before
}

/// The next tick of a lethal poison kills the player, who can then revive at the revive point.
async fn dies_and_revives(client: &mut TestClient) {
    assert!(!client.receive_next::<S_CREATURE_LIFE>().await.Alive);
    client.receive_next::<S_SHOW_DEAD_UI>().await;
    client.send(C_REVIVE_NOW::default()).await;
    assert!(client.receive_next::<S_CREATURE_LIFE>().await.Alive);
    client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
}

#[tokio::test]
async fn a_lethal_poison_waits_until_the_zone_is_loaded() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = world(
        &temp,
        r#"[{"Id":45000027,"DurationMs":60000,
             "Ticks":[{"Resource":"Hp","IntervalMs":2500,"Value":-1.0,"Percent":true}]}]"#,
        2,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    travel_slowly(&mut client, 45000027, 9017, Duration::from_millis(3000)).await;
    assert_eq!(changes(&mut client, 1).await, [Begin(45000027, 1)]);
    dies_and_revives(&mut client).await;

    // The same while the first zone after a login is loading.
    apply(&mut client, 45000027, 60000).await;
    changes(&mut client, 1).await;
    drop(client);
    saved(&temp, 1).await;
    let mut client =
        TestClient::connect_slowly(address, "first", 1, Duration::from_millis(3000)).await;
    assert_eq!(client.abnormalities.len(), 1);
    assert!(client.stats.Hp > 0);
    // The rows of the last logout are used up.
    let rows: i32 = rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .query_row("SELECT COUNT(*) FROM character_abnormalities", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 0);
    dies_and_revives(&mut client).await;
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn loading_a_zone_keeps_mp_above_the_class_maximum() {
    let temp = tempfile::tempdir().unwrap();
    let (address, server) = world(
        &temp,
        r#"[{"Id":5,"DurationMs":60000,"StatEffects":[{"Type":2,"Method":3,"Value":2.0}]},
            {"Id":6,"DurationMs":1000,
             "Ticks":[{"Resource":"Mp","IntervalMs":1000,"Value":1.0,"Percent":true}]},
            {"Id":7,"DurationMs":60000,
             "Ticks":[{"Resource":"Mp","IntervalMs":1000,"Value":-1.0,"Percent":false}]}]"#,
        1,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let class_mp = client.stats.MaxMp;
    // One raises the maximum, one fills the pool, and one drains it while the zone loads.
    apply(&mut client, 5, 60000).await;
    apply(&mut client, 6, 1000).await;
    let full = client.receive_next::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!(full.Current, full.Max);
    assert!(full.Max > class_mp);
    let before = travel_slowly(&mut client, 7, 9017, Duration::from_millis(1300)).await;
    // On a slow machine the drain takes a point or two before the journey, and says so.
    let left = before
        .iter()
        .filter(|packet| field_u16(packet, 2).unwrap() == opcode::S_PLAYER_CHANGE_MP)
        .map(|packet| S_PLAYER_CHANGE_MP::decode(packet).unwrap().Current)
        .next_back()
        .unwrap_or(full.Max);
    assert!(left > class_mp);
    let entered = client.receive_next::<S_PLAYER_CHANGE_MP>().await;
    assert_eq!((entered.Current, entered.Max), (left, full.Max));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_hit_the_npc_shield_absorbs_still_lands() {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write(
        "player_skills.json",
        r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":150,"AttackAngle":90,
             "TargetAbnormalities":[{"DelayMs":0,"AbnormalityId":2060}]},
            {"TemplateId":10101,"SkillId":10200,"AttackRange":150,"AttackAngle":90,
             "TargetAbnormalities":[{"DelayMs":0,"AbnormalityId":62000}],
             "SelfAbnormalities":[{"DelayMs":0,"AbnormalityId":5,"OnHit":true}]}]"#,
    );
    write(
        "npcs.tsv",
        concat!(
            "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
            "\n"
        ),
    );
    write("spawns.tsv", "header\n5\t9\t92\t16300\t1253\t-4410\n");
    let (address, server) = world(
        &temp,
        r#"[{"Id":2060,"DurationMs":60000,"IsBuff":true,"Shield":100000000},
            {"Id":62000,"DurationMs":60000},{"Id":5,"DurationMs":60000,"IsBuff":true}]"#,
        1,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;
    let cast = |id| C_START_SKILL {
        SkillId: (1u64 << 28) | id,
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(cast(10100)).await;
    assert!(client.receive_next::<S_EACH_SKILL_RESULT>().await.Value > 0);
    assert_eq!(changes(&mut client, 1).await, [Begin(2060, 1)]);
    client.send(cast(10200)).await;
    assert_eq!(client.receive_next::<S_EACH_SKILL_RESULT>().await.Value, 0);
    assert_eq!(
        changes(&mut client, 2).await,
        [Begin(62000, 1), Begin(5, 1)]
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn what_a_login_ends_outlasts_a_revival() {
    let temp = tempfile::tempdir().unwrap();
    // Eternal Power outlasts death and ends at the next login.
    let (address, server) = world(
        &temp,
        r#"[{"Id":13120,"DurationMs":60000,"KeptOnDeath":true}]"#,
        2,
    )
    .await;
    let mut client = TestClient::connect(address, "first", 1).await;
    apply(&mut client, 13120, 60000).await;
    assert_eq!(changes(&mut client, 1).await, [Begin(13120, 1)]);
    console(&mut client, "/@killme").await;
    dies_and_revives(&mut client).await;
    assert_eq!(changes(&mut client, 1).await, [Begin(13120, 1)]);
    drop(client);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let client = TestClient::connect(address, "first", 1).await;
    assert!(client.abnormalities.is_empty());
    drop(client);
    server.await.unwrap();
}
