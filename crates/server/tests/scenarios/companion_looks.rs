// SPDX-License-Identifier: AGPL-3.0-only
//! A companion that takes the look of another one.
use super::*;

const VOUCHER: u32 = 300;
/// Alice has a pet, two partners and a pet that stays for an hour. Boris has a pet.
const LUNA: u64 = 1;
const RUMI: u64 = 2;
const COCO: u64 = 3;
const GUEST: u64 = 4;
const FOREIGN: u64 = 5;

fn setup() -> Setup {
    let soon = tera_database::computer_time() + 3_600;
    Setup::new()
        .file(
            "item_metadata.json",
            r#"{"equipment":{},"cooldowns":{},"categories":{"300":"service"},
                "max_stacks":{"300":10}}"#,
        )
        .file(
            "companions.json",
            r#"{"Storage":10,"Templates":[
                {"Id":84,"Partner":false,"Npc":{"HuntingZoneId":1023,"TemplateId":84000},"MaxEnergy":100,"Name":"Luna"},
                {"Id":80,"Partner":false,"Npc":{"HuntingZoneId":1023,"TemplateId":84000},"MaxEnergy":100,"Name":"Tom"},
                {"Id":1001,"Partner":true,"Npc":{"HuntingZoneId":1023,"TemplateId":85000},"MaxEnergy":300,"Name":"Rumi"},
                {"Id":1010,"Partner":true,"Npc":{"HuntingZoneId":1023,"TemplateId":85000},"MaxEnergy":300,"Name":"Coco"}]}"#,
        )
        .file(
            "npcs.tsv",
            "header\n\
             1023\t84000\t840\t1\t10\t1\t0\tLuna\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t60\t110\t[]\n\
             1023\t85000\t850\t1\t10\t1\t0\tRumi\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t180\t280\t[]\n",
        )
        .bag(1, &[(100, VOUCHER, 0, 2)])
        .sql(&format!(
            "INSERT INTO owned_companions(id,character_id,template,energy,level,expires_at) VALUES
             ({LUNA},1,84,100,3,0),({RUMI},1,1001,300,1,0),({COCO},1,1010,300,1,0),
             ({GUEST},1,80,100,1,{soon}),({FOREIGN},2,80,100,1,0);"
        ))
}

fn remodel(target: u64, material: u64) -> C_CHANGE_LOOKS_SERVANT {
    C_CHANGE_LOOKS_SERVANT {
        CompanionId: target,
        MaterialId: material,
        VoucherId: 100,
        Voucher: VOUCHER as i32,
    }
}

async fn call(client: &mut TestClient, kind: i32, companion: u64) -> S_REQUEST_SPAWN_SERVANT {
    let request = C_REQUEST_SPAWN_SERVANT {
        ServantId: kind,
        CompanionId: companion,
    };
    let mut frames = all::<S_REQUEST_SPAWN_SERVANT>(&ask(client, request).await);
    frames.pop().expect("a companion")
}

fn done(frames: &[Vec<u8>]) -> bool {
    let answers = all::<S_CHANGE_LOOKS_SERVANT>(frames);
    answers.iter().any(|answer| answer.Success)
}

#[tokio::test]
async fn a_companion_takes_the_look_of_one_that_is_used_up() {
    let world = setup().host(2).await;
    let db = world.db.clone();
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);

    // The window lists what the player has, and which of them stay for a while only.
    let request = C_REQUEST_CHANGE_LOOKS_SERVANT::default();
    let offer = all::<S_REQUEST_CHANGE_LOOKS_SERVANT>(&ask(&mut alice, request).await).remove(0);
    let listed = offer.Servants.iter();
    let listed: Vec<_> = listed
        .map(|one| (one.CompanionId, one.ServantId, one.Timed, one.ChangedLook))
        .collect();
    let expected = [
        (LUNA, 84, false, 0),
        (RUMI, 1001, false, 0),
        (COCO, 1010, false, 0),
        (GUEST, 80, true, 0),
    ];
    assert_eq!(listed, expected);
    assert_eq!((offer.Servants[0].Level, offer.Servants[0].Type), (3, 0));

    // Neither with another item, nor out of someone else's companion, nor of one that is out.
    let other = C_CHANGE_LOOKS_SERVANT {
        Voucher: 301,
        ..remodel(LUNA, RUMI)
    };
    assert!(ask(&mut alice, other).await.is_empty());
    assert!(ask(&mut alice, remodel(LUNA, FOREIGN)).await.is_empty());
    let frames = ask(&mut alice, remodel(LUNA, LUNA)).await;
    assert!(says(&frames, "SMT_CANNOT_CHANGE_LOOKS_SERVANT_SAME_LOOK"));
    call(&mut alice, 1010, COCO).await;
    let frames = ask(&mut alice, remodel(RUMI, COCO)).await;
    assert!(says(&frames, "SMT_CANNOT_SERVANT_DELETE_SPAWNED"));
    assert_eq!(bag(&db, 1), [(VOUCHER, 2)]);
    assert_eq!(db.lock().companions(1, 0).unwrap().len(), 4);

    // The one that is out comes again with its new look, for everybody.
    let frames = ask(&mut alice, remodel(COCO, RUMI)).await;
    assert!(done(&frames));
    let out = all::<S_REQUEST_SPAWN_SERVANT>(&frames).remove(0);
    assert_eq!((out.CompanionId, out.ServantId), (COCO, 1010));
    assert_eq!(out.ChangedLook, 1001);
    let list = all::<S_REQUEST_SERVANT_INFO_LIST>(&frames).remove(0);
    let left = list.Servants.iter();
    let left: Vec<_> = left.map(|one| (one.CompanionId, one.ChangedLook)).collect();
    assert_eq!(left, [(LUNA, 0), (COCO, 1001), (GUEST, 0)]);
    assert_eq!(bag(&db, 1), [(VOUCHER, 1)]);
    loop {
        let seen = boris.receive_next::<S_REQUEST_SPAWN_SERVANT>().await;
        if seen.GameId == out.GameId {
            assert_eq!(seen.ChangedLook, 1001);
            break;
        }
    }
    // The one that was used up is gone, and a second click costs nothing.
    assert!(ask(&mut alice, remodel(COCO, RUMI)).await.is_empty());
    assert_eq!(bag(&db, 1), [(VOUCHER, 1)]);
    drop((alice, boris));
    world.end().await;
}

/// Two clicks at once use up one companion and one voucher.
#[tokio::test]
async fn a_second_click_finds_nothing_left() {
    let world = setup().host(1).await;
    let db = world.db.clone();
    let mut alice = world.alice().await;
    alice.send(remodel(LUNA, RUMI)).await;
    alice.send(remodel(LUNA, RUMI)).await;
    let frames = ask(&mut alice, remodel(COCO, RUMI)).await;
    assert_eq!(all::<S_CHANGE_LOOKS_SERVANT>(&frames).len(), 1);
    assert_eq!(bag(&db, 1), [(VOUCHER, 1)]);
    // The look stays after a new login.
    drop(alice);
    let known = db.lock().companions(1, 0).unwrap();
    let known: Vec<_> = known.iter().map(|one| (one.id as u64, one.look)).collect();
    assert_eq!(known, [(LUNA, 1001), (COCO, 0), (GUEST, 0)]);
    world.end().await;
}
