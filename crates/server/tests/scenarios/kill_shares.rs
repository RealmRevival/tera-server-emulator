// SPDX-License-Identifier: AGPL-3.0-only
//! What the kill of a monster gives, by the levels and places of those who share it.
use super::*;

/// A monster of level 20 with 1,000 experience, which any blow kills.
fn hunt() -> Setup {
    Setup::new()
        .file(
            "player_skills.json",
            r#"[{"TemplateId":10101,"SkillId":10100,"AttackRange":300.0,"AttackAngle":360.0,
                 "DamageMultiplier":1.0,"StageDurationsMs":[100]}]"#,
        )
        .file(
            "gameplay.json",
            r#"{"Npcs":[{"Npc":{"HuntingZoneId":9,"TemplateId":502},"Name":"Prey","Level":20,
                "MaxHp":1,"Exp":1000,
                "Spawns":[{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}]}]}"#,
        )
}

/// Kills the monster and returns all that came of it.
async fn kill(client: &mut TestClient) -> Vec<Vec<u8>> {
    let mut frames = client.frames_so_far().await;
    let blow = C_START_SKILL {
        SkillId: action(10100),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    client.send(blow).await;
    while !all::<S_DESPAWN_NPC>(&frames)
        .iter()
        .any(|gone| gone.Type == 5)
    {
        frames.push(client.read().await);
    }
    frames.extend(client.frames_so_far().await);
    frames
}

/// A monster that two fresh characters need several blows for, with forty things to find.
fn quarry() -> Setup {
    let loot = |item: i32| {
        format!(r#"{{"ItemId":{item},"MinAmount":1,"MaxAmount":1,"ChanceBasisPoints":10000}}"#)
    };
    let loot: Vec<String> = (700..740).map(loot).collect();
    let npc = format!(
        r#"{{"Npcs":[{{"Npc":{{"HuntingZoneId":9,"TemplateId":502}},"Name":"Quarry","Level":20,
            "MaxHp":{QUARRY_HP},"Exp":100000,"Loot":[{}],
            "Spawns":[{{"ZoneId":5,"X":16280.0,"Y":1253.0,"Z":-4410.0}}]}}]}}"#,
        loot.join(",")
    );
    hunt().file("gameplay.json", npc).level(20)
}

const QUARRY_HP: i64 = 10_000;

/// `client`, player `id`, strikes once. Returns the HP it took.
async fn strike(client: &mut TestClient, id: i32) -> (i64, Vec<Vec<u8>>) {
    client.frames_so_far().await;
    let blow = C_START_SKILL {
        SkillId: action(10100),
        X: 16260.0,
        Y: 1253.0,
        Z: -4410.0,
        DestX: 16280.0,
        DestY: 1253.0,
        DestZ: -4410.0,
        ..Default::default()
    };
    client.send(blow).await;
    let mut frames = Vec::new();
    loop {
        let frame = client.read().await;
        let ended = field_u16(&frame, 2).unwrap() == opcode::S_ACTION_END
            && S_ACTION_END::decode(&frame).unwrap().GameId == player_game_id(id);
        frames.push(frame);
        if ended {
            break;
        }
    }
    frames.extend(client.frames_so_far().await);
    let hits = all::<S_EACH_SKILL_RESULT>(&frames);
    let own = hits.iter().filter(|hit| hit.Source == player_game_id(id));
    (own.map(|hit| hit.Value).sum(), frames)
}

fn is_over(frames: &[Vec<u8>]) -> bool {
    all::<S_DESPAWN_NPC>(frames)
        .iter()
        .any(|gone| gone.Type == 5)
}

/// Boris strikes the monster first and Alice, a stranger, kills it. Meanwhile Boris may leave.
/// Returns what Boris took, and what Alice and Boris saw of the death.
async fn stolen(leaves: bool) -> (i64, Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let world = quarry()
        .sql("UPDATE characters SET level=20;")
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    let (first, _) = strike(&mut boris, 2).await;
    assert!(first > 0 && first < QUARRY_HP, "{first}");
    let mut boris = if leaves {
        drop(boris);
        alice.receive_next::<S_DESPAWN_USER>().await;
        None
    } else {
        Some(boris)
    };
    let mut frames = Vec::new();
    while !is_over(&frames) {
        frames = strike(&mut alice, 1).await.1;
    }
    let other = match &mut boris {
        Some(boris) => boris.frames_after(&mut alice).await,
        None => Vec::new(),
    };
    drop((alice, boris));
    world.end().await;
    (first, frames, other)
}

#[tokio::test]
async fn whoever_strikes_first_owns_the_kill_of_a_stranger() {
    let (dealt, alice, boris) = stolen(false).await;
    assert_eq!(gained(&alice), None);
    assert_eq!(gained(&boris), Some(100_000 * dealt / QUARRY_HP));
    let drops = all::<S_SPAWN_DROPITEM>(&boris);
    assert!(!drops.is_empty() && drops.len() < 40, "{}", drops.len());
    for drop in drops {
        let owners: Vec<u32> = drop.Owners.iter().map(|owner| owner.PlayerId).collect();
        assert_eq!((owners, drop.OwnerName.as_str()), (vec![2], "Boris"));
    }
}

#[tokio::test]
async fn the_next_follows_an_owner_who_has_left() {
    let (dealt, alice, _) = stolen(true).await;
    let rest = QUARRY_HP - dealt;
    assert_eq!(gained(&alice), Some(100_000 * rest / QUARRY_HP));
    let drops = all::<S_SPAWN_DROPITEM>(&alice);
    assert!(!drops.is_empty());
    assert!(drops.iter().all(|drop| drop.Owners[0].PlayerId == 1));
}

/// The experience in `frames`, if any came.
fn gained(frames: &[Vec<u8>]) -> Option<i64> {
    let news: Vec<S_PLAYER_CHANGE_EXP> = all(frames);
    news.last().map(|news| news.GainedTotalExp)
}

#[tokio::test]
async fn monsters_far_below_give_no_experience() {
    for (level, wanted) in [
        (19, Some(1000)),
        (23, Some(1000)),
        (24, Some(900)),
        (26, Some(700)),
        (27, None),
        (70, None),
    ] {
        let world = hunt().level(level).host(1).await;
        let mut alice = world.alice().await;
        assert_eq!(gained(&kill(&mut alice).await), wanted, "level {level}");
        drop(alice);
        world.end().await;
    }
}

/// Alice kills the monster beside Boris, both at the given level and Boris so far away. Returns
/// what each of them gains.
async fn together(alice: i32, boris: i32, away: f32) -> [Option<i64>; 2] {
    let place = format!(
        "UPDATE characters SET level={alice} WHERE id=1;
         UPDATE characters SET level={boris}, x=x+{away} WHERE id=2;"
    );
    let world = hunt().sql(&place).host(2).await;
    let (mut first, mut second) = (world.alice().await, world.boris().await);
    form_party(&mut first, &mut second, "Boris").await;
    let own = gained(&kill(&mut first).await);
    let other = gained(&second.frames_so_far().await);
    drop((first, second));
    world.end().await;
    [own, other]
}

#[tokio::test]
async fn a_party_shares_by_level_and_place() {
    // Half of it each and a fifth on top.
    assert_eq!(together(20, 20, 0.0).await, [Some(600), Some(600)]);
    // Eight levels below the highest keep two fifths of their part. The highest is two above the
    // monster, which costs nobody anything.
    assert_eq!(together(22, 14, 0.0).await, [Some(600), Some(240)]);
    // The highest level decides for all, whoever strikes.
    assert_eq!(together(20, 60, 0.0).await, [None, None]);
    // Who is too far away has no part in it and spoils nothing.
    assert_eq!(together(20, 60, 3_100.0).await, [Some(1000), None]);
}
