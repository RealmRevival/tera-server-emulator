// SPDX-License-Identifier: AGPL-3.0-only
//! Stances and auras: one button that switches them on and off, as the client is told.

use super::*;

const AT: [f32; 3] = [16260.0, 1253.0, -4410.0];
/// Assault Stance and Defensive Stance of the Warrior; one takes the place of the other.
const ASSAULT: u32 = 80_100;
const DEFENSE: u32 = 90_100;
/// Aura of the Merciless of the Mystic.
const AURA: u32 = 130_100;
/// A skill of the Sorcerer whose abnormality has a time limit and lasts over a logout.
const TIMED: u32 = 280_100;

/// The skill that switches `on` off.
fn off(on: u32) -> u32 {
    on + 50
}

fn action(id: u32) -> u64 {
    (1u64 << 28) | u64::from(id)
}

fn notice(on: u32, active: bool) -> S_SWITCH_INFO {
    S_SWITCH_INFO {
        On: action(on),
        Off: action(off(on)),
        Active: active,
    }
}

/// Alice the Warrior, Boris the Mystic and Clara the Sorcerer.
async fn world(
    temp: &tempfile::TempDir,
    sessions: usize,
) -> (Database, std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let path = temp.path().join("test.db");
    let db: Database = Arc::new(Mutex::new(Store::open(&path).unwrap()));
    for (account, name, class) in [
        ("first", "Alice", 0),
        ("second", "Boris", 7),
        ("third", "Clara", 4),
    ] {
        let new = C_CREATE_USER {
            Name: name.into(),
            Class: class,
            ..Default::default()
        };
        db.lock().create(account, &new).unwrap();
    }
    let [x, y, z] = AT;
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "UPDATE characters SET zone_id=5,x={x},y={y},z={z},heading=0,level=65;"
        ))
        .unwrap();
    let pair = |template: u32, on: u32, targeting: i32, gives: u32| {
        [(on, off(on), true), (off(on), on, false)].map(|(id, other, first)| {
            let gives = if first {
                format!(r#""SelfAbnormalities":[{{"DelayMs":50,"AbnormalityId":{gives}}}],"#)
            } else {
                String::new()
            };
            format!(
                r#"{{"TemplateId":{template},"SkillId":{id},"SparesEnemies":true,
                    "StageDurationsMs":[150],{gives}"NextSkillId":{other},"LeadsTo":[{other}],
                    "Friendly":[{{"TargetingId":{targeting},"DelayMs":50,"Side":"Caster",
                    "Area":{{"Radius":30.0,"MaxTargets":1}}}}]}}"#
            )
        })
    };
    let skills = [
        pair(10101, ASSAULT, 1, 100_100),
        pair(10101, DEFENSE, 1, 100_200),
        pair(10108, AURA, 0, 700_600),
        pair(10105, TIMED, 1, 501_500),
    ]
    .concat();
    let learned = |ids: &[u32]| {
        let rows: Vec<_> = ids
            .iter()
            .map(|id| {
                format!(
                    r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1}}"#
                )
            })
            .collect();
        rows.join(",")
    };
    let endless = |id: u32, kind: i32, level: u32, rest: &str| {
        format!(
            r#"{{"Id":{id},"DurationMs":2147483647,"IsBuff":true,"Infinite":true,"Kind":{kind},
                "Level":{level}{rest}}}"#
        )
    };
    for (name, text) in [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        (
            "class_skills.json",
            format!(
                r#"{{"0":[{}],"7":[{}],"4":[{}]}}"#,
                learned(&[ASSAULT, DEFENSE]),
                learned(&[AURA]),
                learned(&[TIMED])
            ),
        ),
        (
            "abnormalities.json",
            format!(
                r#"[{},{},{},
                    {{"Id":501500,"DurationMs":8000,"IsBuff":true,"Kind":57,"Level":99}},
                    {{"Id":5,"DurationMs":60000,"Ticks":[{{"Resource":"Hp","IntervalMs":300,
                      "Value":-1000000.0,"Percent":false}}]}}]"#,
                endless(100_100, 9, 81, r#","KeptOnDeath":true"#),
                endless(100_200, 9, 83, r#","KeptOnDeath":true"#),
                endless(700_600, 32, 1, "")
            ),
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db.clone(), Arc::new(catalog), None, sessions).await;
    (db, address, server)
}

async fn cast(client: &mut TestClient, skill: u32) {
    client
        .send(C_START_SKILL {
            SkillId: action(skill),
            X: AT[0],
            Y: AT[1],
            Z: AT[2],
            ..Default::default()
        })
        .await;
}

/// The notices until the end of the running action.
async fn until_action_end(client: &mut TestClient) -> Vec<S_SWITCH_INFO> {
    let mut seen = Vec::new();
    loop {
        let packet = client.read().await;
        match field_u16(&packet, 2).unwrap() {
            opcode::S_SWITCH_INFO => seen.push(S_SWITCH_INFO::decode(&packet).unwrap()),
            opcode::S_ACTION_END => return seen,
            opcode::S_CANNOT_START_SKILL => panic!("refused"),
            _ => {}
        }
    }
}

async fn console(client: &mut TestClient, line: &str) {
    client
        .send(C_CHAT {
            Channel: 0,
            Message: line.into(),
        })
        .await;
}

/// Loads the map that the server has just named.
async fn load(client: &mut TestClient) {
    client.receive_next::<S_LOAD_TOPO>().await;
    client
        .write(frame(opcode::C_LOAD_TOPO_FIN, &[]).unwrap())
        .await;
}

#[tokio::test]
async fn a_stance_goes_off_with_its_own_button_or_makes_room_for_another() {
    let temp = tempfile::tempdir().unwrap();
    let (_db, address, server) = world(&temp, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    assert_eq!(
        alice.switches,
        [notice(ASSAULT, false), notice(DEFENSE, false)]
    );
    cast(&mut alice, ASSAULT).await;
    assert_eq!(until_action_end(&mut alice).await, [notice(ASSAULT, true)]);
    cast(&mut alice, DEFENSE).await;
    assert_eq!(
        until_action_end(&mut alice).await,
        [notice(ASSAULT, false), notice(DEFENSE, true)]
    );
    // The first skill again renews the stance; only the second one ends it.
    cast(&mut alice, DEFENSE).await;
    let renewed = until_action_end(&mut alice).await;
    assert_eq!(renewed.last(), Some(&notice(DEFENSE, true)));
    // Long after the action that switched it on.
    tokio::time::sleep(Duration::from_secs(2)).await;
    cast(&mut alice, off(DEFENSE)).await;
    assert_eq!(until_action_end(&mut alice).await, [notice(DEFENSE, false)]);
    // A client that has missed that may ask again.
    cast(&mut alice, off(DEFENSE)).await;
    assert_eq!(until_action_end(&mut alice).await, [notice(DEFENSE, false)]);
    drop(alice);
    server.await.unwrap();
}

#[tokio::test]
async fn an_aura_stays_on_in_another_zone_and_ends_with_death() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 2).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    cast(&mut boris, AURA).await;
    assert_eq!(until_action_end(&mut boris).await, [notice(AURA, true)]);
    console(&mut boris, "/@teleport 9017 0 0 0").await;
    load(&mut boris).await;
    let shown = boris.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!(shown.Id, 700_600);
    let told = boris.receive_next::<S_SWITCH_INFO>().await;
    assert_eq!(told, notice(AURA, true));
    // A lethal poison.
    console(&mut boris, "/@abnormality 5 60000").await;
    let told = boris.receive_next::<S_SWITCH_INFO>().await;
    assert_eq!(told, notice(AURA, false));
    drop(boris);
    // What has no time limit is not kept, and the client may still know the aura.
    let boris = super::companions::relog(&db, address, "second", 2).await;
    assert_eq!(boris.switches, [notice(AURA, false)]);
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn a_switch_with_a_time_limit_is_still_on_after_a_relog() {
    let temp = tempfile::tempdir().unwrap();
    let (db, address, server) = world(&temp, 2).await;
    let mut clara = TestClient::connect(address, "third", 3).await;
    cast(&mut clara, TIMED).await;
    assert_eq!(until_action_end(&mut clara).await, [notice(TIMED, true)]);
    drop(clara);
    let mut clara = super::companions::relog(&db, address, "third", 3).await;
    assert_eq!(clara.switches, [notice(TIMED, true)]);
    // Its time is up.
    let told = clara.receive_next::<S_SWITCH_INFO>().await;
    assert_eq!(told, notice(TIMED, false));
    drop(clara);
    server.await.unwrap();
}
