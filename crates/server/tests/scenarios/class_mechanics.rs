// SPDX-License-Identifier: AGPL-3.0-only
//! What the classes build up and spend.

use super::*;

const VALKYRIE: i32 = 12;

fn action(id: u32) -> u64 {
    (1u64 << 28) | u64::from(id)
}

/// A character of `class` before a monster that hardly feels its hits.
async fn before_a_target(
    class: i32,
    files: &[(&str, String)],
) -> (
    tempfile::TempDir,
    TestClient,
    u64,
    tokio::task::JoinHandle<()>,
) {
    let (temp, _, address, server) = world_with_a_target(class, files, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let target = client.receive_next::<S_SPAWN_NPC>().await.GameId;
    (temp, client, target, server)
}

/// The world of [`before_a_target`] for so many connections.
async fn world_with_a_target(
    class: i32,
    files: &[(&str, String)],
    connections: usize,
) -> (
    tempfile::TempDir,
    Database,
    std::net::SocketAddr,
    tokio::task::JoinHandle<()>,
) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db: Database = Arc::new(Mutex::new(Store::open(&path).unwrap()));
    let new = C_CREATE_USER {
        Name: "Alice".into(),
        Class: class,
        ..Default::default()
    };
    db.lock().create("first", &new).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("UPDATE characters SET zone_id=5,x=16260,y=1253,z=-4410,heading=0,level=65,hp=1000000,mp=100000")
        .unwrap();
    let npcs = concat!(
        "header\n9\t92\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t100\t1\t0\t0\t0\t",
        r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
        "\n"
    );
    std::fs::write(temp.path().join("npcs.tsv"), npcs).unwrap();
    std::fs::write(
        temp.path().join("spawns.tsv"),
        "header\n5\t9\t92\t16340\t1253\t-4410\n",
    )
    .unwrap();
    for (name, text) in files {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, connections).await;
    (temp, db, address, server)
}

fn learned(class: i32, skills: &[u32]) -> (&'static str, String) {
    let rows: Vec<_> = skills
        .iter()
        .map(|id| {
            format!(r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1}}"#)
        })
        .collect();
    (
        "class_skills.json",
        format!(r#"{{"{class}":[{}]}}"#, rows.join(",")),
    )
}

#[derive(Default)]
struct Seen {
    /// Skill and damage of each hit; a critical one counts as an ordinary one.
    hits: Vec<(u64, f64)>,
    marks: Vec<(u32, u32, u32)>,
    begun: Vec<u32>,
    ended: Vec<u32>,
    renewed: Vec<u32>,
    /// Whom each of `marks` was about.
    marked: Vec<u64>,
}

/// Casts `skill` and reports what happens until `wait_ms` after its end.
async fn cast(client: &mut TestClient, skill: u32, wait_ms: u64) -> Seen {
    client
        .send(C_START_SKILL {
            SkillId: action(skill),
            X: 16260.0,
            Y: 1253.0,
            Z: -4410.0,
            ..Default::default()
        })
        .await;
    let mut seen = Seen::default();
    let mut ended = false;
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_EACH_SKILL_RESULT => {
                let hit = S_EACH_SKILL_RESULT::decode(&packet).unwrap();
                let critical = if hit.Crit { 2.0 } else { 1.0 };
                seen.hits.push((hit.SkillId, hit.Value as f64 / critical));
            }
            opcode::S_WEAK_POINT => {
                let marks = S_WEAK_POINT::decode(&packet).unwrap();
                seen.marks
                    .push((marks.RunemarksRemoved, marks.RunemarksAdded, marks.Type));
                seen.marked.push(marks.Target);
            }
            opcode::S_ABNORMALITY_BEGIN => {
                seen.begun
                    .push(S_ABNORMALITY_BEGIN::decode(&packet).unwrap().Id);
            }
            opcode::S_ABNORMALITY_REFRESH => {
                seen.renewed
                    .push(S_ABNORMALITY_REFRESH::decode(&packet).unwrap().Id);
            }
            opcode::S_ABNORMALITY_END => {
                seen.ended
                    .push(S_ABNORMALITY_END::decode(&packet).unwrap().Id);
            }
            opcode::S_CANNOT_START_SKILL => panic!("{skill} did not start"),
            opcode::S_ACTION_END if !ended => {
                ended = true;
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                client
                    .write(frame(opcode::C_REQUEST_GAMESTAT_PING, &[]).unwrap())
                    .await;
            }
            opcode::S_RESPONSE_GAMESTAT_PONG if ended => return seen,
            _ => {}
        }
    }
}

const GLAIVE: u32 = 30_100;
const CRESCENT: u32 = 110_100;
const RUNEBURST: u32 = 160_100;
const RUNE: u32 = 160_120;
/// What a Valkyrie gets with marks, and what with seven of them.
const MARKED: u32 = 10_155_201;
const FULL: u32 = 10_155_200;

/// A strike that adds two marks, one that is stronger the more there are, and a burst.
fn valkyrie() -> Vec<(&'static str, String)> {
    let areas = |first: u32, atk: &[f32]| {
        let rows: Vec<_> = (first..)
            .zip(atk)
            .map(|(at, atk)| {
                format!(r#"{{"Radius":300.0,"Angle":360.0,"Atk":{atk},"Place":[{at},0]}}"#)
            })
            .collect();
        rows.join(",")
    };
    let skill = |id: u32, power: f32, areas: String, more: &str| {
        format!(
            r#"{{"TemplateId":10113,"SkillId":{id},"PhysicalFactor":1.0,"MagicalFactor":1.0,
                "StageDurationsMs":[150],{more}
                "Impacts":[{{"DelayMs":30,"Power":{power},"TargetingId":1,"TargetingIndex":0,
                             "Areas":[{areas}]}}]}}"#
        )
    };
    // As many projectiles as there were marks, 20 ms apart.
    let bursts: Vec<_> = (1..=7)
        .flat_map(|marks| (0..marks).map(move |nth| (marks - 1, nth * 20)))
        .map(|(after, delay)| format!(r#"{{"After":{after},"SkillId":{RUNE},"DelayMs":{delay}}}"#))
        .collect();
    let bursts = format!(r#""Bursts":[{}],"#, bursts.join(","));
    let crescent = [0.65, 0.7, 0.75, 0.8, 0.85, 0.9, 0.95, 1.0];
    let skills = [
        skill(GLAIVE, 1000.0, areas(0, &[1.0]), ""),
        skill(CRESCENT, 10_000.0, areas(1, &crescent), ""),
        skill(RUNEBURST, 0.0, areas(0, &[0.0; 7]), &bursts),
        skill(RUNE, 500.0, areas(0, &[1.0]), r#""LifeMs":200,"#),
    ];
    vec![
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(VALKYRIE, &[GLAIVE, CRESCENT, RUNEBURST]),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{MARKED},"DurationMs":15000,"IsBuff":true}},
                    {{"Id":{FULL},"DurationMs":15000,"IsBuff":true}}]"#
            ),
        ),
    ]
}

#[tokio::test]
async fn a_valkyrie_builds_runemarks_and_spends_them_in_a_burst() {
    let files = valkyrie();
    let (_temp, mut client, _, server) = before_a_target(VALKYRIE, &files).await;

    let built = cast(&mut client, GLAIVE, 0).await;
    assert_eq!(
        (&built.marks[..], &built.begun[..]),
        (&[(0, 2, 0)][..], &[MARKED][..])
    );
    let glaive = built.hits[0].1;
    let near = |value: f64, share: f64| (value / (glaive * 10.0) - share).abs() < 0.01;
    // Two marks make 75% of the full strike, and the strike takes them.
    let strong = cast(&mut client, CRESCENT, 0).await;
    assert!(near(strong.hits[0].1, 0.75), "{:?} {glaive}", strong.hits);
    assert_eq!(
        (&strong.marks[..], &strong.ended[..]),
        (&[(2, 0, 1)][..], &[MARKED][..])
    );
    let weak = cast(&mut client, CRESCENT, 0).await;
    assert!(near(weak.hits[0].1, 0.65), "{:?} {glaive}", weak.hits);
    assert!(weak.marks.is_empty());

    cast(&mut client, GLAIVE, 0).await;
    cast(&mut client, GLAIVE, 0).await;
    let burst = cast(&mut client, RUNEBURST, 300).await;
    assert_eq!(burst.marks, [(4, 0, 1)]);
    assert_eq!(burst.hits.len(), 4, "{:?}", burst.hits);
    for (id, value) in &burst.hits {
        assert_eq!(*id, action(RUNE));
        assert!((value / glaive - 0.5).abs() < 0.01, "{value} {glaive}");
    }
    // Without marks there is nothing to burst.
    let empty = cast(&mut client, RUNEBURST, 300).await;
    assert!(empty.hits.is_empty() && empty.marks.is_empty());
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn marks_belong_to_the_strike_and_outlive_the_enemy_it_killed() {
    let mut files = valkyrie();
    // The nearest of four monsters dies of the first strike.
    let monster = |id: u32, hp: u32| {
        format!(
            "9\t{id}\t31\t1\t{hp}\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t100\t1\t0\t0\t0\t{}\n",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#
        )
    };
    files.push((
        "npcs.tsv",
        format!("header\n{}{}", monster(92, 100_000_000), monster(93, 10)),
    ));
    files.push((
        "spawns.tsv",
        "header\n5\t9\t93\t16300\t1253\t-4410\n5\t9\t92\t16340\t1253\t-4410\n\
         5\t9\t92\t16340\t1303\t-4410\n5\t9\t92\t16340\t1203\t-4410\n"
            .into(),
    ));
    let (_temp, _, address, server) = world_with_a_target(VALKYRIE, &files, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut weak = 0;
    for _ in 0..4 {
        let npc = client.receive_next::<S_SPAWN_NPC>().await;
        if npc.TemplateId == 93 {
            weak = npc.GameId;
        }
    }

    // One Glaive on four monsters gives two marks, to the first of them, which dies of it. At the
    // next look the Valkyrie has them itself.
    let first = cast(&mut client, GLAIVE, 1200).await;
    assert_eq!(first.hits.len(), 4);
    assert_eq!(first.marks, [(0, 2, 0), (2, 0, 3), (0, 2, 0)]);
    assert_eq!(first.marked[..2], [weak, weak]);
    let own = first.marked[2];
    assert_ne!(own, weak);
    // The next strike takes them along, and each adds two, up to seven.
    let second = cast(&mut client, GLAIVE, 0).await;
    assert_eq!(second.hits.len(), 3);
    assert_eq!(second.marks, [(2, 0, 3), (0, 4, 0)]);
    assert_eq!(second.marked[0], own);
    let carrier = second.marked[1];
    let third = cast(&mut client, GLAIVE, 0).await;
    assert_eq!(
        (&third.marks[..], &third.marked[..]),
        (&[(4, 6, 0)][..], &[carrier][..])
    );
    assert!(!third.begun.contains(&FULL));
    let fourth = cast(&mut client, GLAIVE, 0).await;
    assert_eq!(
        (&fourth.marks[..], &fourth.begun[..]),
        (&[(6, 7, 0)][..], &[FULL][..])
    );
    // With seven a strike adds none, but what comes with them starts anew.
    let full = cast(&mut client, GLAIVE, 0).await;
    assert_eq!(full.marks, [(7, 7, 3)]);
    assert_eq!((&full.renewed[..], full.begun.len()), (&[FULL][..], 0));
    // All of them are struck, the marks are spent once.
    let spent = cast(&mut client, CRESCENT, 0).await;
    assert_eq!((spent.hits.len(), &spent.marks[..]), (3, &[(7, 0, 1)][..]));
    // They go with the Valkyrie.
    assert_eq!(cast(&mut client, GLAIVE, 0).await.marks, [(0, 2, 0)]);
    let kill = C_CHAT {
        Channel: 0,
        Message: "/@killme".into(),
    };
    client.send(kill).await;
    let lost = client.receive_next::<S_WEAK_POINT>().await;
    assert_eq!(
        (lost.RunemarksRemoved, lost.RunemarksAdded, lost.Type),
        (2, 0, 2)
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_strike_that_kills_spends_the_marks() {
    let mut files = valkyrie();
    // Two Glaives leave it a little life.
    files.push((
        "npcs.tsv",
        concat!(
            "header\n9\t92\t31\t1\t600\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t100\t1\t0\t0\t0\t",
            r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
            "\n"
        )
        .into(),
    ));
    let (_temp, mut client, target, server) = before_a_target(VALKYRIE, &files).await;
    assert_eq!(cast(&mut client, GLAIVE, 0).await.marks, [(0, 2, 0)]);
    let killed = cast(&mut client, CRESCENT, 1200).await;
    assert_eq!(killed.marks, [(2, 0, 1)]);
    assert_eq!(
        (killed.marked[0], &killed.ended[..]),
        (target, &[MARKED][..])
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_valkyrie_marks_a_duelist_whose_block_only_keeps_marks_away() {
    const BLOCK: u32 = 20_100;
    let mut files = valkyrie();
    files.push(("spawns.tsv", "header\n".into()));
    let skills = files[0].1.replacen(
        '[',
        &format!(r#"[{{"TemplateId":10101,"SkillId":{BLOCK},"Defence":{{}}}},"#),
        1,
    );
    files[0].1 = skills;
    let (temp, db, address, server) = world_with_a_target(VALKYRIE, &files, 2).await;
    let boris = C_CREATE_USER {
        Name: "Boris".into(),
        ..Default::default()
    };
    db.lock().create("second", &boris).unwrap();
    rusqlite::Connection::open(temp.path().join("test.db"))
        .unwrap()
        .execute_batch(
            "UPDATE characters SET zone_id=5,x=16320,y=1253,z=-4410,heading=0,level=65,
             hp=1000000,mp=100000 WHERE id=2",
        )
        .unwrap();
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    super::duels::begin(&mut alice, &mut boris).await;

    assert_eq!(cast(&mut alice, GLAIVE, 0).await.marks, [(0, 2, 0)]);
    let block = |press| C_PRESS_SKILL {
        SkillId: action(BLOCK),
        Press: press,
        X: 16320.0,
        Y: 1253.0,
        Z: -4410.0,
        // Toward Alice.
        Heading: i16::MIN,
    };
    boris.send(block(true)).await;
    alice.receive_next::<S_ACTION_STAGE>().await;
    // A blocked strike adds nothing.
    let blocked = cast(&mut alice, GLAIVE, 0).await;
    assert!(blocked.marks.is_empty(), "{:?}", blocked.marks);
    // Runeburst itself has no power. It spends the marks and sends two runes.
    let burst = cast(&mut alice, RUNEBURST, 300).await;
    assert_eq!(burst.marks, [(2, 0, 1)]);
    boris.send(block(false)).await;
    boris.receive_next::<S_ACTION_END>().await;
    cast(&mut alice, GLAIVE, 0).await;
    let burst = cast(&mut alice, RUNEBURST, 300).await;
    assert_eq!(burst.marks, [(2, 0, 1)]);
    assert_eq!(burst.hits.len(), 2, "{:?}", burst.hits);

    // The end of the duel takes the marks away.
    assert_eq!(cast(&mut alice, GLAIVE, 0).await.marks, [(0, 2, 0)]);
    boris
        .write(frame(opcode::C_DUEL_CANCEL, &[]).unwrap())
        .await;
    let lost = alice.receive_next::<S_WEAK_POINT>().await;
    assert_eq!(
        (lost.RunemarksRemoved, lost.RunemarksAdded, lost.Type),
        (2, 0, 2)
    );
    drop((alice, boris));
    server.await.unwrap();
}
