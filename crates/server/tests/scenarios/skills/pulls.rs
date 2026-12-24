// SPDX-License-Identifier: AGPL-3.0-only
//! Skills that draw their targets together, with the rates of their pulls raised to certainty.

use super::*;
use crate::duels;

const WARRIOR: i32 = 0;
const LANCER: i32 = 1;
const VALKYRIE: i32 = 12;
/// Where the caster stands, facing along x.
const AT: [f32; 3] = [16_260.0, 1_253.0, -4_410.0];
/// A small monster and a large one, which nothing pulls.
const SMALL: u32 = 0;
const LARGE: u32 = 2;

/// Runs a world with a caster of `class` and monsters of a size at these places around it.
async fn around(
    class: i32,
    monsters: &[(u32, f32, f32)],
    skills: &str,
    abnormalities: &str,
    connections: usize,
) -> (World, TestClient, Vec<u64>) {
    let (mut npcs, mut spawns) = ("header\n".to_string(), "header\n".to_string());
    for (id, (size, x, y)) in (1..).zip(monsters) {
        npcs += &format!(
            "9\t{id}\t31\t1\t100000000\t1\t0\tTarget\t0\t0\t0\t0\t0\t0\t0\t100\t{size}\t0\t0\t0\t{}\t0\t0\t0\t0\t42\n",
            r#"[{"radius":20,"angle":0,"distance":0,"z":0,"height":120}]"#
        );
        spawns += &format!("5\t9\t{id}\t{}\t{}\t{}\n", AT[0] + x, AT[1] + y, AT[2]);
    }
    let world = Setup::new()
        .level(65)
        .sql(&format!("UPDATE characters SET class={class} WHERE id=1"))
        .file("npcs.tsv", npcs)
        .file("spawns.tsv", spawns)
        .file("player_skills.json", skills)
        .file("abnormalities.json", abnormalities)
        .file(
            "reactions.json",
            r#"[{"Npc":true,"Body":42,"Motion":1,"ReactionId":4201,"DurationMs":1500},
                {"Body":10101,"Motion":1,"ReactionId":1010101,"DurationMs":1500}]"#,
        )
        .host(connections)
        .await;
    let mut client = world.alice().await;
    let mut seen = Vec::new();
    for _ in monsters {
        seen.push(client.receive::<S_SPAWN_NPC>().await);
    }
    let found = monsters.iter().map(|(_, x, y)| {
        let here =
            |npc: &&S_SPAWN_NPC| (npc.X - AT[0] - x).abs() < 1.0 && (npc.Y - AT[1] - y).abs() < 1.0;
        seen.iter().find(here).unwrap().GameId
    });
    let found = found.collect();
    (world, client, found)
}

/// Casts `skill` and returns what comes of it within `ms`.
async fn cast(client: &mut TestClient, skill: u32, ms: u64) -> Vec<Vec<u8>> {
    let request = C_START_SKILL {
        SkillId: action(skill),
        X: AT[0],
        Y: AT[1],
        Z: AT[2],
        ..Default::default()
    };
    client.send(request).await;
    frames_within(client, Duration::from_millis(ms)).await
}

/// Whom hits have pushed or pulled, and where to.
fn pulled(frames: &[Vec<u8>]) -> Vec<(u64, f32, f32)> {
    let hits = all::<S_EACH_SKILL_RESULT>(frames).into_iter();
    let mut pulled: Vec<_> = hits
        .filter(|hit| hit.ReactionPush)
        .map(|hit| (hit.Target, hit.ReactionX - AT[0], hit.ReactionY - AT[1]))
        .collect();
    pulled.sort_by_key(|&(id, ..)| id);
    pulled
}

/// Whom the abnormality `id` has reached.
fn afflicted(frames: &[Vec<u8>], id: u32) -> Vec<u64> {
    let begun = all::<S_ABNORMALITY_BEGIN>(frames).into_iter();
    let mut targets: Vec<_> = begun
        .filter(|begun| begun.Id == id)
        .map(|begun| begun.Target)
        .collect();
    targets.sort_unstable();
    targets
}

const HERALD: u32 = 210_120;
const STUNNED: u32 = 10_155_170;
const SPARED: u32 = 10_155_270;

/// Dark Herald's pull, put down 200 units ahead by another skill. It has no power; the stun
/// comes 400 ms after it.
fn herald() -> String {
    format!(
        r#"[{{"TemplateId":10113,"SkillId":10100,"StageDurationsMs":[200],"IsNonDamaging":true,
             "Placements":[{{"SkillId":{HERALD},"DelayMs":0,"Distance":200.0}}]}},
            {{"TemplateId":10113,"SkillId":{HERALD},"LifeMs":400,"Impacts":[{{"DelayMs":0,"Power":0.0,
              "TargetingId":1,"TargetingIndex":0,"Areas":[{{"Radius":200.0,"Atk":0.0,"Reaction":{{
                "BasicRate":100000.0,"BasicBySize":[100000.0,100000.0,0.0],"BasicMotion":1,
                "PvpBasicRate":100000.0,"Push":{{"Pull":true,"Value":300.0,"Speed":500.0,
                  "EndSpeed":100.0}}}}}}]}}],
              "TargetAbnormalities":[
                {{"DelayMs":400,"AbnormalityId":{STUNNED},"After":1,
                  "Landing":{{"Rate":1000.0,"Time":[1.0,1.0,0.0,0.0]}}}},
                {{"DelayMs":400,"AbnormalityId":{SPARED},"After":1,
                  "Landing":{{"Rate":1000.0,"Time":[0.0,0.0,0.0,1.0]}}}}]}}]"#
    )
}

const HERALD_DEBUFFS: &str = r#"[{"Id":10155170,"DurationMs":3000,"Kind":25302,
     "TooltipValues":[{"EffectType":211,"Value":5.0}]},
    {"Id":10155270,"DurationMs":20000,"IsBuff":true,"Kind":1925}]"#;

#[tokio::test]
async fn dark_herald_draws_everybody_around_together_and_stuns_them() {
    let monsters = [
        (SMALL, 200.0, 150.0),
        (SMALL, 80.0, 0.0),
        (LARGE, 200.0, -100.0),
        (SMALL, 200.0, 350.0),
    ];
    let (world, mut client, found) =
        around(VALKYRIE, &monsters, &herald(), HERALD_DEBUFFS, 1).await;
    let frames = cast(&mut client, 10_100, 1_000).await;
    let mut drawn = [found[0], found[1]];
    drawn.sort_unstable();
    // The large one stays, and the last one stands too far away.
    let ends: Vec<_> = pulled(&frames).iter().map(|&(id, ..)| id).collect();
    assert_eq!(ends, drawn);
    for (_, x, y) in pulled(&frames) {
        assert!((x - 200.0).abs() < 1.0 && y.abs() < 1.0, "{x} {y}");
    }
    // Whoever is drawn stays on its feet, so the stun finds it. Large ones have no time for it.
    assert_eq!(afflicted(&frames, STUNNED), drawn);
    assert!(afflicted(&frames, SPARED).is_empty());
    drop(client);
    world.end().await;
}

#[tokio::test]
async fn dark_herald_spares_a_duelist_it_has_drawn_a_moment_ago() {
    let (world, mut alice, _) = around(VALKYRIE, &[], &herald(), HERALD_DEBUFFS, 2).await;
    let mut boris = world.boris().await;
    duels::begin(&mut alice, &mut boris).await;
    let boris_id = player_game_id(2);
    let first = cast(&mut alice, 10_100, 2_500).await;
    assert_eq!(pulled(&first), [(boris_id, 200.0, 0.0)]);
    assert_eq!(afflicted(&first, SPARED), [boris_id]);
    assert!(afflicted(&first, STUNNED).is_empty());
    let second = cast(&mut alice, 10_100, 2_500).await;
    assert!(pulled(&second).is_empty());
    drop((alice, boris));
    world.end().await;
}

#[tokio::test]
async fn binding_sword_draws_whom_it_has_bound() {
    const SWORD: u32 = 340_100;
    const BOUND: u32 = 101_900;
    // The pull reaches farther than the swords, but only the bound follow.
    let skills = format!(
        r#"[{{"TemplateId":10101,"SkillId":{SWORD},"StageDurationsMs":[1200],"TotalAtk":1.0,
             "Impacts":[
               {{"DelayMs":100,"Power":1.0,"TargetingId":3,"TargetingIndex":1,
                 "Areas":[{{"Radius":250.0,"Atk":1.0}}]}},
               {{"DelayMs":600,"Power":0.0,"TargetingId":-1,"TargetingIndex":2,
                 "Areas":[{{"Radius":600.0,"Atk":0.0,"Reaction":{{"MiniRate":100000.0,"MiniMotion":1,
                   "Push":{{"Pull":true,"Relative":true,"Value":50.0,"Speed":1500.0,
                     "EndSpeed":500.0}}}}}}]}}],
             "TargetAbnormalities":[{{"DelayMs":100,"AbnormalityId":{BOUND},
               "Landing":{{"Forced":true}}}}]}}]"#
    );
    let abnormalities = format!(r#"[{{"Id":{BOUND},"DurationMs":5000,"Kind":23001}}]"#);
    let monsters = [(SMALL, 200.0, 0.0), (SMALL, 400.0, 0.0)];
    let (world, mut client, found) = around(WARRIOR, &monsters, &skills, &abnormalities, 1).await;
    let frames = cast(&mut client, SWORD, 1_500).await;
    assert_eq!(afflicted(&frames, BOUND), [found[0]]);
    assert_eq!(pulled(&frames), [(found[0], 50.0, 0.0)]);
    drop(client);
    world.end().await;
}

#[tokio::test]
async fn chained_leash_pulls_the_stunned_to_the_lancer() {
    const LEASH: u32 = 240_100;
    const CHAIN: u32 = 240_121;
    const HELD: u32 = 201_401;
    const JAB: u32 = 10_100;
    let skills = format!(
        r#"[{{"TemplateId":10102,"SkillId":{LEASH},"StageDurationsMs":[200],"IsNonDamaging":true,
             "Placements":[{{"SkillId":{CHAIN},"DelayMs":0,"Distance":0.0}}]}},
            {{"TemplateId":10102,"SkillId":{CHAIN},"LifeMs":5000,"TotalAtk":1.0,"Impacts":[
              {{"DelayMs":300,"Power":1.0,"TargetingId":1,"TargetingIndex":0,
                "Areas":[{{"Radius":375.0,"Atk":1.0}}]}}],
              "TargetAbnormalities":[{{"DelayMs":300,"AbnormalityId":{HELD},
                "Landing":{{"Forced":true}}}}]}},
            {{"TemplateId":10102,"SkillId":{JAB},"StageDurationsMs":[100],"TotalAtk":1.0,"Impacts":[
              {{"DelayMs":0,"Power":1.0,"TargetingId":-1,"Areas":[{{"Radius":60.0,"Atk":1.0}}]}}]}}]"#
    );
    let abnormalities = format!(
        r#"[{{"Id":{HELD},"DurationMs":2000,"Kind":22440,
             "TooltipValues":[{{"EffectType":211,"Value":5.0}}]}}]"#
    );
    let monsters = [(SMALL, 250.0, 100.0), (LARGE, 200.0, -100.0)];
    let (world, mut client, found) = around(LANCER, &monsters, &skills, &abnormalities, 1).await;
    let frames = cast(&mut client, LEASH, 1_000).await;
    // The chain is laid around both, but only one of them follows.
    let laid = all::<S_READY_PULL>(&frames);
    let movable = |id| laid.iter().find(|it| it.Target == id).unwrap().Movable;
    assert_eq!((movable(found[0]), movable(found[1])), (true, false));
    let pulls = all::<S_INSTANT_PULL>(&frames);
    let pull = |id| pulls.iter().find(|it| it.Target == id).unwrap();
    let (small, large) = (pull(found[0]), pull(found[1]));
    assert_eq!((small.Moved, small.X, small.Y), (true, AT[0] + 40.0, AT[1]));
    assert_eq!((large.Moved, large.X), (false, AT[0] + 200.0));
    // It is there for the next strike.
    let jab = cast(&mut client, JAB, 200).await;
    let struck: Vec<_> = all::<S_EACH_SKILL_RESULT>(&jab)
        .iter()
        .map(|hit| hit.Target)
        .collect();
    assert_eq!(struck, [found[0]]);
    drop(client);
    world.end().await;
}

const LEASH: u32 = 90_100;
const LEASHED: u32 = 200_100;

/// Leash with a strike of one target ahead, and the stun that comes with it unless `stuns` is
/// not set.
fn leash(stuns: bool) -> String {
    let stun = if stuns {
        format!(r#","TargetAbnormalities":[{{"DelayMs":500,"AbnormalityId":{LEASHED}}}]"#)
    } else {
        String::new()
    };
    format!(
        r#"[{{"TemplateId":10102,"SkillId":{LEASH},"StageDurationsMs":[1500],"Impacts":[
             {{"DelayMs":500,"Power":1.0,"TargetingId":1,"TargetingIndex":0,
               "Areas":[{{"Radius":450.0,"Angle":20.0,"Atk":1.0,"MaxTargets":1}}]}}]{stun}}}]"#
    )
}

#[tokio::test]
async fn leash_drags_whom_it_stuns_unless_it_is_large() {
    for (size, stuns, moved) in [
        (SMALL, true, true),
        (LARGE, true, false),
        (SMALL, false, false),
    ] {
        let stun = format!(
            r#"[{{"Id":{LEASHED},"DurationMs":3000,"TooltipValues":[{{"EffectType":211,"Value":5.0}}]}}]"#
        );
        let (world, mut client, found) =
            around(LANCER, &[(size, 400.0, 0.0)], &leash(stuns), &stun, 1).await;
        let early = cast(&mut client, LEASH, 850).await;
        assert!(all::<S_INSTANT_PULL>(&early).is_empty());
        let frames = frames_within(&mut client, Duration::from_millis(200)).await;
        let pulls = all::<S_INSTANT_PULL>(&frames);
        assert_eq!(pulls.len(), 1);
        let pull = &pulls[0];
        assert_eq!(
            (pull.Projectile, pull.Target),
            (player_game_id(1), found[0])
        );
        assert_eq!(
            (pull.Moved, pull.Captures),
            (moved, false),
            "{size} {stuns}"
        );
        // Whoever is not stunned comes by itself, but not that far yet.
        let ahead = pull.X - AT[0];
        assert!(
            if moved {
                (ahead - 40.0).abs() < 1.0
            } else {
                ahead > 200.0
            },
            "{ahead}"
        );
        drop(client);
        world.end().await;
    }
}

#[tokio::test]
async fn cable_step_takes_the_reaper_to_its_target() {
    const REAPER: i32 = 8;
    const STEP: u32 = 200_100;
    let skills = format!(
        r#"[{{"TemplateId":10109,"SkillId":{STEP},"StageDurationsMs":[1500],"Impacts":[
             {{"DelayMs":636,"Power":1.0,"TargetingId":1,"TargetingIndex":0,
               "Areas":[{{"Radius":450.0,"Angle":20.0,"Atk":1.0,"MaxTargets":1}}]}}]}}]"#
    );
    // The client wants to land just before the target, or far beyond it.
    for (dest, lands) in [(360.0, true), (1_000.0, false)] {
        let (world, mut client, found) =
            around(REAPER, &[(SMALL, 400.0, 0.0)], &skills, "[]", 1).await;
        let request = C_START_SKILL {
            SkillId: action(STEP),
            X: AT[0],
            Y: AT[1],
            Z: AT[2],
            DestX: AT[0] + dest,
            DestY: AT[1],
            DestZ: AT[2],
            ..Default::default()
        };
        client.send(request).await;
        let frames = frames_within(&mut client, Duration::from_millis(2_000)).await;
        let flights = all::<S_START_INVERSE_CAPTURE>(&frames);
        let end = &all::<S_ACTION_END>(&frames)[0];
        if lands {
            assert_eq!(flights.len(), 1);
            let flight = &flights[0];
            assert_eq!(
                (flight.Caster, flight.Target),
                (player_game_id(1), found[0])
            );
            assert!(flight.Success && (flight.X - AT[0] - dest).abs() < 1.0);
            assert!(
                (end.X - AT[0] - dest).abs() < 1.0,
                "it ends where it has landed"
            );
        } else {
            assert!(flights.is_empty());
            assert!((end.X - AT[0]).abs() < 1.0);
        }
        drop(client);
        world.end().await;
    }
}

#[tokio::test]
async fn leash_drags_a_duelist_and_its_server_knows_where_to() {
    let stun = format!(
        r#"[{{"Id":{LEASHED},"DurationMs":3000,"TooltipValues":[{{"EffectType":211,"Value":5.0}}]}}]"#
    );
    let world = Setup::new()
        .level(65)
        .sql("UPDATE characters SET class=1 WHERE id=1; UPDATE characters SET x=16460 WHERE id=2")
        .file("player_skills.json", leash(true))
        .file("abnormalities.json", stun)
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    duels::begin(&mut alice, &mut boris).await;
    cast(&mut alice, LEASH, 1_100).await;
    let seen = frames_within(&mut boris, Duration::from_millis(100)).await;
    let pulls = all::<S_INSTANT_PULL>(&seen);
    assert_eq!(pulls.len(), 1);
    assert_eq!((pulls[0].Target, pulls[0].Moved), (player_game_id(2), true));
    assert_eq!(pulls[0].Skill, u64::MAX);
    assert!((pulls[0].X - AT[0] - 40.0).abs() < 1.0);
    // Boris logs out where they have been drawn to.
    drop((alice, boris));
    tokio::time::sleep(Duration::from_secs(20)).await;
    let place = "SELECT x FROM characters WHERE id=2";
    let x: f32 = world.sql.query_row(place, [], |row| row.get(0)).unwrap();
    assert!((x - AT[0] - 40.0).abs() < 1.0, "{}", x - AT[0]);
    world.end().await;
}

#[tokio::test]
async fn divine_intervention_fetches_an_ally() {
    const PRIEST: i32 = 6;
    const LOCK: u32 = 410_100;
    const FETCH: u32 = 410_110;
    let gift = |delay: u32, id: u32| {
        format!(
            r#"{{"TargetingId":1,"DelayMs":{delay},"Side":"Allies","OthersOnly":true,"Locked":true,
                "Area":{{"Radius":600.0,"MaxTargets":1}},"Abnormalities":[{id}]}}"#
        )
    };
    let skills = format!(
        r#"[{{"TemplateId":10107,"SkillId":{LOCK},"SparesEnemies":true,"LocksOn":true,
             "NextSkillId":{FETCH},"AttackRange":600.0,"StageDurationsMs":[5000]}},
            {{"TemplateId":10107,"SkillId":{FETCH},"SparesEnemies":true,"AttackRange":600.0,
             "StageDurationsMs":[1066],"Friendly":[{},{}]}}]"#,
        gift(250, 802_000),
        gift(460, 802_001)
    );
    let held = r#"[{"Id":802000,"DurationMs":1300,"IsBuff":true,"Kind":22402,"Level":1,
          "TooltipValues":[{"EffectType":211,"Value":8.0}]},
        {"Id":802001,"DurationMs":2500,"IsBuff":true,"Kind":22402,"Level":2}]"#;
    let world = Setup::new()
        .level(65)
        .sql(&format!(
            "UPDATE characters SET class={PRIEST} WHERE id=1; UPDATE characters SET x=16660 WHERE id=2"
        ))
        .file("player_skills.json", skills)
        .file("abnormalities.json", held)
        .host(2)
        .await;
    let (mut alice, mut boris) = (world.alice().await, world.boris().await);
    cast(&mut alice, LOCK, 100).await;
    let boris_id = player_game_id(2);
    alice
        .send(C_CAN_LOCKON_TARGET {
            Target: boris_id,
            SkillId: action(LOCK),
            ..Default::default()
        })
        .await;
    assert!(alice.receive_next::<S_CAN_LOCKON_TARGET>().await.Success);
    alice
        .send(C_START_TARGETED_SKILL {
            SkillId: action(FETCH),
            X: AT[0],
            Y: AT[1],
            Z: AT[2],
            Targets: vec![TargetedSkillTarget {
                GameId: boris_id,
                ..Default::default()
            }],
            ..Default::default()
        })
        .await;
    let seen = frames_within(&mut boris, Duration::from_millis(700)).await;
    let pulls = all::<S_INSTANT_PULL>(&seen);
    assert_eq!(pulls.len(), 1, "{}", seen.len());
    assert_eq!(
        (pulls[0].Projectile, pulls[0].Moved),
        (player_game_id(1), true)
    );
    assert!((pulls[0].X - AT[0] - 40.0).abs() < 1.0);
    assert_eq!(afflicted(&seen, 802_001), [boris_id]);
    drop((alice, boris));
    world.end().await;
}
