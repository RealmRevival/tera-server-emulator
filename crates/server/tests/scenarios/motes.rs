// SPDX-License-Identifier: AGPL-3.0-only
//! Motes of the Mystic: drops that work on whoever picks them up.

use super::*;

const AT: [f32; 3] = [16260.0, 1253.0, -4410.0];
/// Arun's Vitae I and Arun's Tears, the motes they make and what these do.
const VITAE: u32 = 180_100;
const TEARS: u32 = 220_100;
const VITAE_MOTE: i32 = 8_008;
const TEARS_MOTE: i32 = 8_023;
const HEALING: u32 = 701_500;
/// Debuffs of level 30 and 31. A mote takes off no more than the first.
const WEAK_CURSE: u32 = 990;
const STRONG_CURSE: u32 = 991;
/// How long both skills charge at normal speed.
const FULL: u64 = 1_136;

/// Alice, a Mystic, at [`AT`], and room for Boris, a Warrior `ahead` of her.
async fn mystic(
    ahead: f32,
    sessions: usize,
) -> (
    tempfile::TempDir,
    std::net::SocketAddr,
    tokio::task::JoinHandle<()>,
) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db: Database = Arc::new(Mutex::new(Store::open(&path).unwrap()));
    for (account, name, class) in [("first", "Alice", 7), ("second", "Boris", 0)] {
        let character = C_CREATE_USER {
            Name: name.into(),
            Class: class,
            ..Default::default()
        };
        db.lock().create(account, &character).unwrap();
    }
    let [x, y, z] = AT;
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!(
            "UPDATE characters SET zone_id=5,x={x},y={y},z={z},heading=0,mp=50;
             UPDATE characters SET x={},hp=100 WHERE id=2;",
            x + ahead
        ))
        .unwrap();
    let skills = [VITAE, TEARS].map(|id| {
        format!(
            r#"{{"TemplateId":10108,"SkillId":{id},"SparesEnemies":true,"IsHeld":true,
                "HitOnRelease":true,"MaxChargeMs":{},"LeadsTo":[{}],"Opens":[{}]}},
               {{"TemplateId":10108,"SkillId":{},"SparesEnemies":true,"StageDurationsMs":[900]}}"#,
            FULL + 5_000,
            id + 10,
            id + 10,
            id + 10
        )
    });
    let learned = [VITAE, TEARS].map(|id| {
        format!(r#"{{"SkillId":{id},"RequiredLevel":1,"IsActive":true,"Race":-1,"Gender":-1}}"#)
    });
    let mote = |id: i32, skill: u32, gives: u32| {
        format!(
            r#"{{"TemplateId":{id},"Name":"Mote","Category":"combat","CombatItemType":"IMMEDIATE",
                "LinkSkillId":{skill},"VehicleId":0,"Abnormalities":[{gives}]}}"#
        )
    };
    let motes = [
        mote(VITAE_MOTE, 61_180_100, HEALING),
        mote(TEARS_MOTE, 61_190_100, 701_590),
    ];
    let abnormalities = format!(
        r#"[{{"Id":{HEALING},"DurationMs":3000,"IsBuff":true,
              "Ticks":[{{"Resource":"Hp","IntervalMs":1000,"Value":390.0,"Percent":false}}]}},
            {{"Id":701590,"DurationMs":1000,"IsBuff":true,
              "Ticks":[{{"Resource":"Mp","IntervalMs":1000,"Value":120.0,"Percent":false}}]}},
            {{"Id":{WEAK_CURSE},"DurationMs":60000,"IsBuff":false,"Kind":1,"Level":30}},
            {{"Id":{STRONG_CURSE},"DurationMs":60000,"IsBuff":false,"Kind":2,"Level":31}}]"#
    );
    for (name, text) in [
        ("player_skills.json", format!("[{}]", skills.join(","))),
        (
            "class_skills.json",
            format!(r#"{{"7":[{}]}}"#, learned.join(",")),
        ),
        ("item_use.json", format!("[{}]", motes.join(","))),
        ("abnormalities.json", abnormalities),
    ] {
        std::fs::write(temp.path().join(name), text).unwrap();
    }
    let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
    let (address, server) = host_test_world(db, Arc::new(catalog), None, sessions).await;
    (temp, address, server)
}

/// Holds the key of `skill` for `ms`.
async fn charge(client: &mut TestClient, skill: u32, ms: u64) {
    let key = |down: bool| C_PRESS_SKILL {
        SkillId: (1 << 28) | u64::from(skill),
        Press: down,
        X: AT[0],
        Y: AT[1],
        Z: AT[2],
        Heading: 0,
    };
    client.send(key(true)).await;
    tokio::time::sleep(Duration::from_millis(ms)).await;
    client.send(key(false)).await;
}

async fn console(client: &mut TestClient, line: String) {
    let (channel, message) = (0, line);
    client
        .send(C_CHAT {
            Channel: channel,
            Message: message,
        })
        .await;
}

fn all<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
    let wanted = frames
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == P::OPCODE);
    wanted.map(|frame| P::decode(frame).unwrap()).collect()
}

fn owners(mote: &S_SPAWN_DROPITEM) -> Vec<u32> {
    mote.Owners.iter().map(|owner| owner.PlayerId).collect()
}

#[tokio::test]
async fn a_fully_charged_mote_lands_far_ahead_and_heals_a_friend_in_a_fight() {
    let (_temp, address, server) = mystic(468.0, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    let mut boris = TestClient::connect(address, "second", 2).await;
    form_party(&mut alice, &mut boris, "Boris").await;
    alice
        .send(C_PARTY_LOOTING_METHOD {
            NoCombat: true,
            ..Default::default()
        })
        .await;
    agree_on_rule(&mut boris).await;
    boris.receive_next::<S_PARTY_LOOTING_METHOD>().await;
    for curse in [WEAK_CURSE, STRONG_CURSE] {
        console(&mut boris, format!("/@abnormality {curse}")).await;
        while boris.receive_next::<S_ABNORMALITY_BEGIN>().await.Id != curse {}
    }

    charge(&mut alice, VITAE, FULL + 200).await;
    let mote = boris.receive_next::<S_SPAWN_DROPITEM>().await;
    assert_eq!((mote.Item, mote.Amount), (VITAE_MOTE as u32, 1));
    assert_eq!((mote.X.round(), mote.Y.round()), (AT[0] + 468.0, AT[1]));
    assert_eq!(owners(&mote), [1, 2]);
    assert_eq!((mote.Source, mote.Expiry), (player_game_id(1), 45_000));

    boris
        .send(C_TRY_LOOT_DROPITEM {
            GameId: mote.GameId,
        })
        .await;
    assert!(boris.receive_next::<S_LOOT_DROPITEM>().await.Success);
    let ended = boris.receive_next::<S_ABNORMALITY_END>().await;
    assert_eq!(ended.Id, WEAK_CURSE, "the stronger one stays");
    let begun = boris.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!((begun.Target, begun.Id), (player_game_id(2), HEALING));
    alice.receive_next::<S_DESPAWN_DROPITEM>().await;
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_mote_is_seen_by_who_comes_later_and_kept_from_strangers() {
    let (_temp, address, server) = mystic(60.0, 2).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    charge(&mut alice, TEARS, 0).await;
    let mote = alice.receive_next::<S_SPAWN_DROPITEM>().await;
    assert_eq!((mote.Item, mote.Explode), (TEARS_MOTE as u32, true));
    let far = mote.X - AT[0];
    assert!((9.9..468.0).contains(&far), "{far}");
    assert_eq!(owners(&mote), [1]);

    let mut boris = TestClient::connect(address, "second", 2).await;
    let seen = boris.receive::<S_SPAWN_DROPITEM>().await;
    assert_eq!((seen.GameId, seen.Explode), (mote.GameId, false));
    assert!(seen.Expiry < mote.Expiry, "some of its time is over");
    let take = || C_TRY_LOOT_DROPITEM {
        GameId: mote.GameId,
    };
    boris.send(take()).await;
    let answers = boris.frames_so_far().await;
    assert!(all::<S_LOOT_DROPITEM>(&answers).is_empty());

    alice.send(take()).await;
    assert!(alice.receive_next::<S_LOOT_DROPITEM>().await.Success);
    let begun = alice.receive_next::<S_ABNORMALITY_BEGIN>().await;
    assert_eq!(begun.Id, 701_590);
    boris.receive_next::<S_DESPAWN_DROPITEM>().await;
    drop((alice, boris));
    server.await.unwrap();
}

#[tokio::test]
async fn a_cast_that_is_broken_off_makes_no_mote() {
    let (_temp, address, server) = mystic(60.0, 1).await;
    let mut alice = TestClient::connect(address, "first", 1).await;
    charge(&mut alice, VITAE, 100).await;
    while alice.receive_next::<S_ACTION_STAGE>().await.SkillId != (1 << 28) | u64::from(VITAE + 10)
    {
    }
    console(&mut alice, "/@killme".into()).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let frames = alice.frames_so_far().await;
    assert!(all::<S_SPAWN_DROPITEM>(&frames).is_empty());
    drop(alice);
    server.await.unwrap();
}
