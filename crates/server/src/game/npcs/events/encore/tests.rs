// SPDX-License-Identifier: AGPL-3.0-only

use super::super::waves::tests::{SPACE, Scene, event, flag, npc, territory};
use super::*;

const FIGHT: &str =
    r#"{"npcState": {"npc": {"huntingZoneId": 88, "templateId": 5000}, "state": "combat"}}"#;
/// An abnormality of the fixture that lasts.
const MARK: u32 = 7_000_085;

fn step(action: &str) -> String {
    format!(r#"{{"action": {action}}}"#)
}

fn at(percent: u32) -> String {
    format!(
        r#"{{"npcHp": {{"npc": {{"huntingZoneId": 88, "templateId": 5000}}, "percent": {percent}.0}}}}"#
    )
}

/// Two devices, in territory 2.
fn two() -> String {
    territory(2, "", &[npc(6000, 100, ""), npc(6000, 200, "")])
}

/// 5000 of territory 1 is back; `begins` runs when his fight does.
fn scene(begins: &str, more: &[String], waves: &[String]) -> (Scene, u64) {
    let mut events = vec![event(FIGHT, begins)];
    events.extend_from_slice(more);
    let mut all = vec![territory(1, "", &[npc(5000, 0, "")])];
    all.extend_from_slice(waves);
    let mut scene = Scene::new(&events, &all);
    scene.spawn(1);
    let id = scene.living(1)[0];
    come_back(&mut scene, id);
    (scene, id)
}

fn come_back(scene: &mut Scene, id: u64) {
    let npc = scene.registry.npcs.get_mut(&id).unwrap();
    (npc.event_territory, npc.event_place) = (None, None);
    npc.comes_for_quest();
}

fn hit(scene: &mut Scene, id: u64, damage: i64) {
    scene.registry.apply_damage(SPACE, id, 1, damage);
    scene.pass(10);
    scene.pass(10);
}

/// The player dies, and the fight ends as in the game.
fn lose(scene: &mut Scene, boss: u64) {
    let hp = |scene: &Scene, hp| scene.players.lock().players.get_mut(&1).unwrap().hp = hp;
    hp(scene, 0);
    let usage = crate::fallbacks::Usage::default();
    for _ in 0..50 {
        scene.registry.tick(&scene.players, &usage, None);
        let fights = |npc: &SpawnedNpc| npc.is_in_encore();
        if !scene.registry.npcs.get(&boss).is_some_and(fights) {
            break;
        }
    }
    hp(scene, 1_000_000);
    scene.pass(10);
}

/// Those of `territory` who belong to the fight, and the others.
fn sides(scene: &Scene, territory: u32) -> (Vec<u64>, Vec<u64>) {
    let encore = |id: &u64| scene.registry.npcs[id].encore.is_some();
    scene.living(territory).into_iter().partition(encore)
}

fn work(scene: &mut Scene) -> Vec<WorkEvent> {
    std::iter::from_fn(|| scene.inbox.1.try_recv().ok()).collect()
}

#[test]
fn a_fight_for_a_quest_has_its_steps_and_leaves_nothing() {
    for dies in [false, true] {
        let timer = step(
            r#"{"timer": {"name": "end", "action": "start", "forward": false, "value": 300}}"#,
        );
        let begins = [step(r#"{"spawn": 3}"#), timer, flag("fights")];
        let (mut scene, boss) = scene(
            &begins.join(","),
            &[
                event(&at(50), &step(r#"{"spawn": 4}"#)),
                event(r#"{"eliminate": 4}"#, &flag("alone")),
                event(&at(0), &flag("over")),
            ],
            &[
                territory(3, "", &[npc(6000, 200, "")]),
                territory(4, "", &[npc(6000, 300, "")]),
            ],
        );
        let half = scene.registry.npcs[&boss].max_hp / 2 + 1;
        hit(&mut scene, boss, half);
        assert_eq!((sides(&scene, 3).0.len(), sides(&scene, 4).0.len()), (1, 1));
        assert!(!scene.flag("fights"), "the dungeon does not know of it");
        // His helper counts for his scripts.
        scene.kill(scene.living(4)[0]);
        scene.pass(10);
        let its = scene.registry.npcs[&boss].layer();
        for name in ["fights", "alone"] {
            assert_eq!(scene.registry.events.flags[&(its, name.to_owned())], 1);
        }
        assert_eq!(scene.registry.events.timers.len(), 1);
        if dies {
            hit(&mut scene, boss, i64::MAX);
        } else {
            lose(&mut scene, boss);
        }
        assert!(scene.living(3).is_empty() && scene.living(4).is_empty());
        let events = &scene.registry.events;
        assert!(events.timers.is_empty() && events.flags.is_empty());
        assert!(events.running.is_empty() && events.encores.is_empty());
        let back = scene.registry.npcs.values().filter(|npc| npc.back);
        let whole: Vec<_> = back.filter(|npc| npc.alive).collect();
        assert_eq!(whole.len(), usize::from(!dies));
        assert!(whole.iter().all(|npc| npc.hp == npc.max_hp));
        scene.pass(400_000);
        assert!(!scene.flag("over"));
    }
}

/// Killed with one blow he has no time for his steps, and they do not come after him.
#[test]
fn nothing_comes_after_a_boss_who_falls_at_once() {
    let steps = [step(r#"{"spawn": 2}"#), flag("half")].join(",");
    let (mut scene, boss) = scene(&flag("fights"), &[event(&at(50), &steps)], &[two()]);
    hit(&mut scene, boss, i64::MAX);
    assert!(scene.living(2).is_empty());
    assert!(scene.registry.events.flags.is_empty());
}

#[test]
fn every_fight_begins_with_its_one_time_steps() {
    let mut first = event(FIGHT, &step(r#"{"spawn": 2}"#));
    first = first.replace(r#""repeat": true"#, r#""repeat": false"#);
    let off = r#"{"eventState": {"groupId": 9, "enabled": false}}"#;
    let (mut scene, mut boss) = scene(&step(off), &[first], &[two()]);
    for _ in 0..2 {
        hit(&mut scene, boss, 1);
        assert_eq!(sides(&scene, 2).0.len(), 2);
        assert_eq!(scene.registry.events.groups.len(), 1);
        lose(&mut scene, boss);
        assert!(scene.living(2).is_empty());
        assert!(scene.registry.events.groups.is_empty());
        let back = scene.registry.npcs.values().find(|npc| npc.back);
        boss = back.unwrap().game_id;
    }
}

/// Lets the fight of `boss` fill territory 2 again.
fn call_again(scene: &mut Scene, boss: u64) {
    let catalog = scene.registry.catalog.clone().unwrap();
    let layer = scene.registry.npcs[&boss].layer();
    let online = scene.players.lock();
    scene.registry.in_layer(layer, |world| {
        world.spawn_territory(&online, &catalog, SPACE, 2);
    });
}

/// The dungeon and the fight fill the same territory, each for itself.
#[test]
fn the_dungeon_clears_its_own_wave() {
    let clear = event(r#"{"eliminate": 2}"#, &flag("cleared"));
    let (mut scene, boss) = scene(&step(r#"{"spawn": 2}"#), &[clear], &[two()]);
    scene.spawn(2);
    let real = scene.living(2);
    scene.kill(real[0]);
    hit(&mut scene, boss, 1);
    let (helpers, left) = sides(&scene, 2);
    assert_eq!((helpers.len(), left), (2, vec![real[1]]));
    // The helpers clear nothing for the dungeon, nor do they hold its territory.
    scene.kill(helpers[0]);
    scene.kill(helpers[1]);
    scene.pass(10);
    assert!(!scene.flag("cleared"));
    scene.kill(real[1]);
    scene.pass(10);
    assert!(scene.flag("cleared"));
    // Nor does a helper who lives hold it.
    scene.clear_flag("cleared");
    scene.spawn(2);
    hit(&mut scene, boss, 1);
    call_again(&mut scene, boss);
    let (helpers, own) = sides(&scene, 2);
    assert_eq!((helpers.len(), own.len()), (2, 2));
    own.iter().for_each(|&id| scene.kill(id));
    scene.pass(10);
    assert!(scene.flag("cleared"));
    // Another spawn step of the dungeon fills all of its places, whoever helps him.
    hit(&mut scene, boss, 1);
    scene.spawn(2);
    assert_eq!(sides(&scene, 2).1.len(), 2);
}

#[test]
fn a_wait_of_the_dungeon_ends_with_its_own_wave_only() {
    let done = flag("done");
    let wave = format!(r#"{{"action": {{"spawn": 2}}, "waitCleared": [2]}}, {done}"#);
    let wave = event(r#"{"flag": "go"}"#, &wave);
    let steps = [step(r#"{"despawn": 2}"#), step(r#"{"spawn": 2}"#)].join(",");
    let (mut scene, boss) = scene(&steps, &[wave], &[two()]);
    scene.registry.set_event_flag(SPACE, "go", 1);
    scene.pass(10);
    let real = scene.living(2);
    hit(&mut scene, boss, 1);
    let (helpers, left) = sides(&scene, 2);
    assert_eq!((helpers.len(), &left), (2, &real));
    assert!(!scene.flag("done"));
    // Helpers who are still there do not hold it up.
    real.iter().for_each(|&id| scene.kill(id));
    scene.pass(10);
    assert!(scene.flag("done") && sides(&scene, 2).0.len() == 2);
}

/// Whatever his scripts say about them.
#[test]
fn he_does_not_touch_the_npcs_of_the_dungeon() {
    for action in [
        r#"{"despawn": 2}"#,
        r#"{"killNpc": {"huntingZoneId": 88, "templateId": 6000}}"#,
        r#"{"killInTerritory": {"territory": 2}}"#,
        r#"{"turnAi": {"territory": 2, "on": false}}"#,
        r#"{"abnormality": {"id": 7000085, "npc": {"huntingZoneId": 88, "templateId": 6000}}}"#,
        r#"{"changePatternList": {"npc": {"huntingZoneId": 88, "templateId": 6000}, "list": 2}}"#,
    ] {
        let clear = event(r#"{"eliminate": 2}"#, &flag("cleared"));
        let (mut scene, boss) = scene(&step(action), &[clear], &[two()]);
        scene.spawn(2);
        let before = scene.living(2);
        hit(&mut scene, boss, 1);
        for blow in [1, i64::MAX] {
            assert_eq!(scene.living(2), before, "{action}");
            for npc in before.iter().map(|id| &scene.registry.npcs[id]) {
                assert!(!npc.ai_off && npc.abnormalities.is_empty(), "{action}");
                assert!(!npc.combat_ai.has_pattern_list(), "{action}");
            }
            hit(&mut scene, boss, blow);
        }
        assert!(!scene.flag("cleared"), "{action}");
    }
}

/// Nor does the dungeon touch him and those he has brought.
#[test]
fn the_dungeon_does_not_touch_his_helpers() {
    let takes = [
        step(r#"{"despawn": 2}"#),
        step(r#"{"killNpc": {"huntingZoneId": 88, "templateId": 6000}}"#),
        step(r#"{"killNpc": {"huntingZoneId": 88, "templateId": 5000}}"#),
    ];
    let takes = event(r#"{"flag": "take"}"#, &takes.join(","));
    let (mut scene, boss) = scene(&step(r#"{"spawn": 2}"#), &[takes], &[two()]);
    hit(&mut scene, boss, 1);
    scene.registry.set_event_flag(SPACE, "take", 1);
    scene.pass(10);
    assert_eq!(sides(&scene, 2).0.len(), 2);
    assert!(scene.registry.npcs[&boss].alive);
}

#[test]
fn a_respawn_of_the_dungeon_is_not_lost() {
    let place = npc(6000, 100, r#", "respawn": {"afterMs": 1000}"#);
    let (mut scene, boss) = scene(&step(r#"{"spawn": 2}"#), &[], &[territory(2, "", &[place])]);
    scene.spawn(2);
    scene.kill(scene.living(2)[0]);
    assert_eq!(scene.registry.events.respawns.len(), 1);
    hit(&mut scene, boss, 1);
    scene.pass(5_000);
    let (helpers, own) = sides(&scene, 2);
    assert_eq!((helpers.len(), own.len()), (1, 1));
    hit(&mut scene, boss, i64::MAX);
    assert_eq!(scene.living(2), own);
}

/// A territory that draws one of several has one for the dungeon and one for the fight.
#[test]
fn a_draw_of_the_dungeon_does_not_see_his_helper() {
    let chance = |x| npc(6000, x, r#", "chance": 0.5"#);
    let draws = territory(2, "", &[chance(100), chance(200)]);
    let (mut scene, boss) = scene(&step(r#"{"spawn": 2}"#), &[], &[draws]);
    hit(&mut scene, boss, 1);
    scene.spawn(2);
    let (helpers, own) = sides(&scene, 2);
    assert_eq!((helpers.len(), own.len()), (1, 1));
}

#[test]
fn his_gauge_is_his_alone_and_ends_with_the_fight() {
    let gauge = |action: &str| {
        step(&format!(
            r#"{{"eventGauge": {{"name": "power", "action": {action}, "ui": true}}}}"#
        ))
    };
    let steps = [gauge(r#""start""#), gauge(r#""plus", "value": 50"#)].join(",");
    let dungeon = gauge(r#""start""#) + "," + &gauge(r#""plus", "value": 20"#);
    let dungeon = event(r#"{"flag": "go"}"#, &dungeon);
    let (mut scene, boss) = scene(&steps, &[dungeon], &[two()]);
    scene.spawn(2);
    let device = scene.living(2)[0];
    scene.registry.set_event_flag(SPACE, "go", 1);
    scene.pass(10);
    let value = |scene: &Scene, id| {
        scene.registry.npcs[&id]
            .combat_ai
            .gauges
            .get("power")
            .copied()
    };
    hit(&mut scene, boss, 1);
    let both = (value(&scene, boss), value(&scene, device));
    assert_eq!(both, (Some(50), Some(20)));
    lose(&mut scene, boss);
    assert_eq!(scene.registry.events.gauges.len(), 1);
    let back = scene.registry.npcs.values().find(|npc| npc.back).unwrap();
    assert!(back.combat_ai.gauges.is_empty());
    assert_eq!(value(&scene, device), Some(20));
}

#[test]
fn the_fight_of_one_ends_though_another_goes_on() {
    let (mut scene, boss) = scene(
        &step(r#"{"spawn": 3}"#),
        &[],
        &[
            territory(2, "", &[npc(6000, 100, "")]),
            territory(3, "", &[npc(6000, 300, "")]),
        ],
    );
    scene.spawn(2);
    let other = scene.living(2)[0];
    come_back(&mut scene, other);
    hit(&mut scene, boss, 1);
    hit(&mut scene, other, 1);
    assert_eq!(scene.living(3).len(), 1);
    hit(&mut scene, boss, i64::MAX);
    assert!(scene.living(3).is_empty());
    assert!(scene.registry.npcs[&other].alive);
}

/// Doors, sounds, the camera, territories and the places of the players are everybody's.
#[test]
fn he_leaves_out_what_belongs_to_everybody() {
    let steps = [
        r#"{"dynamicGeo": 7}"#,
        r#"{"abnormalityTerritory": {"territory": 2, "on": true}}"#,
        r#"{"cameraSet": {"territory": 2, "on": true}}"#,
        r#"{"sound": {"id": 1, "kind": 1, "on": true}}"#,
        r#"{"movePlayers": {"x": 1.0, "y": 2.0, "z": 3.0}}"#,
    ];
    let steps = steps.map(step).join(",");
    for his in [true, false] {
        let mine = flag("harmless");
        let go = event(r#"{"flag": "go"}"#, &steps);
        let begins = if his { &steps } else { &mine };
        let (mut scene, boss) = scene(begins, &[go], &[two()]);
        scene.pass(10);
        scene.registry.geo.put_door(SPACE, 7);
        while scene.inbox.0.try_recv().is_ok() {}
        work(&mut scene);
        if his {
            hit(&mut scene, boss, 1);
        } else {
            scene.registry.set_event_flag(SPACE, "go", 1);
            scene.pass(10);
        }
        let open = scene.registry.geo.open_doors(SPACE).count();
        let areas = scene.registry.events.abnormal_territories.len();
        let moved = work(&mut scene);
        let moved = moved
            .iter()
            .any(|it| matches!(it, WorkEvent::Teleport { .. }));
        let shown = std::iter::from_fn(|| scene.inbox.0.try_recv().ok()).any(|frame| {
            let kind = u16::from_le_bytes([frame[2], frame[3]]);
            [S_DUNGEON_CAMERA_SET::OPCODE, S_PLAY_EVENT_SOUND::OPCODE].contains(&kind)
        });
        // The control: the same steps of the dungeon do all of it.
        assert_eq!((open, areas), if his { (0, 0) } else { (1, 1) });
        assert_eq!((moved, shown), (!his, !his));
    }
}

/// What he gives to players ends with his fight; what the dungeon gives, or gives again, stays.
#[test]
fn an_abnormality_goes_back_to_who_gave_it() {
    let mark = step(r#"{"abnormality": {"id": 7000085}}"#);
    let has = |scene: &Scene| {
        let mut online = scene.players.lock();
        let until = tokio::time::Instant::now() + Duration::from_secs(600);
        let player = online.players.get_mut(&1).unwrap();
        player.abnormalities.insert(MARK, until);
    };
    let ended = |events: &[WorkEvent]| {
        let ends = |it: &&WorkEvent| matches!(it, WorkEvent::EndAbnormality(MARK));
        events.iter().filter(ends).count()
    };
    for (before, meanwhile) in [(false, false), (true, false), (false, true)] {
        let dungeon = event(r#"{"flag": "enter"}"#, &mark);
        let (mut scene, boss) = scene(&mark, &[dungeon], &[]);
        if before {
            has(&scene);
        }
        hit(&mut scene, boss, 1);
        let given = work(&mut scene);
        let lent = |it: &WorkEvent| matches!(it, WorkEvent::TerritoryAbnormality { id: MARK, .. });
        assert_eq!(given.iter().any(lent), !before);
        has(&scene);
        if meanwhile {
            scene.registry.set_event_flag(SPACE, "enter", 1);
            scene.pass(10);
            // It ends as his before it begins as that of the dungeon.
            let events = work(&mut scene);
            let last = events
                .iter()
                .rfind(|it| !matches!(it, WorkEvent::RefreshNpcs));
            assert!(matches!(
                last,
                Some(WorkEvent::Abnormality { id: MARK, .. })
            ));
            assert_eq!(ended(&events), 1);
        }
        hit(&mut scene, boss, i64::MAX);
        let ends = ended(&work(&mut scene));
        assert_eq!(
            ends,
            usize::from(!before && !meanwhile),
            "{before} {meanwhile}"
        );
    }
}

/// A healer who strikes nobody takes part in the fight as well.
#[test]
fn whoever_heals_or_protects_the_fighters_takes_part() {
    for heals in [true, false] {
        let (mut scene, boss) = scene(&flag("fights"), &[], &[]);
        hit(&mut scene, boss, 1);
        if heals {
            scene.registry.record_heal_aggro(SPACE, 2, 1, 100.0);
            // Somebody who has nothing to do with the fight is healed.
            scene.registry.record_heal_aggro(SPACE, 4, 5, 100.0);
        } else {
            scene
                .registry
                .record_support_aggro(SPACE, 2, (1, [0.0; 3]), 100.0);
        }
        let hit = scene.registry.apply_damage(SPACE, boss, 1, i64::MAX);
        assert_eq!(hit.unwrap().tally.hitters, HashSet::from([1, 2]));
    }
}

/// The scene for one whose AI brings the devices of territory 2 (group 4) and calls a device of
/// its own to his side (group 5). The dungeon knows of the end of both.
fn caller() -> (Scene, u64) {
    let ai = r#", "npcCombatAi": [{"npc": {"huntingZoneId": 88, "templateId": 5000}, "flee": null,
        "attacks": [], "spawns": [{"id": 4, "territories": [{"id": 2, "staysOnReset": true}]},
            {"id": 6, "territories": [{"id": 2, "despawnOnOwnerReset": true}]},
            {"id": 5, "members": [{"npc": {"huntingZoneId": 88, "templateId": 6000}, "x": 50.0,
                "y": 0.0, "z": 0.0, "staysOnReset": true}]}]}]"#;
    let fell = r#"{"npcHp": {"npc": {"huntingZoneId": 88, "templateId": 6000}, "percent": 0.0}}"#;
    let events = [
        event(r#"{"eliminate": 2}"#, &flag("cleared")),
        event(fell, &flag("fell")),
    ];
    let waves = [territory(1, "", &[npc(5000, 0, "")]), two()];
    let mut scene = Scene::with(&events, &waves, ai);
    scene.spawn(1);
    let boss = scene.living(1)[0];
    come_back(&mut scene, boss);
    (scene, boss)
}

fn call(scene: &mut Scene, boss: u64, how: &str) {
    let now = scene.now;
    let mut online = scene.players.lock();
    let by_skill = tera_assets::SkillCall {
        at_ms: 0,
        members: Vec::new(),
        territories: vec![2],
    };
    match how {
        "skill" => scene.registry.answer_call(&online, boss, &by_skill, 1, now),
        "work" => scene.registry.queue_summons(&online, boss, 4, now),
        "bound" => scene.registry.queue_summons(&online, boss, 6, now),
        _ => scene.registry.queue_summons(&online, boss, 5, now),
    }
    scene.registry.update_summons(&mut online, now);
}

/// A work of his AI or a skill of his fills a territory that the dungeon holds as well.
#[test]
fn whom_his_works_and_skills_bring_belongs_to_his_fight() {
    for how in ["work", "skill"] {
        for dies in [false, true] {
            let (mut scene, boss) = caller();
            scene.spawn(2);
            let own = scene.living(2);
            scene.kill(own[0]);
            scene.pass(10);
            scene.clear_flag("fell");
            hit(&mut scene, boss, 1);
            call(&mut scene, boss, how);
            let (his, left) = sides(&scene, 2);
            assert_eq!((his.len(), &left[..]), (2, &own[1..]), "{how}");
            // Their death is no matter for the dungeon.
            his.iter().for_each(|&id| scene.kill(id));
            scene.pass(10);
            assert!(!scene.flag("cleared") && !scene.flag("fell"), "{how}");
            let its = scene.registry.npcs[&boss].layer();
            let flags = &scene.registry.events.flags;
            assert_eq!(flags.get(&(its, "cleared".to_owned())), Some(&1), "{how}");
            // They would stay after their own fight, but not after his.
            call(&mut scene, boss, how);
            assert_eq!(sides(&scene, 2).0.len(), 2, "{how}");
            if dies {
                hit(&mut scene, boss, i64::MAX);
            } else {
                lose(&mut scene, boss);
            }
            assert_eq!(scene.living(2), own[1..], "{how} {dies}");
            scene.kill(own[1]);
            scene.pass(10);
            assert!(scene.flag("cleared"), "{how} {dies}");
        }
    }
}

#[test]
fn whom_he_calls_to_his_side_belongs_to_his_fight() {
    for dies in [false, true] {
        let (mut scene, boss) = caller();
        hit(&mut scene, boss, 1);
        call(&mut scene, boss, "side");
        call(&mut scene, boss, "side");
        let there = scene.registry.npcs.values();
        let called = there.filter(|npc| npc.summoner.is_some_and(|by| by.id == boss));
        let called: Vec<u64> = called.map(|npc| npc.game_id).collect();
        assert_eq!(called.len(), 2);
        scene.kill(called[0]);
        scene.pass(10);
        assert!(!scene.flag("fell"));
        if dies {
            hit(&mut scene, boss, i64::MAX);
        } else {
            lose(&mut scene, boss);
        }
        assert!(!scene.registry.npcs.contains_key(&called[1]), "{dies}");
    }
}

/// Who calls for the dungeon gets its own, whoever helps the one that is back.
#[test]
fn a_caller_of_the_dungeon_brings_its_own() {
    let (mut scene, boss) = caller();
    hit(&mut scene, boss, 1);
    call(&mut scene, boss, "work");
    scene.spawn(1);
    let other = scene.living(1)[0];
    assert_ne!(other, boss);
    call(&mut scene, other, "work");
    let (his, own) = sides(&scene, 2);
    assert_eq!((his.len(), own.len()), (2, 2));
    hit(&mut scene, boss, i64::MAX);
    assert_eq!(scene.living(2), own);
}

/// A helper that is dead for good in the dungeon still comes to his fight, also a second time,
/// and gives nothing there.
#[test]
fn he_has_his_helpers_though_they_are_dead_for_good() {
    let place = npc(6000, 100, r#", "respawn": {"afterMs": 1000}"#);
    let waves = [territory(2, "", &[place])];
    let (mut scene, boss) = scene(&step(r#"{"spawn": 2}"#), &[], &waves);
    let device = super::super::tests::DEVICE;
    let spent = &mut scene.registry.events.spent;
    spent.entry(SPACE).or_default().insert(device);
    scene.spawn(2);
    assert!(scene.living(2).is_empty(), "the dungeon has none any more");
    hit(&mut scene, boss, 1);
    let helper = scene.living(2)[0];
    scene.kill(helper);
    scene.pass(5_000);
    assert_eq!(sides(&scene, 2).0.len(), 1);
}

/// Monsters of the same clan call each other only on their own side.
#[test]
fn hatred_is_shared_on_one_side_only() {
    for back in [false, true] {
        let (mut scene, boss) = scene(&flag("fights"), &[], &[two()]);
        scene.spawn(2);
        let device = scene.living(2)[0];
        let rule = tera_datacenter::NpcAggroRule {
            view_radius: 200.0,
            view_angle: 360.0,
            sight_weight: 1.0,
            hate_skill_weight: 1.0,
            hate_skill_categories: Vec::new(),
            big_reaction_weight: 1.0,
            send_stack_rate: 1.0,
            send_stack_rate_first: 1.0,
            receive_rate: 1.0,
            receive_only_in_sight: false,
            clan_name: String::new(),
            clan_distance: 1_000.0,
            party_distance: 0.0,
        };
        for id in [boss, device] {
            let npc = scene.registry.npcs.get_mut(&id).unwrap();
            npc.template.behavior.aggro = Some(rule.clone());
            (npc.back, npc.encore) = (back && id == boss, npc.encore.filter(|_| back));
        }
        let start = Instant::now();
        scene.registry.apply_damage(SPACE, boss, 1, 10);
        let npc = scene.registry.npcs.get_mut(&boss).unwrap();
        assert!(npc.decay_aggro(start).is_none());
        let later = start + Duration::from_secs(2);
        let share = npc.decay_aggro(later).expect("it shares");
        let online = scene.players.lock();
        let npcs = &mut scene.registry.npcs;
        crate::game::npcs::aggro::share_aggro(npcs, &online, vec![share]);
        assert_eq!(npcs[&device].threat.is_empty(), back);
    }
}

/// Whoever leaves with him has not been beaten by the dungeon's reckoning.
#[test]
fn helpers_who_leave_with_him_clear_nothing() {
    let (mut scene, boss) = caller();
    hit(&mut scene, boss, 1);
    call(&mut scene, boss, "bound");
    assert_eq!(sides(&scene, 2).0.len(), 2);
    let killed = scene.registry.apply_damage(SPACE, boss, 1, i64::MAX);
    assert!(killed.unwrap().killed);
    let now = scene.now;
    let players = scene.players.clone();
    scene.registry.update_summons(&mut players.lock(), now);
    assert!(scene.living(2).is_empty());
    scene.pass(10);
    assert!(!scene.flag("cleared"));
}

/// Whom a lost fight has changed for good, as with another AI, is replaced by one who walks the same
/// way as before.
#[test]
fn who_begins_anew_still_walks_its_patrol() {
    let (mut scene, boss) = scene(&flag("fights"), &[], &[]);
    let route = vec![[1.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
    let npc = scene.registry.npcs.get_mut(&boss).unwrap();
    npc.patrol_points = route.clone();
    hit(&mut scene, boss, 1);
    scene.registry.npcs.get_mut(&boss).unwrap().ai_switched = true;
    lose(&mut scene, boss);
    let back = scene.registry.npcs.values().find(|npc| npc.back).unwrap();
    assert!(back.game_id != boss && back.patrol_points == route);
}
