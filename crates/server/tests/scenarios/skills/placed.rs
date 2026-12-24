// SPDX-License-Identifier: AGPL-3.0-only
//! Projectiles a skill puts down, repeated targetings and rules around landed hits.

use super::*;
use tokio::time::Instant;

const MOB: &str = "huntingZoneId\ttemplateId\tshapeId\tlevel\tmaxHp\tscale\tvillager\tname\n\
     827\t5017\t300930\t2\t500000\t1.0\t0\tGhilliedhu\n";

/// Runs `play` against one mob `distance` units ahead, with these skills and abnormalities.
pub(super) async fn with_mob<F: Future<Output = ()>>(
    class: i32,
    distance: f32,
    (skills, abnormalities): (&str, &str),
    play: impl FnOnce(TestClient, u64) -> F,
) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("test.db");
    let db = test_store(&path);
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute("UPDATE characters SET class=?1 WHERE id=1", [class])
        .unwrap();
    put(&temp, "npcs.tsv", MOB);
    put(
        &temp,
        "spawns.tsv",
        format!(
            "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n5\t827\t5017\t{}\t1253.0\t-4410.0\n",
            16_260.0 + distance
        ),
    );
    put(&temp, "player_skills.json", skills);
    put(&temp, "abnormalities.json", abnormalities);
    let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
    let (address, server) = host_test_world(db, catalog, None, 1).await;
    let mut client = TestClient::connect(address, "first", 1).await;
    let mob = client.receive::<S_SPAWN_NPC>().await.GameId;
    play(client, mob).await;
    server.await.unwrap();
}

pub(super) fn cast(skill: u64) -> C_START_SKILL {
    C_START_SKILL {
        SkillId: (1 << 28) | skill,
        X: 16_260.0,
        Y: 1_253.0,
        Z: -4_410.0,
        DestX: 16_330.0,
        DestY: 1_253.0,
        DestZ: -4_410.0,
        ..Default::default()
    }
}

/// Everything until the frame `P`, that one included.
pub(super) async fn until<P: Packet>(client: &mut TestClient) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    loop {
        frames.push(client.read().await);
        if field_u16(frames.last().unwrap(), 2).unwrap() == P::OPCODE {
            return frames;
        }
    }
}

pub(super) fn decoded<P: Packet>(frames: &[Vec<u8>]) -> Vec<P> {
    frames
        .iter()
        .filter(|frame| field_u16(frame, 2).unwrap() == P::OPCODE)
        .map(|frame| P::decode(frame).unwrap())
        .collect()
}

/// Results of hits on `mob`; it strikes back.
pub(super) fn hits_on(mob: u64, frames: &[Vec<u8>]) -> usize {
    decoded::<S_EACH_SKILL_RESULT>(frames)
        .iter()
        .filter(|hit| hit.Target == mob)
        .count()
}

/// The Archer's trap 90100/90120 with short times. Its debuff always lands: the roll depends on
/// the monster's ID, which changes with the tests that run beside this one.
fn trap(life_ms: u32) -> String {
    format!(
        r#"[
        {{"TemplateId":10106,"SkillId":90100,"AttackRange":10.0,"StageDurationsMs":[300],
          "Placements":[{{"SkillId":90120,"DelayMs":100,"Distance":18.0}}]}},
        {{"TemplateId":10106,"SkillId":90120,"TotalAtk":10.0,"LifeMs":{life_ms},
          "TargetAbnormalities":[{{"DelayMs":0,"AbnormalityId":600400,"SecondHit":true,"Landing":{{"Rate":10.0}}}}],
          "Impacts":[
            {{"DelayMs":500,"IntervalMs":200,"TargetingId":-1,"Power":0.0,
              "Areas":[{{"Radius":30.0,"MaxTargets":1}}]}},
            {{"DelayMs":0,"TargetingId":-1,"TargetingIndex":1,"SecondHit":true,"Power":10.0,
              "Areas":[{{"Radius":250.0,"MaxTargets":10,"Atk":1.0}}]}}]}}]"#
    )
}

const SLOW: &str = r#"[{"Id":600400,"DurationMs":7000,"IsBuff":false}]"#;

#[tokio::test]
async fn a_trap_outlives_the_cast_and_bursts_once_under_a_monster() {
    let skills = trap(60_000);
    with_mob(5, 40.0, (&skills, SLOW), |mut client, mob| async move {
        let asked = Instant::now();
        client.send(cast(90_100)).await;
        let spawned = until::<S_SPAWN_PROJECTILE>(&mut client).await;
        assert!(decoded::<S_EACH_SKILL_RESULT>(&spawned).is_empty());
        let projectile = S_SPAWN_PROJECTILE::decode(spawned.last().unwrap()).unwrap();
        assert_eq!(projectile.SkillId, (1 << 28) | 90_120);
        assert!((projectile.X - 16_278.0).abs() < 1.0, "{}", projectile.X);

        let frames = until::<S_DESPAWN_PROJECTILE>(&mut client).await;
        // Laid after 100 ms, it bursts 500 ms later, long before its 60 s are over.
        assert!(asked.elapsed() >= Duration::from_millis(600));
        assert!(asked.elapsed() < Duration::from_secs(30));
        let hits = decoded::<S_EACH_SKILL_RESULT>(&frames);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].Target, hits[0].SkillId), (mob, (1 << 28) | 90_120));
        assert!(hits[0].Value > 0);
        assert!(
            decoded::<S_ABNORMALITY_BEGIN>(&frames)
                .iter()
                .any(|begin| begin.Target == mob && begin.Id == 600_400)
        );
        let gone = S_DESPAWN_PROJECTILE::decode(frames.last().unwrap()).unwrap();
        assert_eq!((gone.Id, gone.Hit), (projectile.Id, true));
    })
    .await;
}

#[tokio::test]
async fn a_trap_nobody_steps_on_disappears_without_a_burst() {
    let skills = trap(1_000);
    // Inside the burst, but off the trap.
    with_mob(5, 180.0, (&skills, SLOW), |mut client, _| async move {
        client.send(cast(90_100)).await;
        let frames = until::<S_DESPAWN_PROJECTILE>(&mut client).await;
        assert!(decoded::<S_EACH_SKILL_RESULT>(&frames).is_empty());
        let gone = S_DESPAWN_PROJECTILE::decode(frames.last().unwrap()).unwrap();
        assert!(!gone.Hit);
    })
    .await;
}

#[tokio::test]
async fn a_cancelled_cast_lays_no_trap() {
    let skills = r#"[
        {"TemplateId":10106,"SkillId":90100,"StageDurationsMs":[600],"AttackRange":10.0,
         "Placements":[{"SkillId":90120,"DelayMs":400,"Distance":18.0}]},
        {"TemplateId":10106,"SkillId":90120,"LifeMs":300},
        {"TemplateId":10106,"SkillId":11100,"IsNonDamaging":true,"StageDurationsMs":[900]}]"#;
    with_mob(5, 180.0, (skills, "[]"), |mut client, _| async move {
        client.send(cast(90_100)).await;
        client.receive_next::<S_ACTION_STAGE>().await;
        client.send(cast(11_100)).await;
        assert_eq!(client.receive_next::<S_ACTION_END>().await.Type, 4);
        let frames = until::<S_ACTION_END>(&mut client).await;
        assert!(decoded::<S_SPAWN_PROJECTILE>(&frames).is_empty());
    })
    .await;
}

#[tokio::test]
async fn a_rain_of_arrows_keeps_striking_and_hands_over_to_what_follows() {
    // The first projectile only marks the place; the one after it strikes three times.
    let skills = r#"[
        {"TemplateId":10106,"SkillId":50100,"StageDurationsMs":[200],"AttackRange":10.0,
         "Placements":[{"SkillId":50110,"DelayMs":100,"Distance":60.0}]},
        {"TemplateId":10106,"SkillId":50110,"LifeMs":100,
         "Placements":[{"SkillId":50120,"AtEnd":true}]},
        {"TemplateId":10106,"SkillId":50120,"TotalAtk":10.0,"LifeMs":1500,"Impacts":[
            {"DelayMs":0,"IntervalMs":300,"UntilMs":600,"TargetingId":-1,"Power":5.0,
             "Areas":[{"Radius":125.0,"MaxTargets":20,"Atk":0.5}]}]}]"#;
    with_mob(5, 60.0, (skills, "[]"), |mut client, mob| async move {
        client.send(cast(50_100)).await;
        let mark = until::<S_DESPAWN_PROJECTILE>(&mut client).await;
        assert!(decoded::<S_EACH_SKILL_RESULT>(&mark).is_empty());
        assert!(
            S_DESPAWN_PROJECTILE::decode(mark.last().unwrap())
                .unwrap()
                .Followed
        );
        let rain = until::<S_DESPAWN_PROJECTILE>(&mut client).await;
        assert_eq!(decoded::<S_SPAWN_PROJECTILE>(&rain).len(), 1);
        assert_eq!(hits_on(mob, &rain), 3);
    })
    .await;
}

#[tokio::test]
async fn a_snare_arrow_goes_through_everybody_and_goes_off_at_its_end() {
    // 240101 fires an arrow through everybody, 550 units far.
    let skills = r#"[
        {"TemplateId":10106,"SkillId":240101,"StageDurationsMs":[300],"AttackRange":10.0,
         "Launches":[{"SkillId":240120,"Speed":450.0,"Range":550.0,"Radius":60.0,"Distance":15.0,
         "Angle":20.0,"Height":30.0}]},
        {"TemplateId":10106,"SkillId":240120,"TotalAtk":5.0,"LifeMs":3000,"Collides":true,
         "WaitsForShot":true,
         "Impacts":[{"DelayMs":0,"TargetingId":-1,"Power":5.0,
         "Areas":[{"Radius":0.0,"Angle":0.0,"MaxTargets":20,"Atk":1.0}]}],
         "Placements":[{"SkillId":240121,"AtEnd":true}]},
        {"TemplateId":10106,"SkillId":240121,"TotalAtk":10.0,"LifeMs":500,"Collides":true,
         "Impacts":[
            {"DelayMs":0,"TargetingId":-1,"Power":0.0,"Areas":[{"Radius":10.0,"MaxTargets":20}]},
            {"DelayMs":0,"TargetingId":-1,"TargetingIndex":1,"SecondHit":true,"Power":10.0,
             "Areas":[{"Radius":125.0,"MaxTargets":20,"Atk":1.0}]}]}]"#;
    with_mob(5, 150.0, (skills, "[]"), |mut client, mob| async move {
        client.send(cast(240_101)).await;
        let burst = until::<S_DESPAWN_PROJECTILE>(&mut client).await;
        // The arrow itself. Its blast comes 400 units behind the monster.
        assert_eq!(hits_on(mob, &burst), 1);
        let [blast] = &decoded::<S_SPAWN_PROJECTILE>(&burst)[..] else {
            panic!("one blast");
        };
        assert!(blast.X > 16_700.0, "{}", blast.X);
    })
    .await;
}

#[tokio::test]
async fn a_repeating_targeting_strikes_at_each_interval() {
    let skills = |id: i32| {
        format!(
            r#"[{{"TemplateId":10102,"SkillId":10100,"StageDurationsMs":[800],"AttackRange":120.0,
            "TotalAtk":10.0,"Impacts":[
                {{"DelayMs":100,"IntervalMs":100,"UntilMs":400,"TargetingId":{id},"Power":5.0,
                  "Areas":[{{"Radius":120.0,"MaxTargets":20,"Atk":0.5}}]}}]}}]"#
        )
    };
    // One that shares a positive ID still strikes a target once per cast.
    for (id, expected) in [(-1, 4), (1, 1)] {
        let skills = skills(id);
        with_mob(1, 60.0, (&skills, "[]"), |mut client, mob| async move {
            client.send(cast(10_100)).await;
            let frames = until::<S_ACTION_END>(&mut client).await;
            assert_eq!(hits_on(mob, &frames), expected);
        })
        .await;
    }
}

#[tokio::test]
async fn cascade_of_stuns_strikes_twice_only_at_a_target_already_stunned() {
    cascade_of_stuns(Duration::ZERO).await;
}

#[tokio::test]
async fn a_second_strike_is_not_lost_when_the_server_is_late_for_both() {
    // The strike is due after 100 ms and the end of the skill after 400.
    cascade_of_stuns(Duration::from_millis(600)).await;
}

/// Two casts, during each of which the server, on the same thread as the client, stands still
/// for `late`.
async fn cascade_of_stuns(late: Duration) {
    let skills = r#"[{"TemplateId":10101,"SkillId":210100,"StageDurationsMs":[400],
        "AttackRange":120.0,"TotalAtk":10.0,
        "TargetAbnormalities":[{"DelayMs":100,"AbnormalityId":100900,"Landing":{"Rate":10.0}}],
        "Impacts":[
            {"DelayMs":100,"TargetingId":-1,"Power":5.0,
             "Areas":[{"Radius":120.0,"MaxTargets":20,"Atk":0.5}]},
            {"DelayMs":0,"TargetingId":-1,"TargetingIndex":1,"SecondHit":true,"Power":5.0,
             "Areas":[{"Radius":60.0,"MaxTargets":20,"Atk":0.5}]}]}]"#;
    let stun = r#"[{"Id":100900,"DurationMs":10000,"IsBuff":false,
        "TooltipValues":[{"EffectType":211,"Value":5.0}]}]"#;
    with_mob(0, 60.0, (skills, stun), |mut client, mob| async move {
        // The first cast stuns, but only after it struck.
        for expected in [1, 2] {
            client.send(cast(210_100)).await;
            client.receive_next::<S_ACTION_STAGE>().await;
            tokio::time::advance(late).await;
            let frames = until::<S_ACTION_END>(&mut client).await;
            assert_eq!(hits_on(mob, &frames), expected);
        }
    })
    .await;
}

#[tokio::test]
async fn a_cooldown_on_hit_waits_for_the_first_landed_hit() {
    let skills = r#"[{"TemplateId":10109,"SkillId":130140,"StageDurationsMs":[500],
        "CooldownMs":24000,"AttackRange":120.0,"TotalAtk":10.0,"Impacts":[
            {"DelayMs":200,"TargetingId":-1,"Power":5.0,
             "Areas":[{"Radius":120.0,"MaxTargets":20,"Atk":0.5}]}]}]"#;
    for (distance, lands) in [(60.0, true), (900.0, false)] {
        with_mob(8, distance, (skills, "[]"), |mut client, _| async move {
            client.send(cast(130_140)).await;
            let frames = until::<S_ACTION_END>(&mut client).await;
            let order: Vec<_> = frames
                .iter()
                .map(|frame| field_u16(frame, 2).unwrap())
                .filter(|&code| {
                    [S_START_COOLTIME_SKILL::OPCODE, S_EACH_SKILL_RESULT::OPCODE].contains(&code)
                })
                .collect();
            let expected: &[u16] = if lands {
                &[S_EACH_SKILL_RESULT::OPCODE, S_START_COOLTIME_SKILL::OPCODE]
            } else {
                &[]
            };
            assert_eq!(order, expected);
        })
        .await;
    }
}

#[tokio::test]
async fn a_glyph_turns_a_skill_into_another_one() {
    for applied in [true, false] {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.db");
        let db = test_store(&path);
        if applied {
            db.lock().activate_crests(1, &[32_065]).unwrap();
        }
        put(
            &temp,
            "player_skills.json",
            r#"[
            {"TemplateId":10101,"SkillId":90100,"IsNonDamaging":true,"StageDurationsMs":[150],
             "IsConnect":true,"Connections":[{"SkillId":90131,"RequiredCrest":32065}]},
            {"TemplateId":10101,"SkillId":90131,"IsNonDamaging":true,"StageDurationsMs":[150]}]"#,
        );
        put(
            &temp,
            "crests.json",
            r#"[{"Id":32065,"CharacterClass":0,"RequiredLevel":1,"CostPoints":2,"PassivityId":1}]"#,
        );
        let catalog = Arc::new(RuntimeCatalog::from_cache(temp.path()).unwrap());
        let (address, server) = host_test_world(db, catalog, None, 1).await;
        let mut client = TestClient::connect(address, "first", 1).await;
        client.send(cast(90_100)).await;
        let played = client.receive_next::<S_ACTION_STAGE>().await.SkillId;
        assert_eq!(
            played,
            (1 << 28) | if applied { 90_131 } else { 90_100 },
            "applied: {applied}"
        );
        drop(client);
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_bombardment_falls_where_the_gunner_has_aimed() {
    const AIM: u32 = 20_100;
    const FIRE: u32 = 20_101;
    let skills = format!(
        r#"[{{"TemplateId":10110,"SkillId":{AIM},"AttackRange":600.0,"StageDurationsMs":[60000],
             "IsNonDamaging":true,"NextSkillId":{FIRE},"LeadsTo":[{FIRE}]}},
            {{"TemplateId":10110,"SkillId":{FIRE},"StageDurationsMs":[1000],"ShotLeavesMs":0,
             "Impacts":[{{"DelayMs":500,"Power":0.0,"TargetingId":1,
               "Areas":[{{"Radius":500.0,"Atk":0.0}}]}}],
             "Placements":[{{"SkillId":20120,"Distance":0.0,"AtEnd":true}}]}},
            {{"TemplateId":10110,"SkillId":20120,"LifeMs":1000,"TotalAtk":10.0,"Impacts":[
              {{"DelayMs":200,"Power":10.0,"TargetingId":-1,
                "Areas":[{{"Radius":60.0,"Atk":1.0}}]}}]}}]"#
    );
    // The mob stands 500 units ahead.
    with_mob(9, 500.0, (&skills, "[]"), |mut client, mob| async move {
        let fire = |x: f32| C_START_INSTANCE_SKILL {
            SkillId: action(FIRE),
            X: 16_260.0,
            Y: 1_253.0,
            Z: -4_410.0,
            Endpoints: vec![SkillEndpoint {
                X: 16_260.0 + x,
                Y: 1_253.0,
                Z: -4_410.0,
            }],
            ..Default::default()
        };
        // Beside the mob nothing happens to it.
        for (aimed, lands, hits) in [(500.0, 500.0, 1), (300.0, 300.0, 0), (5_000.0, 600.0, 0)] {
            client.send(cast(u64::from(AIM))).await;
            client.receive_next::<S_ACTION_STAGE>().await;
            client.send(fire(aimed)).await;
            let frames = frames_within(&mut client, Duration::from_millis(2_500)).await;
            let volley = &decoded::<S_SPAWN_PROJECTILE>(&frames)[0];
            assert!((volley.X - 16_260.0 - lands).abs() < 1.0, "{}", volley.X);
            assert_eq!(hits_on(mob, &frames), hits, "aimed {aimed}");
        }
        drop(client);
    })
    .await;
}

#[tokio::test]
async fn a_brawler_leaps_to_the_place_it_has_aimed_at_and_pays_once() {
    const AIM: u32 = 30_200;
    const WRATH: u32 = 30_201;
    let skills = format!(
        r#"[{{"TemplateId":10111,"SkillId":{AIM},"AttackRange":600.0,"StageDurationsMs":[30000],
             "IsNonDamaging":true,"MpCost":1000,"NextSkillId":{WRATH},"LeadsTo":[{WRATH}]}},
            {{"TemplateId":10111,"SkillId":{WRATH},"StageDurationsMs":[600,600],"ShotLeavesMs":0,
             "MpCost":1000,"TotalAtk":10.0,"Impacts":[{{"DelayMs":700,"Power":10.0,
               "TargetingId":-1,"Areas":[{{"Radius":100.0,"Atk":1.0}}]}}]}}]"#
    );
    // The mob stands 500 units ahead.
    with_mob(10, 500.0, (&skills, "[]"), |mut client, mob| async move {
        client.send(chat("/@mpfull")).await;
        let full = client.receive_next::<S_PLAYER_CHANGE_MP>().await.Current;
        client.send(cast(u64::from(AIM))).await;
        let request = C_START_INSTANCE_SKILL {
            SkillId: action(WRATH),
            X: 16_260.0,
            Y: 1_253.0,
            Z: -4_410.0,
            Endpoints: vec![SkillEndpoint {
                X: 16_760.0,
                Y: 1_253.0,
                Z: -4_410.0,
            }],
            ..Default::default()
        };
        let aimed = frames_within(&mut client, Duration::from_millis(500)).await;
        assert!(
            decoded::<S_PLAYER_CHANGE_MP>(&aimed).is_empty(),
            "aiming is free"
        );
        client.send(request).await;
        let frames = frames_within(&mut client, Duration::from_millis(1_000)).await;
        let paid = &decoded::<S_PLAYER_CHANGE_MP>(&frames)[0];
        assert_eq!(paid.Current, full - 1_000);
        let own = |stage: &S_ACTION_STAGE| stage.SkillId == action(WRATH);
        let mut stages = decoded::<S_ACTION_STAGE>(&frames);
        stages.retain(own);
        assert_eq!((stages[0].DestX, stages[1].X), (16_760.0, 16_760.0));
        assert_eq!(hits_on(mob, &frames), 1);
        drop(client);
    })
    .await;
}
