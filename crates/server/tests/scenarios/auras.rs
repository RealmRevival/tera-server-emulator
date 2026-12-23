// SPDX-License-Identifier: AGPL-3.0-only
//! Auras that a character holds up for its party.

use super::*;

const AT: [f32; 3] = [16260.0, 1253.0, -4410.0];
/// Aura of the Merciless I of the Mystic, and the skill that switches it off.
const ON: u32 = 130_100;
const OFF: u32 = 130_150;
const AURA: u32 = 700_600;
const EFFECT: u32 = 601;
/// Another aura; the two take each other's place.
const OTHER_ON: u32 = 140_100;
const OTHER_AURA: u32 = 700_700;
const OTHER_EFFECT: u32 = 700_730;

fn action(id: u32) -> u64 {
    (1u64 << 28) | u64::from(id)
}

/// Alice the Mystic and Boris the Warrior, 100 units apart.
async fn world() -> (
    tempfile::TempDir,
    TestClient,
    TestClient,
    tokio::task::JoinHandle<()>,
) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db: Database = Arc::new(Mutex::new(Store::open(&path).unwrap()));
    for (account, name, class) in [("first", "Alice", 7), ("second", "Boris", 0)] {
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
            "UPDATE characters SET zone_id=5,x={x},y={y},z={z},heading=0,level=65;
             UPDATE characters SET x={} WHERE id=2;",
            x + 100.0
        ))
        .unwrap();
    let switch = |id: u32, other: u32, targeting: i32, gives: Option<u32>| {
        let gives = gives.map_or(String::new(), |id| {
            format!(r#""SelfAbnormalities":[{{"DelayMs":50,"AbnormalityId":{id}}}],"#)
        });
        format!(
            r#"{{"TemplateId":10108,"SkillId":{id},"SparesEnemies":true,"StageDurationsMs":[150],{gives}
                "NextSkillId":{other},"LeadsTo":[{other}],"Friendly":[{{"TargetingId":{targeting},
                "DelayMs":50,"Side":"Caster","Area":{{"Radius":30.0,"MaxTargets":1}}}}]}}"#
        )
    };
    let skills = [
        switch(ON, OFF, 0, Some(AURA)),
        switch(OFF, ON, 0, None),
        switch(OTHER_ON, 140_150, -1, Some(OTHER_AURA)),
    ];
    let learned = [ON, OTHER_ON].map(|id| {
        format!(r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1}}"#)
    });
    let aura = |id: u32, effect: u32, level: u32| {
        format!(
            r#"{{"Id":{id},"DurationMs":31536000000,"IsBuff":true,"Infinite":true,"Kind":32,"Level":{level},
                "Auras":[{{"AbnormalityId":{effect},"Radius":750.0,"Interval":1,"Own":true}}]}},
               {{"Id":{effect},"DurationMs":31536000000,"IsBuff":true,"Infinite":true}}"#
        )
    };
    for (name, text) in [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        (
            "class_skills.json",
            format!(r#"{{"7":[{}]}}"#, learned.join(",")),
        ),
        (
            "abnormalities.json",
            format!(
                "[{},{}]",
                aura(AURA, EFFECT, 4),
                aura(OTHER_AURA, OTHER_EFFECT, 1)
            ),
        ),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, 2).await;
    let alice = TestClient::connect(address, "first", 1).await;
    let boris = TestClient::connect(address, "second", 2).await;
    (temp, alice, boris, server)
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
    client.receive_next::<S_ACTION_END>().await;
}

/// The next abnormality that begins on `who`, or ends, as `client` sees it.
async fn next(client: &mut TestClient, who: i32) -> (bool, u32) {
    loop {
        let packet = client.read().await;
        let change = match field_u16(&packet, 2).unwrap() {
            opcode::S_ABNORMALITY_BEGIN => {
                let begun = S_ABNORMALITY_BEGIN::decode(&packet).unwrap();
                (begun.Target, true, begun.Id)
            }
            opcode::S_ABNORMALITY_END => {
                let end = S_ABNORMALITY_END::decode(&packet).unwrap();
                (end.Target, false, end.Id)
            }
            _ => continue,
        };
        if change.0 == player_game_id(who) {
            return (change.1, change.2);
        }
    }
}

#[tokio::test]
async fn an_aura_reaches_the_party_as_long_as_it_stands_near() {
    let (_temp, mut alice, mut boris, server) = world().await;
    cast(&mut alice, ON).await;
    // Alone she has it herself.
    assert_eq!(next(&mut boris, 1).await, (true, AURA));
    assert_eq!(next(&mut boris, 1).await, (true, EFFECT));
    form_party(&mut alice, &mut boris, "Boris").await;
    assert_eq!(next(&mut boris, 2).await, (true, EFFECT));
    move_to(&mut boris, AT[0] + 800.0).await;
    assert_eq!(next(&mut boris, 2).await, (false, EFFECT));
    move_to(&mut boris, AT[0] + 700.0).await;
    assert_eq!(next(&mut boris, 2).await, (true, EFFECT));
    // It leaves the party, and comes back.
    boris
        .write(frame(opcode::C_LEAVE_PARTY, &[]).unwrap())
        .await;
    assert_eq!(next(&mut boris, 2).await, (false, EFFECT));
    form_party(&mut alice, &mut boris, "Boris").await;
    assert_eq!(next(&mut boris, 2).await, (true, EFFECT));
    // Whoever holds it up leaves the game.
    drop(alice);
    assert_eq!(next(&mut boris, 2).await, (false, EFFECT));
    drop(boris);
    server.await.unwrap();
}

#[tokio::test]
async fn an_aura_ends_for_all_when_it_is_switched_off_or_makes_room() {
    let (_temp, mut alice, mut boris, server) = world().await;
    form_party(&mut alice, &mut boris, "Boris").await;
    cast(&mut alice, ON).await;
    assert_eq!(next(&mut boris, 2).await, (true, EFFECT));
    // The weaker one takes the place of the stronger one, and the other way round.
    cast(&mut alice, OTHER_ON).await;
    assert_eq!(next(&mut boris, 2).await, (false, EFFECT));
    assert_eq!(next(&mut boris, 2).await, (true, OTHER_EFFECT));
    cast(&mut alice, ON).await;
    assert_eq!(next(&mut boris, 2).await, (false, OTHER_EFFECT));
    assert_eq!(next(&mut boris, 2).await, (true, EFFECT));
    // Long after the action that switched it on.
    tokio::time::sleep(Duration::from_secs(3)).await;
    cast(&mut alice, OFF).await;
    assert_eq!(next(&mut boris, 2).await, (false, EFFECT));
    // Nothing is left to switch off.
    let again = C_START_SKILL {
        SkillId: action(OFF),
        X: AT[0],
        Y: AT[1],
        Z: AT[2],
        ..Default::default()
    };
    alice.send(again).await;
    let refused = alice.receive_next::<S_CANNOT_START_SKILL>().await;
    assert_eq!(refused.SkillId, action(OFF));
    drop((alice, boris));
    server.await.unwrap();
}
