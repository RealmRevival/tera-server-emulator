// SPDX-License-Identifier: AGPL-3.0-only
//! Books of mounts, the speed in the saddle, and mounts that fly.

use super::*;

const HORSE_BOOK: u32 = 70;
pub const WINGS_BOOK: u32 = 71_002;
const HORSE: u32 = 111_110;
pub const WINGS: u32 = 117_003;
pub const SOARING: u32 = 3_000_012;

/// A world with both books and one villager far off, and with the movement checks players have.
/// The winged mount has energy for a second and a half.
async fn stable(dir: &tempfile::TempDir, level: i32) -> (Database, std::net::SocketAddr) {
    stable_with(dir, level, 150.0).await
}

/// Both books. The winged mount has so much energy.
pub fn books(energy: f32) -> String {
    format!(
        r#"[{{"TemplateId":{HORSE_BOOK},"Category":"skillbook","LinkSkillId":{HORSE},"VehicleId":1,
            "Mount":{{"Speed":250}},"RequiredLevel":11}},
        {{"TemplateId":{WINGS_BOOK},"Category":"skillbook","LinkSkillId":{WINGS},"VehicleId":206,
            "Mount":{{"Speed":270,"Effect":{SOARING},"Wings":{{"Energy":{energy:?},"Recovery":1000.0,
            "Cost":100.0,"BoostCost":100.0,"DescentCost":10.0,"LevelSpeed":270.0,
            "Speed":500.0,"Slope":0.5,"Sinks":125.0}}}},"RequiredLevel":11}}]"#
    )
}

async fn stable_with(
    dir: &tempfile::TempDir,
    level: i32,
    energy: f32,
) -> (Database, std::net::SocketAddr) {
    let path = dir.path().join("test.db");
    let db = test_store(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET level=?1", [level])
        .unwrap();
    db.lock()
        .exchange(1, &[(HORSE_BOOK, 2), (WINGS_BOOK, 1)], 0)
        .unwrap()
        .unwrap();
    put(dir, "item_use.json", books(energy));
    std::fs::write(
        dir.path().join("abnormalities.json"),
        format!(
            r#"[{{"Id":{SOARING},"DurationMs":2147483647,"IsBuff":true,"Kind":48010,"Infinite":true}}]"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("npcs.tsv"),
        "header\n9\t92\t31\t1\t100\t1\t1\tFar\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("spawns.tsv"),
        "header\n5\t9\t92\t19800\t1253\t-4410\n",
    )
    .unwrap();
    let catalog = Arc::new(RuntimeCatalog::from_cache(dir.path()).unwrap());
    let address = host_checked_world(db.clone(), catalog, 3).await;
    (db, address)
}

/// Flies at 500 a second to `to`, away from `from`, with ten reports a second.
pub async fn fly_to(client: &mut TestClient, from: [f32; 3], to: [f32; 3]) {
    let way = (0..3).map(|axis| (to[axis] - from[axis]).powi(2));
    let steps = (way.sum::<f32>().sqrt() / 50.0).ceil();
    for step in 1..=steps as i32 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let part = step as f32 / steps;
        let [x, y, z] = [0, 1, 2].map(|axis| from[axis] + (to[axis] - from[axis]) * part);
        client
            .send(C_PLAYER_FLYING_LOCATION {
                Type: 4,
                X: x,
                Y: y,
                Z: z,
                ..Default::default()
            })
            .await;
    }
}

/// The same with two players beside each other.
async fn riders(dir: &tempfile::TempDir, level: i32) -> (Database, TestClient, TestClient) {
    let (db, address) = stable(dir, level).await;
    let alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    (db, alice, boris)
}

pub async fn read(client: &mut TestClient, book: u32) {
    client
        .send(C_USE_ITEM {
            OwnerId: player_game_id(1),
            ItemId: book,
            Amount: 1,
            ..Default::default()
        })
        .await;
}

pub async fn ride(client: &mut TestClient, skill: u32) {
    client
        .send(C_START_SKILL {
            SkillId: (1 << 28) | u64::from(skill),
            ..Default::default()
        })
        .await;
}

pub async fn until(client: &mut TestClient, code: u16) {
    while field_u16(&client.read().await, 2).unwrap() != code {}
}

fn speed(stats: &S_PLAYER_STAT_UPDATE) -> i32 {
    i32::from(stats.RunSpeed) + i32::from(stats.RunSpeedBonus)
}

#[tokio::test]
async fn a_book_of_a_mount_asks_for_its_level_and_teaches_once() {
    let text = |name| format!("@{}", tera_protocol::sysmsg::id(name).unwrap());
    let dir = tempfile::tempdir().unwrap();
    let (db, mut alice, _boris) = riders(&dir, 10).await;
    read(&mut alice, HORSE_BOOK).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refused, text("SMT_SKILLBOOK_REQUIRED_LEVEL_MISMATCH"));

    let dir = tempfile::tempdir().unwrap();
    let (known, mut alice, _boris) = riders(&dir, 11).await;
    read(&mut alice, HORSE_BOOK).await;
    let learned = alice.receive_next::<S_SKILL_LEARN_RESULT>().await;
    assert_eq!((learned.Success, learned.NewSkill), (true, HORSE));
    read(&mut alice, HORSE_BOOK).await;
    let refused = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
    assert_eq!(refused, text("SMT_SKILLBOOK_ALREADY_LEARNED"));
    let left = |db: &Database| db.lock().amount_in_bag(1, HORSE_BOOK).unwrap();
    assert_eq!((left(&db), left(&known)), (2, 1));
}

#[tokio::test]
async fn the_speed_of_the_mount_replaces_the_riders_own() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut alice, mut boris) = riders(&dir, 11).await;
    let on_foot = speed(&alice.stats);
    assert_ne!(on_foot, 250);
    read(&mut alice, HORSE_BOOK).await;
    for expected in [250, on_foot, 250] {
        ride(&mut alice, HORSE).await;
        let stats = alice.receive_next::<S_PLAYER_STAT_UPDATE>().await;
        assert_eq!(speed(&stats), expected);
    }
    let seen = boris.receive_next::<S_MOUNT_VEHICLE>().await;
    assert_eq!((seen.GameId, seen.Id), (player_game_id(1), 1));
}

#[tokio::test]
async fn a_mount_flies_until_its_energy_is_spent_and_then_only_glides_down() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut alice, mut boris) = riders(&dir, 11).await;
    let [x, y, z] = [alice.entry.X, alice.entry.Y, alice.entry.Z];
    let fly = |kind, up: f32| C_PLAYER_FLYING_LOCATION {
        Type: kind,
        X: x,
        Y: y,
        Z: z + up,
        ..Default::default()
    };
    // On foot nobody flies.
    alice.send(fly(2, 50.0)).await;
    read(&mut alice, WINGS_BOOK).await;
    ride(&mut alice, WINGS).await;
    let effect = alice.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!(effect.Id, SOARING);
    let full = alice.receive_next::<S_PLAYER_CHANGE_FLIGHT_ENERGY>().await;
    assert_eq!(full.Energy, 150.0);

    alice.send(fly(2, 100.0)).await;
    let up = boris.receive_next::<S_USER_FLYING_LOCATION>().await;
    assert_eq!((up.GameId, up.Z), (player_game_id(1), z + 100.0));
    // The energy goes by the time, and the client hears of it.
    alice.receive_next::<S_PLAYER_CHANGE_FLIGHT_ENERGY>().await;
    let less = alice.receive_next::<S_PLAYER_CHANGE_FLIGHT_ENERGY>().await;
    assert!((1.0..80.0).contains(&less.Energy), "{}", less.Energy);
    let nothing = alice.receive_next::<S_PLAYER_CHANGE_FLIGHT_ENERGY>().await;
    assert_eq!(nothing.Energy, 0.0);
    until(&mut alice, opcode::S_CANT_FLY_ANYMORE).await;

    // Up it goes no more, down it does.
    alice.send(fly(2, 200.0)).await;
    until(&mut alice, opcode::S_CANT_FLY_ANYMORE).await;
    alice.send(fly(7, 60.0)).await;
    let down = boris.receive_next::<S_USER_FLYING_LOCATION>().await;
    assert_eq!((down.Type, down.Z), (7, z + 60.0));
    alice.send(fly(8, 0.0)).await;
    let landed = boris.receive_next::<S_USER_FLYING_LOCATION>().await;
    assert_eq!((landed.Type, landed.Z), (8, z));

    // On the ground the energy comes back, and the effect goes with the mount.
    loop {
        let energy = alice.receive_next::<S_PLAYER_CHANGE_FLIGHT_ENERGY>().await;
        if energy.Energy == 150.0 {
            break;
        }
    }
    ride(&mut alice, WINGS).await;
    let end = alice.receive_next::<S_ABNORMALITY_END>().await;
    assert_eq!(end.Id, SOARING);
}

#[tokio::test]
async fn who_leaves_the_saddle_in_the_air_falls_and_a_journey_ends_the_flight() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, address) = stable_with(&dir, 11, 100_000.0).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    let [x, y, z] = [alice.entry.X, alice.entry.Y, alice.entry.Z];
    let high = [x, y, z + 1_950.0];
    read(&mut alice, WINGS_BOOK).await;
    ride(&mut alice, WINGS).await;
    fly_to(&mut alice, [x, y, z], high).await;
    alice
        .send(C_CHAT {
            Message: "/@teleport 5 16260 1253 -4410".into(),
            ..Default::default()
        })
        .await;
    until(&mut alice, opcode::S_UNMOUNT_VEHICLE).await;
    until(&mut alice, opcode::S_LOAD_TOPO).await;
    alice
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
    alice.receive_next::<S_SPAWN_ME>().await;

    // Up again, and out of the saddle at 1,950: far more than the 400 that are free.
    ride(&mut alice, WINGS).await;
    boris.receive_next::<S_MOUNT_VEHICLE>().await;
    fly_to(&mut alice, [x, y, z], high).await;
    ride(&mut alice, WINGS).await;
    for (kind, height) in [(2, z + 1_950.0), (2, z + 100.0), (7, z)] {
        alice
            .send(C_PLAYER_LOCATION {
                X: x,
                Y: y,
                Z: height,
                DestX: x,
                DestY: y,
                DestZ: height,
                MoveType: kind,
                ..Default::default()
            })
            .await;
    }
    let life = alice.receive_next::<S_CREATURE_LIFE>().await;
    assert_eq!((life.GameId, life.Alive), (player_game_id(1), false));
}

#[tokio::test]
async fn whoever_comes_near_sees_the_mount_and_the_flight() {
    let dir = tempfile::tempdir().unwrap();
    // So much energy that she still flies when Boris is there, however long that takes.
    let (_db, address) = stable_with(&dir, 11, 100_000.0).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let [x, y, z] = [alice.entry.X, alice.entry.Y, alice.entry.Z];
    read(&mut alice, WINGS_BOOK).await;
    ride(&mut alice, WINGS).await;
    alice
        .send(C_PLAYER_FLYING_LOCATION {
            Type: 2,
            X: x,
            Y: y,
            Z: z + 300.0,
            ..Default::default()
        })
        .await;
    alice.frames_so_far().await;

    let mut boris = TestClient::connect(address, "second", 2).await;
    let seen = boris.receive_next::<S_SPAWN_USER>().await;
    assert_eq!(
        (seen.GameId, seen.Mount, seen.Z),
        (player_game_id(1), 206, z + 300.0)
    );
    let flight = boris.receive_next::<S_USER_FLYING_LOCATION>().await;
    assert_eq!((flight.GameId, flight.Z), (player_game_id(1), z + 300.0));
}

#[tokio::test]
async fn the_world_comes_into_view_on_the_way_through_the_air() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, address) = stable_with(&dir, 11, 100_000.0).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let [x, y, z] = [alice.entry.X, alice.entry.Y, alice.entry.Z];
    read(&mut alice, WINGS_BOOK).await;
    ride(&mut alice, WINGS).await;
    let far = |frame: &Vec<u8>| field_u16(frame, 2).unwrap() == opcode::S_SPAWN_NPC;
    assert!(!alice.frames_so_far().await.iter().any(far));
    fly_to(&mut alice, [x, y, z], [x + 2_000.0, y, z + 100.0]).await;
    let villager = alice.receive_next::<S_SPAWN_NPC>().await;
    assert_eq!((villager.TemplateId, villager.X), (92, 19_800.0));
}

#[tokio::test]
async fn nobody_rides_where_it_is_forbidden() {
    let forbidden = format!(
        "@{}",
        tera_protocol::sysmsg::id("SMT_RIDE_PROHIBITED_AREA").unwrap()
    );
    // The way into the section of Velika in which nobody rides, and a dungeon where nobody does.
    for (map, start, inside) in [
        (
            7005,
            [-3_900.0, 9_300.0, 2_200.0],
            Some([-4_300.0, 9_300.0, 2_200.0]),
        ),
        (3104, [0.0, 0.0, 100.0], None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (db, address) = stable(&dir, 11).await;
        if inside.is_some() {
            db.lock().save_location(1, map, start, 0).unwrap();
        }
        let mut alice = TestClient::connect(address, "first", 1).await;
        read(&mut alice, HORSE_BOOK).await;
        // Nobody begins inside a dungeon that it has not come into before.
        if inside.is_none() {
            let [x, y, z] = start;
            gm::run(&mut alice, &format!("/@teleport {map} {x} {y} {z}")).await;
            alice
                .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
                .await;
            alice.receive_next::<S_SPAWN_ME>().await;
        }
        ride(&mut alice, HORSE).await;
        if let Some([x, y, z]) = inside {
            assert_eq!(alice.receive_next::<S_MOUNT_VEHICLE>().await.Id, 1);
            alice
                .send(C_PLAYER_LOCATION {
                    X: x,
                    Y: y,
                    Z: z,
                    DestX: x,
                    DestY: y,
                    DestZ: z,
                    ..Default::default()
                })
                .await;
            until(&mut alice, opcode::S_UNMOUNT_VEHICLE).await;
        }
        let told = alice.receive_next::<S_SYSTEM_MESSAGE>().await.Message;
        assert_eq!(told, forbidden, "on map {map}");
        ride(&mut alice, HORSE).await;
        let frames = alice.frames_so_far().await;
        let mounts = |frame: &Vec<u8>| field_u16(frame, 2).unwrap() == opcode::S_MOUNT_VEHICLE;
        assert!(!frames.iter().any(mounts));
    }
}

#[tokio::test]
async fn whoever_loses_hp_in_the_saddle_is_thrown_off() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, address) = stable(&dir, 11).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let [x, y, z] = [alice.entry.X, alice.entry.Y, alice.entry.Z];
    read(&mut alice, HORSE_BOOK).await;
    ride(&mut alice, HORSE).await;
    alice.receive_next::<S_MOUNT_VEHICLE>().await;
    // A fall of 700: a third of its HP.
    for (kind, height) in [(2, z + 700.0), (7, z)] {
        alice
            .send(C_PLAYER_LOCATION {
                X: x,
                Y: y,
                Z: height,
                DestX: x,
                DestY: y,
                DestZ: height,
                MoveType: kind,
                ..Default::default()
            })
            .await;
    }
    let hp = alice.receive_next::<S_CREATURE_CHANGE_HP>().await;
    assert!(hp.Diff < 0 && hp.CurHp > 0, "{} left", hp.CurHp);
    until(&mut alice, opcode::S_UNMOUNT_VEHICLE).await;
}

#[tokio::test]
async fn a_trap_does_nothing_while_its_owner_flies() {
    // The trap goes off after half a minute, when the fight is long over.
    let skills = r#"[
        {"TemplateId":10106,"SkillId":90100,"AttackRange":10.0,"StageDurationsMs":[300],
          "Placements":[{"SkillId":90120,"DelayMs":100,"Distance":18.0}]},
        {"TemplateId":10106,"SkillId":90120,"TotalAtk":10.0,"LifeMs":40000,
          "Impacts":[{"DelayMs":30000,"TargetingId":-1,"Power":10.0,
              "Areas":[{"Radius":250.0,"MaxTargets":10,"Atk":1.0}]}]}]"#;
    for flies in [false, true] {
        let setup = Setup::new()
            .level(11)
            .sql("UPDATE characters SET class=5 WHERE id=1")
            .bag(1, &[(1, WINGS_BOOK, 40, 1)])
            .file("item_use.json", books(100_000.0))
            .file("player_skills.json", skills)
            .file(
                "npcs.tsv",
                "header\n827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n",
            )
            .file(
                "spawns.tsv",
                "header\n5\t827\t5017\t16440.0\t1253.0\t-4410.0\n",
            );
        let world = setup.host(1).await;
        let mut alice = world.alice().await;
        let [x, y, z] = [alice.entry.X, alice.entry.Y, alice.entry.Z];
        read(&mut alice, WINGS_BOOK).await;
        alice
            .send(C_START_SKILL {
                SkillId: (1 << 28) | 90_100,
                X: x,
                Y: y,
                Z: z,
                DestX: x + 70.0,
                DestY: y,
                DestZ: z,
                ..Default::default()
            })
            .await;
        until(&mut alice, opcode::S_SPAWN_PROJECTILE).await;
        tokio::time::sleep(Duration::from_secs(20)).await;
        ride(&mut alice, WINGS).await;
        until(&mut alice, opcode::S_MOUNT_VEHICLE).await;
        if flies {
            fly_to(&mut alice, [x, y, z], [x, y, z + 200.0]).await;
        }
        let mut strikes = 0;
        loop {
            match field_u16(&alice.read().await, 2).unwrap() {
                opcode::S_EACH_SKILL_RESULT => strikes += 1,
                opcode::S_DESPAWN_PROJECTILE => break,
                _ => {}
            }
        }
        assert_eq!(strikes, i32::from(!flies));
        drop(alice);
        world.end().await;
    }
}

#[tokio::test]
async fn nobody_casts_in_the_air() {
    let skills = r#"[{"TemplateId":10101,"SkillId":11100,"IsNonDamaging":true,
        "StageDurationsMs":[900]}]"#;
    let setup = Setup::new()
        .level(11)
        .bag(1, &[(1, WINGS_BOOK, 40, 1)])
        .file("item_use.json", books(100_000.0))
        .file("player_skills.json", skills);
    let world = setup.host(1).await;
    let mut alice = world.alice().await;
    let [x, y, z] = [alice.entry.X, alice.entry.Y, alice.entry.Z];
    read(&mut alice, WINGS_BOOK).await;
    ride(&mut alice, WINGS).await;
    fly_to(&mut alice, [x, y, z], [x, y, z + 200.0]).await;
    let cast = C_START_SKILL {
        SkillId: (1 << 28) | 11_100,
        X: x,
        Y: y,
        Z: z + 200.0,
        ..Default::default()
    };
    alice.send(cast).await;
    let refused = alice.receive_next::<S_CANNOT_START_SKILL>().await;
    assert_eq!(refused.SkillId, (1 << 28) | 11_100);
    drop(alice);
    world.end().await;
}

#[tokio::test]
async fn a_flight_farther_than_any_mount_goes_ends_the_connection() {
    let dir = tempfile::tempdir().unwrap();
    let (_db, mut alice, mut boris) = riders(&dir, 11).await;
    read(&mut alice, WINGS_BOOK).await;
    ride(&mut alice, WINGS).await;
    until(&mut alice, opcode::S_MOUNT_VEHICLE).await;
    alice
        .send(C_PLAYER_FLYING_LOCATION {
            Type: 2,
            X: alice.entry.X,
            Y: alice.entry.Y,
            Z: alice.entry.Z + 50_000.0,
            ..Default::default()
        })
        .await;
    let gone = boris.receive_next::<S_DESPAWN_USER>().await;
    assert_eq!(gone.GameId, player_game_id(1));
}
