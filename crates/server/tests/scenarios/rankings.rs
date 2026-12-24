// SPDX-License-Identifier: AGPL-3.0-only

//! The leaderboard window and the times that get into it.
use super::*;

/// The Hall of the Argon Queen has one boss, whose death clears it.
const HALL: i32 = 3047;
const DOOR: [f32; 3] = [3_901.0, 118_947.0, -16_595.0];
const ALL: i32 = 14;

async fn hall(connections: usize) -> World {
    let [x, y, z] = DOOR;
    let boss = format!(
        r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":3047,"TemplateId":1000}},"Name":"Manaya",
            "Level":1,"MaxHp":100000,"Exp":0,
            "Spawns":[{{"ZoneId":{HALL},"X":{},"Y":{y},"Z":{z}}}]}}]}}"#,
        x + 20.0
    );
    let skill = r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
        "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#;
    // The door asks for level 70 and item level 526. The sword counts by its enchant here: 115 and
    // five for each step.
    Setup::new()
        .level(70)
        .sql(
            "INSERT INTO inventory_items(db_id,character_id,item_id,container,slot,amount,enchant)
             VALUES (900,1,30000,14,1,1,120),(901,2,30000,14,1,1,120)",
        )
        .file("quests.json", "[]")
        .file("player_skills.json", skill)
        .file("gameplay.json", boss)
        .host(connections)
        .await
}

/// Walks into the hall, past the rules at its door.
async fn enter(client: &mut TestClient) {
    let [x, y, z] = DOOR;
    let (seen, _) = gm::run(client, &format!("/@teleport {HALL} {x} {y} {z}")).await;
    assert!(seen.contains(&opcode::S_LOAD_TOPO));
    let loaded = frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap();
    client.write(loaded).await;
    assert_eq!(
        client.receive_next::<S_ENTER_DUNGEON>().await.Id,
        HALL as u32
    );
}

/// Alice and Boris in one party, which has one copy of the hall.
async fn party(world: &World) -> (TestClient, TestClient) {
    let (mut alice, boris) = (world.alice().await, world.boris().await);
    let (_, told) = gm::run(&mut alice, "/@make_party Boris").await;
    assert!(told.contains("1 member"), "{told}");
    (alice, boris)
}

/// Strikes `times` at most, a second apart. Returns whether the dungeon was cleared, and the line
/// about the time.
async fn fight(client: &mut TestClient, times: usize) -> (bool, Option<String>) {
    let [x, y, z] = DOOR;
    for _ in 0..times {
        client
            .send(C_START_SKILL {
                SkillId: action(10_100),
                X: x,
                Y: y,
                Z: z,
                DestX: x + 20.0,
                DestY: y,
                DestZ: z,
                ..Default::default()
            })
            .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let frames = client.frames_so_far().await;
        let mut told = all::<S_DUNGEON_EVENT_MESSAGE>(&frames).into_iter();
        if told.any(|told| told.Message == "@dungeon:3032300") {
            let time = format!("{}\u{b}", message_id("SMT_SHOW_ELAPSED_TIME"));
            let lines = all::<S_SYSTEM_MESSAGE>(&frames).into_iter();
            let mut lines = lines.map(|line| line.Message);
            return (true, lines.find(|line| line.starts_with(&time)));
        }
    }
    (false, None)
}

async fn ranking(
    client: &mut TestClient,
    season: i32,
    content: i32,
    class: i32,
) -> S_PVE_RANKING_LIST {
    let request = C_REQUEST_PVE_RANKING {
        Season: season,
        Content: content,
        Class: class,
    };
    let list = all(&ask(client, request).await).pop().expect("a ranking");
    let S_PVE_RANKING_LIST {
        Season,
        Content,
        Class,
        ..
    } = list;
    assert_eq!((Season, Content, Class), (season, content, class));
    list
}

async fn own(client: &mut TestClient, class: i32) -> (i32, i64) {
    let request = C_REQUEST_USER_PVE_RANKING {
        Season: 1,
        Content: HALL,
        Class: class,
    };
    let own: S_USER_PVE_RANKING = all(&ask(client, request).await).pop().unwrap();
    (own.Rank, own.TimeMs)
}

#[tokio::test]
async fn a_clear_brings_a_time_into_the_ranking_and_a_cleared_dungeon_none() {
    let world = hall(2).await;
    let (mut alice, mut boris) = party(&world).await;
    let told = std::mem::take(&mut alice.presents);
    let boards: S_PVE_LEADER_BOARD_INFO = all(&told).pop().unwrap();
    assert_eq!((boards.Season, boards.Contents.len()), (1, 13));
    assert_eq!(all::<S_PVP_LEADER_BOARD_INFO>(&told)[0].Contents.len(), 4);
    assert!(ranking(&mut alice, 1, HALL, ALL).await.Places.is_empty());
    assert_eq!(own(&mut alice, ALL).await, (0, 0));

    // Looking around costs no time.
    enter(&mut alice).await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    let (cleared, time) = fight(&mut alice, 200).await;
    assert!(cleared);
    let line = time.expect("a time");
    assert!(line.contains("\u{b}time\u{b}"), "{line}");

    let list = ranking(&mut alice, 1, HALL, ALL).await;
    assert_eq!(list.Places.len(), 1);
    let first = &list.Places[0];
    assert_eq!((first.Name.as_str(), first.Rank), ("Alice", 1));
    let strikes = first.TimeMs / 1_000;
    assert!((2..200).contains(&strikes), "{} ms", first.TimeMs);
    let class = first.Class;
    assert_eq!(own(&mut alice, ALL).await, (1, first.TimeMs));
    assert_eq!(own(&mut alice, class).await, (1, first.TimeMs));
    assert_eq!(ranking(&mut alice, 1, HALL, class).await.Places.len(), 1);

    // Other classes, seasons, dungeons and made-up filters have nothing.
    for (season, content, class) in [
        (1, HALL, class + 1),
        (0, HALL, ALL),
        (2, HALL, ALL),
        (1, 3205, ALL),
        (1, 9982, ALL),
        (i32::MIN, i32::MAX, i32::MIN),
    ] {
        let list = ranking(&mut alice, season, content, class).await;
        assert!(list.Places.is_empty());
    }
    let battlegrounds = C_REQUEST_PVP_RANKING {
        Season: 1,
        Content: 37,
        Class: ALL,
    };
    let list: S_PVP_RANKING_LIST = all(&ask(&mut alice, battlegrounds).await).pop().unwrap();
    assert!(list.Places.is_empty() && list.Content == 37);

    // Whoever comes when the boss is dead has nothing to fight and gets no time.
    enter(&mut boris).await;
    assert_eq!(fight(&mut boris, 3).await, (false, None));
    assert_eq!(own(&mut boris, ALL).await, (0, 0));
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn nobody_gets_a_time_when_somebody_joins_during_the_fight() {
    let world = hall(2).await;
    let (mut alice, mut boris) = party(&world).await;
    enter(&mut alice).await;
    assert!(!fight(&mut alice, 2).await.0, "the boss stands longer");
    enter(&mut boris).await;
    assert_eq!(fight(&mut alice, 200).await, (true, None));
    for client in [&mut alice, &mut boris] {
        assert!(ranking(client, 1, HALL, ALL).await.Places.is_empty());
    }
    drop((alice, boris));
    world.end().await;
}
