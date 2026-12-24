// SPDX-License-Identifier: AGPL-3.0-only
//! What the classes build up and spend.

use super::*;

const SLAYER: i32 = 2;
const SORCERER: i32 = 4;
const PRIEST: i32 = 6;
const MYSTIC: i32 = 7;
const BRAWLER: i32 = 10;
const VALKYRIE: i32 = 12;

/// A character of `class` before a monster that hardly feels its hits.
pub(super) async fn before_a_target(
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
pub(super) async fn world_with_a_target(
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
    put(&temp, "npcs.tsv", npcs);
    put(
        &temp,
        "spawns.tsv",
        "header\n5\t9\t92\t16340\t1253\t-4410\n",
    );
    for (name, text) in files {
        put(&temp, name, text);
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, connections).await;
    (temp, db, address, server)
}

pub(super) fn learned(class: i32, skills: &[u32]) -> (&'static str, String) {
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

#[derive(Debug, Default)]
pub(super) struct Seen {
    /// Skill and damage of each hit; a critical one counts as an ordinary one.
    pub(super) hits: Vec<(u64, f64)>,
    /// Whom each of `hits` struck.
    struck: Vec<u64>,
    marks: Vec<(u32, u32, u32)>,
    pub(super) begun: Vec<u32>,
    pub(super) ended: Vec<u32>,
    pub(super) renewed: Vec<u32>,
    /// Whom each of `marks` was about.
    marked: Vec<u64>,
    /// Changes of the MP.
    mp: Vec<i32>,
    /// The element gauge of each stat update.
    gauges: Vec<[u32; 3]>,
    pub(super) refused: bool,
    /// Damage as it was dealt, critical or not.
    dealt: f64,
}

/// Casts `skill` and reports what happens until `wait_ms` after its end.
pub(super) async fn cast(client: &mut TestClient, skill: u32, wait_ms: u64) -> Seen {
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
                seen.struck.push(hit.Target);
                seen.dealt += hit.Value as f64;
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
            opcode::S_PLAYER_CHANGE_MP => {
                seen.mp
                    .push(S_PLAYER_CHANGE_MP::decode(&packet).unwrap().Diff);
            }
            opcode::S_PLAYER_STAT_UPDATE => {
                let stats = S_PLAYER_STAT_UPDATE::decode(&packet).unwrap();
                seen.gauges
                    .push([stats.FireEdge, stats.IceEdge, stats.LightningEdge]);
            }
            opcode::S_CANNOT_START_SKILL => {
                seen.refused = true;
                return seen;
            }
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
        .enumerate()
        .map(|(nth, (after, delay))| {
            // The first seven targetings are the strikes.
            let own = 7 + nth;
            format!(r#"{{"After":{after},"Targeting":{own},"SkillId":{RUNE},"DelayMs":{delay}}}"#)
        })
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
    assert!(!built.refused);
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
    let empty = C_CHAT {
        Channel: 0,
        Message: "/@add_mp -100000".into(),
    };
    client.send(empty).await;
    let burst = cast(&mut client, RUNEBURST, 300).await;
    assert_eq!(burst.marks, [(4, 0, 1)]);
    // Each mark gives 100 MP back, once.
    assert_eq!(burst.mp.iter().filter(|&&mp| mp > 0).sum::<i32>(), 400);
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
async fn shining_crescent_goes_on_only_after_seven_marks() {
    const BUTTON: u32 = 110_199;
    const AGAIN: u32 = 110_101;
    /// It opens the second strike.
    const OPEN: u32 = 10_155_052;
    let mut files = valkyrie();
    let button = format!(
        r#"[{{"TemplateId":10113,"SkillId":{BUTTON},"Categories":[13011],"CooldownMs":3000,
              "RedirectSkillId":{CRESCENT},
              "Connections":[{{"SkillId":{AGAIN},"RequiredAbnormality":{OPEN}}}]}},{},"#,
        blow(10_113, AGAIN)
    );
    files[0].1 = files[0].1.replacen('[', &button, 1);
    files[1] = learned(VALKYRIE, &[GLAIVE, BUTTON]);
    files[2].1 = files[2].1.replacen(
        '[',
        &format!(r#"[{{"Id":{OPEN},"DurationMs":1000,"IsBuff":true}},"#),
        1,
    );
    let (_temp, mut client, _, server) = before_a_target(VALKYRIE, &files).await;
    // Too few marks: nothing follows, and the cooldown begins.
    cast(&mut client, GLAIVE, 0).await;
    let weak = cast(&mut client, BUTTON, 100).await;
    assert_eq!(weak.hits[0].0, action(CRESCENT));
    assert!(!weak.begun.contains(&OPEN), "{weak:?}");
    assert!(cast(&mut client, BUTTON, 0).await.refused);
    tokio::time::sleep(Duration::from_millis(3000)).await;

    for _ in 0..4 {
        cast(&mut client, GLAIVE, 0).await;
    }
    let strong = cast(&mut client, BUTTON, 0).await;
    assert!(strong.begun.contains(&OPEN), "{strong:?}");
    assert_eq!(cast(&mut client, BUTTON, 0).await.hits[0].0, action(AGAIN));
    assert!(cast(&mut client, BUTTON, 0).await.refused);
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
async fn backstab_goes_to_the_enemy_ahead_whoever_carries_the_marks() {
    const BACKSTAB: u32 = 200_100;
    let mut files = valkyrie();
    // It reaches less far than the way to the enemy.
    let skill = format!(
        r#"[{{"TemplateId":10113,"SkillId":{BACKSTAB},"PhysicalFactor":1.0,"MagicalFactor":1.0,
              "StageDurationsMs":[150],"AttackRange":700.0,"CatchBack":true,
              "Impacts":[{{"DelayMs":30,"Power":1000.0,"TargetingId":1,"TargetingIndex":0,
                           "Areas":[{{"Radius":150.0,"Angle":360.0,"Atk":1.0}}]}}]}},"#
    );
    files[0].1 = files[0].1.replacen('[', &skill, 1);
    files[1] = learned(VALKYRIE, &[GLAIVE, BACKSTAB]);
    // One enemy 600 units ahead, one beside the Valkyrie.
    files.push((
        "spawns.tsv",
        "header\n5\t9\t92\t16860\t1253\t-4410\n5\t9\t92\t16260\t1403\t-4410\n".into(),
    ));
    let (_temp, _, address, server) = world_with_a_target(VALKYRIE, &files, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mut enemies = [
        client.receive_next::<S_SPAWN_NPC>().await,
        client.receive_next::<S_SPAWN_NPC>().await,
    ];
    enemies.sort_by(|a, b| a.X.total_cmp(&b.X));
    let [beside, ahead] = enemies.map(|enemy| enemy.GameId);
    assert_eq!(cast(&mut client, BACKSTAB, 0).await.struck, [ahead]);
    // The marks of another enemy change nothing.
    let marked = cast(&mut client, GLAIVE, 0).await;
    assert_eq!(
        (&marked.struck[..], &marked.marked[..]),
        (&[beside][..], &[beside][..])
    );
    assert_eq!(cast(&mut client, BACKSTAB, 0).await.struck, [ahead]);
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_strike_that_kills_spends_the_marks() {
    let mut files = valkyrie();
    // The Crescent kills it.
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
    // Alice hears of it too, and must not take it for the end of her next strike.
    while alice.receive_next::<S_ACTION_END>().await.SkillId != action(BLOCK) {}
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

#[tokio::test]
async fn a_sorcerer_charges_two_elements_and_fuses_them() {
    const FIRE: u32 = 11_200;
    const ICE: u32 = 180_600;
    const ARCANE: u32 = 111_140;
    const FIRE_BEHIND: u32 = 200_510;
    const MANA_BOOST: u32 = 340_200;
    const FUSION: u32 = 360_100;
    const FLAME_AND_FROST: u32 = 502_020;
    const FROST_AND_ARCANE: u32 = 502_040;
    const ALL_THREE: u32 = 502_050;
    const BOOSTED: u32 = 500_150;
    const IMPLOSION: u32 = 390_100;
    let skill = |id: u32, more: &str| {
        format!(
            r#"{{"TemplateId":10105,"SkillId":{id},"PhysicalFactor":1.0,"MagicalFactor":1.0,{more}}}"#
        )
    };
    let hits = |offset: f32| {
        format!(
            r#""StageDurationsMs":[150],"Impacts":[{{"DelayMs":30,"Power":1000.0,"TargetingId":1,
               "Areas":[{{"Radius":150.0,"Angle":360.0,"Offset":{offset},"Atk":1.0}}]}}]"#
        )
    };
    let half = |at: u32, index: u32| {
        format!(
            r#"{{"DelayMs":{at},"Power":500.0,"TargetingId":{},"TargetingIndex":{index},
                "Areas":[{{"Radius":12.0,"Angle":360.0,"Atk":0.5}}]}}"#,
            index + 1
        )
    };
    let flame = |id: u32| {
        format!(
            r#"{{"SkillId":{id},"DelayMs":568,"Speed":1100.0,"Range":1825.0,"Radius":60.0,
                "Distance":20.0,"Height":30.0}}"#
        )
    };
    let connections = [
        (FLAME_AND_FROST, 360_200),
        (FROST_AND_ARCANE, 360_400),
        (ALL_THREE, 360_600),
    ]
    .map(|(needs, id)| format!(r#"{{"SkillId":{id},"RequiredAbnormality":{needs}}}"#))
    .join(",");
    let locked = r#""Categories":[5036]"#;
    // What ends the pair when it is used.
    let pair_used = r#""Categories":[5036,5136]"#;
    let all_used = r#""Categories":[5036,5336]"#;
    let skills = [
        skill(FIRE, &hits(0.0)),
        skill(ICE, &hits(0.0)),
        skill(ARCANE, &hits(0.0)),
        skill(FIRE_BEHIND, &hits(-300.0)),
        skill(
            MANA_BOOST,
            &format!(
                r#""StageDurationsMs":[100],"IsNonDamaging":true,
                   "SelfAbnormalities":[{{"AbnormalityId":{BOOSTED},"DelayMs":0}}]"#
            ),
        ),
        skill(
            FUSION,
            &format!(r#"{locked},"Connections":[{connections}]"#),
        ),
        // Prime Flame flies out and back, Iceberg bursts where it meets someone.
        skill(
            360_200,
            &format!(
                r#"{pair_used},"StageDurationsMs":[700],"Launches":[{},{}]"#,
                flame(360_221),
                flame(360_222)
            ),
        ),
        // The one without power that flies along takes no strike from it.
        skill(
            360_221,
            &format!(
                r#""LifeMs":5000,"Impacts":[{},{}]"#,
                half(0, 0).replace("500.0", "0.0"),
                half(682, 1).replace("500.0", "0.0")
            ),
        ),
        skill(
            360_222,
            &format!(
                r#""TotalAtk":1000.0,"LifeMs":5000,"Impacts":[{},{}]"#,
                half(0, 0),
                half(682, 1)
            ),
        ),
        skill(
            360_400,
            &format!(
                r#"{pair_used},"StageDurationsMs":[1100],"Launches":[{{"SkillId":360420,
                   "DelayMs":1039,"Speed":660.0,"Range":10.0,"Radius":175.0,"Angle":-45.0,
                   "Turn":-15.0,"Forward":true}}]"#
            ),
        ),
        skill(
            360_420,
            r#""LifeMs":5000,"Collides":true,"Placements":[{"SkillId":360430,"Distance":0.0,"AtEnd":true},
               {"SkillId":360480,"Distance":0.0,"AtEnd":true}]"#,
        ),
        skill(
            360_430,
            r#""LifeMs":100,"Collides":true,"Placements":[{"SkillId":360480,"Distance":0.0,"AtEnd":true}]"#,
        ),
        skill(
            360_480,
            r#""LifeMs":3000,"Impacts":[{"DelayMs":0,"Power":1000.0,"TargetingId":-1,
               "Areas":[{"Radius":60.0,"Angle":360.0,"Atk":1.0}]}],
               "AllyAbnormalities":[{"AbnormalityId":502070,"DelayMs":258,"Radius":200.0}]"#,
        ),
        // Elemental Fusion unlocks Implosion with its hit.
        skill(
            360_600,
            &format!(
                r#"{all_used},"SelfAbnormalities":[{{"AbnormalityId":502041,"DelayMs":30,"OnHit":true}}],{}"#,
                hits(0.0)
            ),
        ),
        skill(IMPLOSION, &format!(r#""Categories":[5039],{}"#, hits(0.0))),
    ];
    let pair = |id: u32| {
        format!(
            r#"{{"Id":{id},"DurationMs":12000,"IsBuff":true,"BySkillCategory":[5036],
                "TooltipValues":[{{"EffectType":209,"Value":0.0}},{{"EffectType":354,"Value":0.0}}]}}"#
        )
    };
    let boost = format!(
        r#"{{"Id":{BOOSTED},"DurationMs":20000,"IsBuff":true,
            "TooltipValues":[{{"EffectType":351,"Value":0.0}}]}}"#
    );
    let abnormalities = [
        pair(FLAME_AND_FROST),
        pair(FROST_AND_ARCANE),
        pair(ALL_THREE),
        boost,
        r#"{"Id":502070,"DurationMs":20000,"IsBuff":true}"#.into(),
        r#"{"Id":502041,"DurationMs":100,"IsBuff":true,
            "FollowUps":[{"AbnormalityId":502052,"After":"AnyEnd","Always":true}]}"#
            .into(),
        r#"{"Id":502052,"DurationMs":12000,"IsBuff":true,"BySkillCategory":[5039],
            "TooltipValues":[{"EffectType":209,"Value":0.0}]}"#
            .into(),
    ];
    // Trainers and quests teach the passive skill, Fusion and Implosion.
    let (name, granted) = learned(SORCERER, &[FIRE, ICE, ARCANE, FIRE_BEHIND, MANA_BOOST]);
    let taught = [(15_050, false), (FUSION, true), (IMPLOSION, true)];
    let rows = taught.map(|(id, active)| {
        format!(
            r#"{{"SkillId":{id},"RequiredLevel":65,"IsActive":{active},"AutoLearn":false,
                 "Race":-1,"Gender":-1}},"#
        )
    });
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        (
            name,
            granted.replacen('[', &format!("[{}", rows.concat()), 1),
        ),
        (
            "abnormalities.json",
            format!("[{}]", abnormalities.join(",")),
        ),
    ];
    let (temp, db, address, server) = world_with_a_target(SORCERER, &files, 3).await;
    // Before learning them there is nothing to charge.
    let mut client = TestClient::connect(address, "first", 1).await;
    let fire = cast(&mut client, FIRE, 0).await;
    assert!(!fire.hits.is_empty() && fire.gauges.iter().all(|gauge| *gauge == [0; 3]));
    drop(client);
    super::companions::left_world(&db, "first", 1).await;
    let path = temp.path().join("test.db");
    let store = rusqlite::Connection::open(&path).unwrap();
    for (id, _) in taught {
        store
            .execute(
                "INSERT INTO character_learned_skills (character_id,skill_id) VALUES (1,?1)",
                [id],
            )
            .unwrap();
    }
    let mut client = TestClient::connect(address, "first", 1).await;
    client.receive_next::<S_SPAWN_NPC>().await;

    // Without elements there is nothing to fuse, and a miss charges none.
    assert!(cast(&mut client, FUSION, 0).await.refused);
    let missed = cast(&mut client, FIRE_BEHIND, 0).await;
    assert!(missed.hits.is_empty() && !missed.gauges.contains(&[4, 0, 0]));
    let fire = cast(&mut client, FIRE, 0).await;
    assert_eq!(fire.gauges.last(), Some(&[4, 0, 0]));
    let strike = fire.hits[0].1;
    let share = |seen: &Seen| -> Vec<(u64, f64)> {
        let hits = seen.hits.iter();
        hits.map(|(id, value)| (*id, (value / strike * 10.0).round() / 10.0))
            .collect()
    };
    let ice = cast(&mut client, ICE, 0).await;
    assert_eq!(ice.gauges.last(), Some(&[4, 4, 0]));
    assert_eq!(ice.begun, [FLAME_AND_FROST]);
    let flame = cast(&mut client, FUSION, 1500).await;
    assert_eq!(
        share(&flame),
        [(action(360_222), 0.5), (action(360_222), 0.5)]
    );
    assert_eq!(flame.gauges.last(), Some(&[0; 3]));
    assert_eq!(flame.ended, [FLAME_AND_FROST]);
    assert!(cast(&mut client, FUSION, 0).await.refused);

    // The third element drives out the older one.
    cast(&mut client, FIRE, 0).await;
    cast(&mut client, ICE, 0).await;
    // Two elements do not open the Fusion of all three, whatever a client asks for.
    assert!(cast(&mut client, 360_600, 0).await.refused);
    let arcane = cast(&mut client, ARCANE, 0).await;
    assert_eq!(arcane.gauges.last(), Some(&[0, 4, 4]));
    assert_eq!(
        (&arcane.begun[..], &arcane.ended[..]),
        (&[FROST_AND_ARCANE][..], &[FLAME_AND_FROST][..])
    );
    let iceberg = cast(&mut client, FUSION, 500).await;
    assert_eq!(share(&iceberg), [(action(360_480), 1.0)]);
    // What it leaves for its caster comes after the burst.
    assert_eq!(iceberg.begun, [502_070]);

    // Mana Boost II starts anew and holds all three.
    cast(&mut client, FIRE, 0).await;
    let boosted = cast(&mut client, MANA_BOOST, 0).await;
    assert_eq!(boosted.gauges.last(), Some(&[0; 3]));
    cast(&mut client, FIRE, 0).await;
    assert!(cast(&mut client, ICE, 0).await.begun.is_empty());
    let third = cast(&mut client, ARCANE, 0).await;
    assert_eq!(third.gauges.last(), Some(&[4; 3]));
    assert_eq!(third.begun, [ALL_THREE]);
    assert!(cast(&mut client, IMPLOSION, 0).await.refused);
    let elemental = cast(&mut client, FUSION, 300).await;
    assert_eq!(share(&elemental), [(action(360_600), 1.0)]);
    assert_eq!(elemental.gauges.last(), Some(&[0; 3]));

    assert!(!cast(&mut client, IMPLOSION, 0).await.refused);

    // Neither the elements nor an open Fusion outlast a logout.
    let boost = C_CHAT {
        Channel: 0,
        Message: format!("/@abnormality_off {BOOSTED}"),
    };
    client.send(boost).await;
    cast(&mut client, ICE, 0).await;
    assert_eq!(cast(&mut client, ARCANE, 0).await.begun, [FROST_AND_ARCANE]);
    drop(client);
    let mut client = super::companions::relog(&db, address, "first", 1).await;
    assert!(cast(&mut client, FUSION, 0).await.refused);
    let fire = cast(&mut client, FIRE, 0).await;
    assert_eq!(fire.gauges.last(), Some(&[4, 0, 0]));
    assert!(fire.begun.is_empty());
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn both_names_of_zenobias_vortex_launch_the_same_whirl_once() {
    // 401000 is the button, 401010 what it turns into; 401012 flies and has the power.
    let skill = |id: u32, more: &str| {
        format!(
            r#"{{"TemplateId":10107,"SkillId":{id},"PhysicalFactor":1.0,"MagicalFactor":1.0{more}}}"#
        )
    };
    let skills = [
        skill(
            401_000,
            r#","RedirectSkillId":401010,"StageDurationsMs":[1100]"#,
        ),
        skill(
            401_010,
            r#","StageDurationsMs":[1100],"Launches":[{"SkillId":401012,"DelayMs":999,
               "Speed":332.0,"Range":395.0,"Radius":60.0,"Distance":30.0,"Height":20.0}]"#,
        ),
        skill(
            401_012,
            r#","TotalAtk":1000.0,"LifeMs":1500,"Collides":true"#,
        ),
        blow(10_107, 990_100),
    ];
    for button in [401_000, 401_010] {
        let files = [
            ("player_skills.json", format!("[{}]", skills.join(","))),
            learned(PRIEST, &[button, 990_100]),
        ];
        let (_temp, mut client, _, server) = before_a_target(PRIEST, &files).await;
        let plain = cast(&mut client, 990_100, 0).await.hits[0].1;
        let vortex = cast(&mut client, button, 700).await.hits;
        assert_eq!(vortex.len(), 1, "{button}: {vortex:?}");
        assert_eq!(vortex[0].0, action(401_012));
        assert!(
            (vortex[0].1 / plain - 1.0).abs() < 0.02,
            "{vortex:?} {plain}"
        );
        drop(client);
        server.await.unwrap();
    }
}

/// A skill of 1,000 power that strikes everybody around once.
pub(super) fn blow(template_id: u32, id: u32) -> String {
    format!(
        r#"{{"TemplateId":{template_id},"SkillId":{id},"PhysicalFactor":1.0,"MagicalFactor":1.0,
            "StageDurationsMs":[150],
            "Impacts":[{{"DelayMs":30,"Power":1000.0,"TargetingId":1,"TargetingIndex":0,
                         "Areas":[{{"Radius":300.0,"Angle":360.0,"Atk":1.0}}]}}]}}"#
    )
}

#[tokio::test]
async fn a_brawler_strikes_harder_the_weaker_its_target_is() {
    const PUNCH: u32 = 10_100;
    const HAYMAKER: u32 = 60_101;
    const HP: f64 = 600.0;
    let skills = [blow(10_111, PUNCH), blow(10_111, HAYMAKER)];
    let npcs = concat!(
        "header\n9\t92\t31\t1\t600\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t100\t1\t0\t0\t0\t",
        r#"[{"radius":60,"angle":0,"distance":0,"z":0,"height":120}]"#,
        "\n"
    );
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(BRAWLER, &[PUNCH, HAYMAKER]),
        ("npcs.tsv", npcs.to_owned()),
    ];
    let (_temp, mut client, _, server) = before_a_target(BRAWLER, &files).await;
    let plain = cast(&mut client, PUNCH, 0).await;
    let mut left = HP - plain.dealt;
    for _ in 0..3 {
        // In steps of 5% from full HP down.
        let share = match (left / HP * 20.0) as u32 {
            lost @ 10..=19 => 1.0 + 0.04 * f64::from(19 - lost),
            lost => 1.42 + 0.04 * f64::from(9 - lost),
        };
        let strong = cast(&mut client, HAYMAKER, 0).await;
        let found = strong.hits[0].1 / plain.hits[0].1;
        assert!((found - share).abs() < 0.02, "{found} {share} {left}");
        left -= strong.dealt;
    }
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_slayer_strikes_harder_the_weaker_it_is_itself() {
    const STRIKE: u32 = 10_100;
    const FURY: u32 = 160_100;
    const BLEED: u32 = 240_100;
    let bleed = format!(
        r#"{{"TemplateId":10103,"SkillId":{BLEED},"IsNonDamaging":true,"HpCostRate":0.65,
            "StageDurationsMs":[100]}}"#
    );
    let skills = [blow(10_103, STRIKE), blow(10_103, FURY), bleed];
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(SLAYER, &[STRIKE, FURY, BLEED]),
    ];
    let (_temp, mut client, _, server) = before_a_target(SLAYER, &files).await;
    let plain = cast(&mut client, STRIKE, 0).await.hits[0].1;
    let healthy = cast(&mut client, FURY, 0).await.hits[0].1 / plain;
    assert!((healthy - 0.3).abs() < 0.02, "{healthy}");
    cast(&mut client, BLEED, 0).await;
    // 35% are left.
    let hurt = cast(&mut client, FURY, 0).await.hits[0].1 / plain;
    assert!((hurt - 1.5).abs() < 0.02, "{hurt}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn only_a_projectile_that_is_no_skill_itself_goes_without_damage() {
    const BINDING: u32 = 40_600;
    const FIREBALL: u32 = 11_500;
    const SLOW: u32 = 700_500;
    // Ancient Binding launches a bolt that only slows.
    let binding = [
        format!(
            r#"{{"TemplateId":10108,"SkillId":{BINDING},"StageDurationsMs":[1000],
                "Launches":[{{"SkillId":40620,"DelayMs":300,"Speed":800.0,"Range":450.0,
                "Radius":60.0}}]}}"#
        ),
        format!(
            r#"{{"TemplateId":10108,"SkillId":40620,"LifeMs":1350,"Collides":true,
                "TargetAbnormalities":[{{"DelayMs":0,"AbnormalityId":{SLOW}}}]}}"#
        ),
    ];
    let files = [
        ("player_skills.json", format!("[{}]", binding.join(","))),
        learned(MYSTIC, &[BINDING]),
        (
            "abnormalities.json",
            format!(r#"[{{"Id":{SLOW},"DurationMs":5000}}]"#),
        ),
    ];
    let (_temp, mut client, _, server) = before_a_target(MYSTIC, &files).await;
    let bound = cast(&mut client, BINDING, 1500).await;
    assert_eq!(bound.dealt, 0.0, "{:?}", bound.hits);
    assert_eq!(bound.begun, [SLOW]);
    drop(client);
    server.await.unwrap();

    // Fireball flies as well, but with the power of the skill.
    let fireball = format!(
        r#"[{{"TemplateId":10105,"SkillId":{FIREBALL},"PhysicalFactor":1.0,"MagicalFactor":1.0,
             "TotalAtk":1000.0,"StageDurationsMs":[300],
             "Projectile":{{"Speed":1000.0,"Range":500.0,"Radius":10.0,"LaunchDelayMs":50}},
             "Impacts":[{{"DelayMs":50,"Power":1000.0,"TargetingId":1,
                          "Areas":[{{"Radius":465.0,"Angle":360.0,"Atk":1.0}}]}}]}},{}]"#,
        blow(10_105, 180_600)
    );
    let files = [
        ("player_skills.json", fireball),
        learned(SORCERER, &[FIREBALL, 180_600]),
    ];
    let (_temp, mut client, _, server) = before_a_target(SORCERER, &files).await;
    let plain = cast(&mut client, 180_600, 0).await.hits;
    let bolt = cast(&mut client, FIREBALL, 500).await.hits;
    assert_eq!((plain.len(), bolt.len()), (1, 1));
    assert_eq!(bolt[0].0, action(FIREBALL));
    assert!(
        (bolt[0].1 / plain[0].1 - 1.0).abs() < 0.02,
        "{bolt:?} {plain:?}"
    );
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn bolts_without_power_leave_their_debuffs() {
    const BINDING: u32 = 40_200;
    const LASH: u32 = 60_600;
    const SLOW: u32 = 700_501;
    const SLEEP: u32 = 901;
    let skill = |id: u32, more: &str| format!(r#"{{"TemplateId":10108,"SkillId":{id}{more}}}"#);
    let launches = |bolt: u32| {
        format!(
            r#","StageDurationsMs":[1000],"Launches":[{{"SkillId":{bolt},"DelayMs":300,
                "Speed":800.0,"Range":450.0,"Radius":60.0}}]"#
        )
    };
    // What a bolt strikes by meeting it, without power.
    let contact = r#","LifeMs":1350,"Collides":true,
        "Impacts":[{"DelayMs":0,"Power":0.0,"TargetingId":-1,"TargetingIndex":0,
                    "Areas":[{"Radius":0.0,"Angle":0.0,"MaxTargets":1,"Atk":0.0}]}"#;
    let skills = [
        skill(BINDING, &launches(40_220)),
        // It has no hatred of its own.
        skill(
            40_220,
            &format!(
                r#"{contact}],"TargetAbnormalities":[{{"DelayMs":0,"AbnormalityId":{SLOW}}}]"#
            ),
        ),
        skill(LASH, &launches(60_620)),
        // It bursts around the first enemy in its way.
        skill(
            60_620,
            &format!(
                r#"{contact},{{"DelayMs":0,"Power":0.0,"TargetingId":-1,"TargetingIndex":1,
                    "SecondHit":true,"Areas":[{{"Radius":125.0,"Angle":360.0,"Atk":0.0}}]}}],
                  "TargetAbnormalities":[{{"DelayMs":0,"AbnormalityId":{SLEEP},"SecondHit":true}}]"#
            ),
        ),
    ];
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(MYSTIC, &[BINDING, LASH]),
        (
            "abnormalities.json",
            format!(r#"[{{"Id":{SLOW},"DurationMs":60000}},{{"Id":{SLEEP},"DurationMs":60000}}]"#),
        ),
    ];
    for (button, debuff) in [(BINDING, SLOW), (LASH, SLEEP)] {
        let (_temp, mut client, _, server) = before_a_target(MYSTIC, &files).await;
        // Long enough for a monster without a target to walk home and lose the debuff there.
        let seen = cast(&mut client, button, 4_000).await;
        assert_eq!((seen.begun, seen.ended), (vec![debuff], vec![]), "{button}");
        assert_eq!(seen.dealt, 0.0);
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_duelist_is_struck_harder_the_weaker_it_is() {
    const PUNCH: u32 = 10_100;
    const HAYMAKER: u32 = 60_101;
    let skills = [blow(10_111, PUNCH), blow(10_111, HAYMAKER)];
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(BRAWLER, &[PUNCH, HAYMAKER]),
        ("spawns.tsv", "header\n".into()),
        // A GM takes critical hits away: they multiply otherwise against players.
        (
            "passivities.json",
            r#"[{"Id":1,"Type":155,"Method":3,"Value":0.0001,"Condition":25}]"#.into(),
        ),
    ];
    let (temp, db, address, server) = world_with_a_target(BRAWLER, &files, 2).await;
    let boris = C_CREATE_USER {
        Name: "Boris".into(),
        Class: BRAWLER,
        ..Default::default()
    };
    db.lock().create("second", &boris).unwrap();
    let store = rusqlite::Connection::open(temp.path().join("test.db")).unwrap();
    store
        .execute_batch(
            "UPDATE characters SET zone_id=5,x=16320,y=1253,z=-4410,heading=0,level=65,
             hp=1000000,mp=100000 WHERE id=2",
        )
        .unwrap();
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    super::duels::begin(&mut alice, &mut boris).await;
    let steady = C_CHAT {
        Channel: 0,
        Message: "/@passive_on 1".into(),
    };
    alice.send(steady).await;
    // In steps of 5% from full HP down.
    let share = |hp: &S_CREATURE_CHANGE_HP| match (hp.CurHp as f64 / hp.MaxHp as f64 * 20.0) as u32
    {
        20 => 1.0,
        left @ 10..=19 => 1.0 + 0.04 * f64::from(19 - left),
        left => 1.42 + 0.04 * f64::from(9 - left),
    };
    let plain = cast(&mut alice, PUNCH, 0).await.hits[0].1;
    let hp = boris.receive_next::<S_CREATURE_CHANGE_HP>().await;
    let first = cast(&mut alice, HAYMAKER, 0).await.hits[0].1 / plain;
    assert!((first - share(&hp)).abs() < 0.02, "{first} {hp:?}");
    let hp = boris.receive_next::<S_CREATURE_CHANGE_HP>().await;
    let lose = C_CHAT {
        Channel: 0,
        Message: format!("/@add_hp {}", hp.MaxHp * 32 / 100 - hp.CurHp),
    };
    boris.send(lose).await;
    let hp = boris.receive_next::<S_CREATURE_CHANGE_HP>().await;
    let weak = cast(&mut alice, HAYMAKER, 0).await.hits[0].1 / plain;
    assert!((weak - share(&hp)).abs() < 0.02, "{weak} {hp:?}");
    assert!(weak > 1.5);
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn backstab_resets_leaping_slash_only_on_a_marked_enemy() {
    const BACKSTAB: u32 = 200_100;
    const RESET: u32 = 10_155_190;
    let mut files = valkyrie();
    // The strike is meant for everybody; the third targeting with the gain only for marks.
    let backstab = format!(
        r#"{{"TemplateId":10113,"SkillId":{BACKSTAB},"StageDurationsMs":[150],
            "Impacts":[{{"DelayMs":30,"Power":1000.0,"TargetingId":-1,"TargetingIndex":1,
                         "Areas":[{{"Radius":300.0,"Angle":360.0,"Atk":1.0,"Place":[1,0]}},
                                  {{"Radius":300.0,"Angle":360.0,"Atk":0.0,"Place":[2,0]}}]}}]}},"#
    );
    files[0].1 = files[0].1.replacen('[', &format!("[{backstab}"), 1);
    files[1] = learned(VALKYRIE, &[GLAIVE, BACKSTAB]);
    files[2].1 = files[2].1.replacen(
        '[',
        &format!(r#"[{{"Id":{RESET},"DurationMs":1000,"IsBuff":true}},"#),
        1,
    );
    let (_temp, mut client, _, server) = before_a_target(VALKYRIE, &files).await;
    let plain = cast(&mut client, BACKSTAB, 0).await;
    assert_eq!((plain.hits.len(), plain.begun.len()), (1, 0));
    cast(&mut client, GLAIVE, 0).await;
    let marked = cast(&mut client, BACKSTAB, 0).await;
    assert_eq!((marked.hits.len(), &marked.begun[..]), (1, &[RESET][..]));
    // It spends none of them.
    assert!(marked.marks.is_empty(), "{:?}", marked.marks);
    drop(client);
    server.await.unwrap();
}

/// What `skill` does to the monster: the abnormalities it brings, and whether it draws hatred.
async fn afflict(client: &mut TestClient, skill: u32) -> (Vec<u32>, bool) {
    let start = C_START_SKILL {
        SkillId: action(skill),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        ..Default::default()
    };
    client.send(start).await;
    let (mut begun, mut fights) = (Vec::new(), false);
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_BEGIN => {
                begun.push(S_ABNORMALITY_BEGIN::decode(&packet).unwrap().Id);
            }
            opcode::S_NPC_STATUS => {
                fights |= S_NPC_STATUS::decode(&packet).unwrap().Target != 0;
            }
            opcode::S_ACTION_END => return (begun, fights),
            _ => {}
        }
    }
}

#[tokio::test]
async fn a_strike_without_power_misses_the_untouchable_and_may_do_nothing() {
    const VOLLEY: u32 = 230_110;
    const GYRE: u32 = 250_400;
    const GHOST: u32 = 90_100;
    /// Mana Volley names it with no time at all.
    const EMPTY: u32 = 501_100;
    const HELD: u32 = 501_302;
    const UNTOUCHABLE: u32 = 98_000_097;
    let strike = |id: u32, debuff: String| {
        format!(
            r#"{{"TemplateId":10105,"SkillId":{id},"StageDurationsMs":[150],
                "Impacts":[{{"DelayMs":30,"Power":0.0,"TargetingId":1,"TargetingIndex":0,
                             "Areas":[{{"Radius":300.0,"Angle":360.0,"Atk":0.0}}]}}],
                "TargetAbnormalities":[{{"DelayMs":30,{debuff}}}]}}"#
        )
    };
    let nothing = format!(
        r#""AbnormalityId":{EMPTY},"Landing":{{"Rate":0.0,"Forced":false,"Time":[0.0,0.0,0.0,1.0]}}"#
    );
    let skills = [
        strike(VOLLEY, nothing),
        strike(GYRE, format!(r#""AbnormalityId":{HELD}"#)),
        strike(GHOST, format!(r#""AbnormalityId":{UNTOUCHABLE}"#)),
    ];
    let files = [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        learned(SORCERER, &[VOLLEY, GYRE, GHOST]),
        (
            "abnormalities.json",
            format!(
                r#"[{{"Id":{EMPTY},"DurationMs":60000}},
                    {{"Id":{HELD},"DurationMs":100,"Kind":1}},
                    {{"Id":{UNTOUCHABLE},"DurationMs":60000,"IsBuff":true,"Immunity":1,"Kind":2}}]"#
            ),
        ),
    ];
    let (_temp, mut client, _, server) = before_a_target(SORCERER, &files).await;
    assert_eq!(afflict(&mut client, VOLLEY).await, (Vec::new(), false));
    assert_eq!(afflict(&mut client, GYRE).await, (vec![HELD], true));
    assert_eq!(afflict(&mut client, GHOST).await.0, [UNTOUCHABLE]);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let missed = afflict(&mut client, GYRE).await;
    assert!(missed.0.is_empty(), "{missed:?}");
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn a_valkyrie_takes_its_marks_back_and_passes_them_on() {
    const RECLAIM: u32 = 190_100;
    const PLAIN: u32 = 10_100;
    const GAIN: u32 = 10_155_300;
    const BACK: u32 = 10_155_280;
    const ALL_BACK: u32 = 10_155_284;
    const CARRIES: u32 = 10_155_282;
    let mut files = valkyrie();
    let more = format!(
        r#"[{{"TemplateId":10113,"SkillId":{RECLAIM},"StageDurationsMs":[1000],"Categories":[13019],
             "SparesEnemies":true,
             "StartAbnormalities":[{{"DelayMs":0,"AbnormalityId":{GAIN}}}],
             "SelfAbnormalities":[{{"DelayMs":800,"AbnormalityId":{BACK}}},
               {{"DelayMs":800,"AbnormalityId":{CARRIES}}},
               {{"DelayMs":900,"AbnormalityId":{ALL_BACK}}}]}},
            {{"TemplateId":10113,"SkillId":{PLAIN},"StageDurationsMs":[150],"Categories":[761],
             "PhysicalFactor":1.0,"MagicalFactor":1.0,"Impacts":[{{"DelayMs":30,"Power":100.0,
               "TargetingId":1,"TargetingIndex":0,"Areas":[{{"Radius":300.0,"Atk":1.0}}]}}]}},"#
    );
    files[0].1 = files[0].1.replacen('[', &more, 1);
    files[1] = learned(VALKYRIE, &[GLAIVE, CRESCENT, RUNEBURST, RECLAIM, PLAIN]);
    let held = format!(
        r#"[{{"Id":{GAIN},"DurationMs":1000,"IsBuff":true,
             "TooltipValues":[{{"EffectType":172,"Value":1.0}}]}},
            {{"Id":{BACK},"DurationMs":15000,"IsBuff":true}},
            {{"Id":{ALL_BACK},"DurationMs":15000,"IsBuff":true}},
            {{"Id":{CARRIES},"DurationMs":15000,"IsBuff":true,"BySkillCategory":[761],
             "TooltipValues":[{{"EffectType":172,"Value":0.0}}]}},"#
    );
    files[2].1 = files[2].1.replacen('[', &held, 1);
    let (_temp, mut client, target, server) = before_a_target(VALKYRIE, &files).await;
    let own = player_game_id(1);
    assert_eq!(cast(&mut client, GLAIVE, 0).await.marks, [(0, 2, 0)]);
    // They come back with one more, before the target is dead.
    let back = cast(&mut client, RECLAIM, 0).await;
    assert_eq!(back.marks, [(2, 0, 3), (0, 3, 0)]);
    assert_eq!(back.marked, [target, own]);
    assert!(back.begun.contains(&BACK) && !back.begun.contains(&ALL_BACK));
    // The next strike takes them along, though it adds none itself.
    let passed = cast(&mut client, PLAIN, 0).await;
    assert_eq!(passed.marks, [(3, 0, 3), (0, 3, 0)]);
    assert_eq!(passed.marked, [own, target]);
    // Another such strike has nothing to take along.
    assert!(cast(&mut client, PLAIN, 0).await.marks.is_empty());
    // All seven bring more.
    cast(&mut client, GLAIVE, 0).await;
    cast(&mut client, GLAIVE, 0).await;
    let full = cast(&mut client, RECLAIM, 0).await;
    assert_eq!(full.marks, [(7, 0, 3), (0, 7, 0)]);
    assert!(full.begun.contains(&ALL_BACK));
    drop(client);
    server.await.unwrap();
}

#[tokio::test]
async fn regression_takes_buffs_off_a_duelist_but_not_the_strong_ones() {
    const REGRESSION: u32 = 290_100;
    const GIFT: u32 = 10_100;
    // An ordinary buff, one of a level too high, one that nothing takes off, and a debuff.
    let held = [
        (901, 30, true),
        (99_001, 31, true),
        (902, 1, true),
        (99_002, 1, false),
    ];
    let gifts: Vec<_> = held
        .iter()
        .map(|(id, ..)| format!(r#"{{"DelayMs":0,"AbnormalityId":{id}}}"#))
        .collect();
    let gifts = gifts.join(",") + r#",{"DelayMs":0,"AbnormalityId":99003}"#;
    let rows: Vec<_> = held
        .iter()
        .map(|&(id, level, buff)| {
            format!(
                r#"{{"Id":{id},"DurationMs":60000,"Kind":{id},"Level":{level},"IsBuff":{buff}}}"#
            )
        })
        .collect();
    let world = Setup::new()
        .level(65)
        .sql("UPDATE characters SET class=7 WHERE id=1")
        .file(
            "player_skills.json",
            format!(
                r#"[{{"TemplateId":10108,"SkillId":{REGRESSION},"StageDurationsMs":[500],"Impacts":[
                     {{"DelayMs":100,"Power":0.0,"TargetingId":-1,
                       "Areas":[{{"Radius":200.0,"Atk":0.0}}]}}]}},
                    {{"TemplateId":10101,"SkillId":{GIFT},"StageDurationsMs":[100],
                     "IsNonDamaging":true,"SelfAbnormalities":[{gifts}]}}]"#
            ),
        )
        .file(
            "abnormalities.json",
            format!(
                r#"[{},{{"Id":99003,"DurationMs":60000,"Kind":99003,"Level":30,"IsBuff":true}}]"#,
                rows.join(",")
            ),
        )
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    super::duels::begin(&mut alice, &mut boris).await;
    let start = |skill| C_START_SKILL {
        SkillId: action(skill),
        X: 16_260.0,
        Y: 1_253.0,
        Z: -4_410.0,
        ..Default::default()
    };
    boris.send(start(GIFT)).await;
    frames_within(&mut boris, Duration::from_millis(300)).await;
    alice.send(start(REGRESSION)).await;
    let frames = frames_within(&mut boris, Duration::from_millis(600)).await;
    let ends = all::<S_ABNORMALITY_END>(&frames).into_iter();
    let gone: Vec<_> = ends.map(|end| end.Id).collect();
    assert_eq!(gone, [901, 99_003]);
    drop((alice, boris));
    world.end().await;
}

/// Holds the charge `skill` for `held` and lets go: the HP it has cost, and the shot with its
/// hits.
async fn charge(client: &mut TestClient, skill: u32, held: u64) -> (i64, u64, Vec<i64>) {
    let key = |down: bool| C_PRESS_SKILL {
        SkillId: action(skill),
        Press: down,
        X: 16_260.0,
        Y: 1_253.0,
        Z: -4_410.0,
        Heading: 0,
    };
    client.send(key(true)).await;
    let during = frames_within(client, Duration::from_millis(held)).await;
    client.send(key(false)).await;
    let after = frames_within(client, Duration::from_millis(1_500)).await;
    let own = player_game_id(1);
    let changes = all::<S_CREATURE_CHANGE_HP>(&during).into_iter();
    let cost = changes.filter(|it| it.Target == own && it.Diff < 0);
    let cost = -cost.map(|it| it.Diff).sum::<i64>();
    let stages = all::<S_ACTION_STAGE>(&after).into_iter();
    let shot = stages.map(|it| it.SkillId).find(|&it| it != action(skill));
    let hits = all::<S_EACH_SKILL_RESULT>(&after).into_iter();
    let hits = hits.filter(|hit| hit.Source == own && hit.Value > 0);
    (cost, shot.unwrap(), hits.map(|hit| hit.Value).collect())
}

#[tokio::test]
async fn overcharging_costs_hp_and_makes_the_shot_stronger() {
    const BERSERKER: i32 = 3;
    const CYCLONE: u32 = 101_100;
    // The second stage has a shot with a number of its own.
    const FULL: u32 = 101_190;
    let shot = |id: u32| {
        format!(
            r#"{{"TemplateId":10104,"SkillId":{id},"StageDurationsMs":[300],"PhysicalFactor":1.0,
                "MagicalFactor":1.0,"CriticalChanceBasisPoints":0,"TotalAtk":1000.0,
                "Impacts":[{{"DelayMs":30,"Power":1000.0,"TargetingId":1,"TargetingIndex":0,
                             "Areas":[{{"Radius":300.0,"Atk":1.0}}]}}]}}"#
        )
    };
    let skills = format!(
        r#"[{{"TemplateId":10104,"SkillId":{CYCLONE},"IsHeld":true,"HitOnRelease":true,
             "MaxChargeMs":9000,"Categories":[4010],
             "ChargeStages":[{{"DurationMs":600,"Shot":101110}},
                             {{"DurationMs":2000,"Shot":{FULL}}}],
             "Overcharge":{{"IntervalMs":365,"Steps":5,"HpShare":0.01}}}},{},{}]"#,
        shot(101_110),
        shot(FULL)
    );
    let files = [
        ("player_skills.json", skills),
        learned(BERSERKER, &[CYCLONE]),
    ];
    let (_temp, mut client, _, server) = before_a_target(BERSERKER, &files).await;
    let (cost, first, _) = charge(&mut client, CYCLONE, 300).await;
    assert_eq!((cost, first), (0, action(101_110)));
    let (cost, full, plain) = charge(&mut client, CYCLONE, 700).await;
    assert_eq!((cost, full), (0, action(FULL)));
    // Two steps, and no more than five however long it is held.
    let (two, _, stronger) = charge(&mut client, CYCLONE, 600 + 2 * 365 + 100).await;
    let (five, _, strongest) = charge(&mut client, CYCLONE, 4_000).await;
    assert!(
        two > 0 && (five * 2 - two * 5).abs() <= 5,
        "{two} and {five}"
    );
    let (plain, stronger, strongest) = (plain[0] as f64, stronger[0] as f64, strongest[0] as f64);
    let close = |ratio: f64, expected: f64| (ratio - expected).abs() < 0.12;
    assert!(close(stronger / plain, 1.45), "{plain} {stronger}");
    assert!(close(strongest / plain, 2.125), "{plain} {strongest}");
    drop(client);
    server.await.unwrap();
}
