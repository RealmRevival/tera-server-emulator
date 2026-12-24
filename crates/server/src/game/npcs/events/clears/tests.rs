// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::party::CopyId;

/// The NPC whose death clears 9044.
const CLEAR: QuestNpc = QuestNpc {
    hunting_zone_id: 444,
    template_id: 2000,
};

#[test]
fn monsters_of_a_dungeon_stay_dead_unless_they_have_a_time() {
    let npc = |hunting_zone_id, template_id| QuestNpc {
        hunting_zone_id,
        template_id,
    };
    let after = |space, npc| respawn_ms(space, npc, 15_000, || 0.5);
    let copy = |zone, id| WorldSpace::Copy(zone, id);
    for id in [CopyId::matched(1), CopyId::private(2)] {
        assert_eq!(after(copy(9087, id), npc(487, 101)), None);
        assert_eq!(after(copy(9051, id), npc(451, 900)), Some(10_000));
        // A map in the open of which everybody has a copy is no dungeon.
        assert_eq!(after(copy(5, id), npc(5, 1)), Some(15_000));
    }
    // Nor does the one in which everybody meets end.
    assert_eq!(after(WorldSpace::Shared(3031), npc(3031, 1)), Some(15_000));
}

/// A place in which everybody meets never begins anew, so nobody may be lost there for good.
#[test]
fn a_boss_is_dead_for_good_only_in_a_copy() {
    let copy = WorldSpace::Copy(9044, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    for (space, gone) in [(copy, true), (WorldSpace::Shared(9044), false)] {
        registry.note_spent(space, CLEAR);
        assert_eq!(registry.is_spent(space, CLEAR), gone);
    }
}

/// A party comes back once its last member is dead, but not the boss among them.
#[test]
fn a_killed_clear_boss_does_not_come_back_with_its_party() {
    let member = |zone: u16, template: u32, x: i32| {
        format!(
            r#"{{"npc": {{"huntingZoneId": {zone}, "templateId": {template}}}, "x": {x}.0,
                "y": 0.0, "z": 0.0, "party": 1, "respawn": {{"afterMs": 1000, "party": true}}}}"#
        )
    };
    let world = format!(
        r#"{{"dungeonEvents": [], "eventTerritories": [{{"id": 1, "eventOnly": true,
            "npcs": [{}, {}]}}]}}"#,
        member(444, 2000, 0),
        member(444, 2001, 300)
    );
    let catalog = Arc::new(super::super::tests::catalog_with(&world));
    let space = WorldSpace::Copy(9044, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.fill_territory(&catalog, space, 1);
    let mut online = Online::default();
    let now = Instant::now();
    let mut ids: Vec<u64> = registry.npcs.keys().copied().collect();
    ids.sort_by_key(|id| registry.npcs[id].template.key != CLEAR);
    assert_eq!(ids.len(), 2);
    for id in ids {
        registry.kill_npc(&online, id, None, now);
    }
    registry.run_events(&mut online, now + Duration::from_secs(2));
    let back: Vec<_> = registry.npcs.values().map(|npc| npc.template.key).collect();
    assert_eq!(back.len(), 1);
    assert!(back[0] != CLEAR);
}

/// A quest asks in its second task for monsters that its player has killed on the way there: one
/// that stands there by itself, and one of a territory.
#[test]
fn a_task_brings_its_monsters_back_once() {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write("teleports.json", "[]");
    write("work_objects.json", "[]");
    write(
        "npcs.tsv",
        "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
         444\t2000\t51\t5\t4000\t1\t0\tClear boss\n\
         444\t2001\t51\t5\t4000\t1\t0\tGuard\n\
         444\t2002\t51\t5\t4000\t1\t0\tOther\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         9044\t444\t2001\t0\t0\t0\n9044\t444\t2002\t50\t0\t0\n",
    );
    let hunt = |id: i32, template: u32| {
        format!(
            r#"{{"Id":{id},"Kind":2,"Objectives":[{{"Targets":[
                {{"HuntingZoneId":444,"TemplateId":{template}}}],"RequiredCount":1}}]}}"#
        )
    };
    let quest = format!(
        r#"[{{"QuestId":700,"IsMission":false,"Title":"Hunt","Tasks":[{},{},{}]}}]"#,
        hunt(1, 2002),
        hunt(2, 2001),
        hunt(3, 2000)
    );
    write("quests.json", &quest);
    let mut catalog = tera_datacenter::RuntimeCatalog::from_cache(temp.path()).unwrap();
    let row = |template: u32, x: i32| {
        format!(
            r#"{{"npc": {{"huntingZoneId": 444, "templateId": {template}}}, "x": {x}.0, "y": 0.0,
                "z": 0.0}}"#
        )
    };
    // His death takes away whoever belongs to his territory, and ends the dungeon.
    let world = format!(
        r#"{{"dungeonEvents": [{{"zoneId": 9044, "repeat": true,
                "trigger": {{"npcHp": {{"npc": {{"huntingZoneId": 444, "templateId": 2000}},
                    "percent": 0.0}}}},
                "tasks": [{{"action": {{"despawn": 1}}}},
                    {{"action": {{"flag": {{"name": "over", "value": 1}}}}}}]}}],
            "eventTerritories": [{{"id": 1, "eventOnly": true, "npcs": [{}, {}]}}]}}"#,
        row(2001, 300),
        row(2000, 600)
    );
    catalog.apply_world_content(&world).unwrap();
    let catalog = Arc::new(catalog);
    let space = WorldSpace::Copy(9044, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, &catalog);
    registry.fill_territory(&catalog, space, 1);
    let players = crate::online::Players::default();
    let usage = crate::fallbacks::Usage::default();
    let kill_all = |registry: &mut NpcRegistry, now| {
        let ids: Vec<u64> = registry.npcs.values().map(|npc| npc.game_id).collect();
        for id in ids {
            registry.kill_npc(&players.lock(), id, None, now);
        }
    };
    // Who is there once everybody has come who is on the way.
    let back = |registry: &mut NpcRegistry| {
        let soon = Instant::now() + BACK_AFTER;
        for npc in registry.npcs.values_mut() {
            if let Some(at) = &mut npc.respawn_at {
                assert!(
                    *at <= soon && *at + Duration::from_secs(1) > soon,
                    "not at once"
                );
                *at = Instant::now();
            }
        }
        for _ in 0..2 {
            registry.tick(&players, &usage, None);
        }
        let back = registry.npcs.values().filter(|npc| npc.alive);
        let mut back: Vec<_> = back
            .map(|npc| (npc.template.key.template_id, npc.back))
            .collect();
        back.sort_unstable();
        back
    };
    let over = |registry: &mut NpcRegistry| {
        let flag = (Layer::from(space), "over".to_owned());
        registry.events.flags.remove(&flag).is_some()
    };
    let guard = QuestNpc {
        hunting_zone_id: 444,
        template_id: 2001,
    };
    // The player is at this task, or at none, and has reached none of its goals.
    let at = |registry: &mut NpcRegistry, player: i32, task: Option<i32>| {
        let steps: Vec<_> = task.iter().map(|&task| (700, task)).collect();
        registry.quest_progress(space, player, &steps);
        let quest = catalog.quest(700).unwrap();
        let goals = task.and_then(|task| quest.task(task)).into_iter();
        let goals = goals.flat_map(|task| task.target_npcs().map(|npc| (700, task.id, npc)));
        registry.renew_monsters(space, player, &goals.collect::<Vec<_>>());
    };
    assert_eq!(registry.npcs.len(), 4);
    at(&mut registry, 1, Some(1));
    kill_all(&mut registry, Instant::now());
    assert!(back(&mut registry).is_empty());
    assert!(over(&mut registry));
    at(&mut registry, 1, Some(2));
    assert_eq!(back(&mut registry), [(2001, true), (2001, true)]);
    // It belongs to no territory, so no step of a script counts it or adds one.
    registry.fill_territory(&catalog, space, 1);
    assert_eq!(back(&mut registry).len(), 3);
    kill_all(&mut registry, Instant::now());
    // As long as the task needs more of them they come again.
    at(&mut registry, 1, Some(2));
    assert_eq!(back(&mut registry).len(), 3);
    kill_all(&mut registry, Instant::now());
    registry.note_done(space, 1, guard, &[(700, 2)]);
    // Then nobody calls them: neither by a way outside nor with the quest given up and taken.
    registry.forget_player(1);
    at(&mut registry, 1, None);
    at(&mut registry, 1, Some(2));
    at(&mut registry, 1, Some(2));
    assert!(back(&mut registry).is_empty());
    // Somebody else on the same task has them too: those who are dead now.
    at(&mut registry, 2, Some(2));
    assert_eq!(back(&mut registry).len(), 3);
    kill_all(&mut registry, Instant::now());

    // This dungeon is free, so its boss comes for the task that asks for him, though his own death
    // had taken his territory away. His second one ends nothing.
    assert!(!over(&mut registry));
    at(&mut registry, 1, Some(3));
    assert_eq!(back(&mut registry), [(2000, true)]);
    assert!(registry.is_spent(space, CLEAR), "no script brings another");
    kill_all(&mut registry, Instant::now());
    assert!(back(&mut registry).is_empty());
    assert!(!over(&mut registry));
    registry.note_done(space, 1, CLEAR, &[(700, 3)]);
    at(&mut registry, 1, None);
    at(&mut registry, 1, Some(3));
    assert!(back(&mut registry).is_empty());
}

/// An object that still casts its last skill is dead already: whoever needs it is not told that
/// there is none.
#[test]
fn a_dying_object_can_be_asked_for() {
    let world = r#"{"dungeonEvents": [], "eventTerritories": [{"id": 1, "eventOnly": true, "npcs": [
        {"npc": {"huntingZoneId": 88, "templateId": 5000}, "x": 0.0, "y": 0.0, "z": 0.0}]}]}"#;
    let catalog = Arc::new(super::super::tests::catalog_with(world));
    let space = WorldSpace::Copy(9044, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.fill_territory(&catalog, space, 1);
    let id = *registry.npcs.keys().next().unwrap();
    let object = registry.npcs.get_mut(&id).unwrap();
    object.death_skill = Some(object.attack_skills[0].skill_id);
    registry.kill_npc(&Online::default(), id, None, Instant::now());
    assert!(registry.npcs[&id].last_act.is_some());
    assert_eq!(registry.events.fallen[&space].len(), 1);
}

/// The script of its death takes away the time after which it would come back by itself.
#[test]
fn whom_a_script_keeps_from_coming_back_can_be_asked_for() {
    let world = r#"{"dungeonEvents": [], "eventTerritories": [{"id": 1, "eventOnly": true, "npcs": [
        {"npc": {"huntingZoneId": 444, "templateId": 2001}, "x": 0.0, "y": 0.0, "z": 0.0,
            "respawn": {"afterMs": 90000}}]}]}"#;
    let catalog = Arc::new(super::super::tests::catalog_with(world));
    let space = WorldSpace::Copy(9044, CopyId::private(1));
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.fill_territory(&catalog, space, 1);
    let guard = registry.npcs.values().next().unwrap();
    let (id, kind) = (guard.game_id, guard.template.key);
    registry.kill_npc(&Online::default(), id, None, Instant::now());
    assert!(registry.awaits(space, kind));
    registry.despawn_territory(&mut Online::default(), &catalog, space, 1);
    assert!(!registry.awaits(space, kind));
    assert_eq!(registry.events.fallen[&space].len(), 1);
    // Once it stands there again nobody has to call it.
    registry.fill_territory(&catalog, space, 1);
    assert!(registry.events.fallen[&space].is_empty());
}

#[test]
fn only_free_dungeons_bring_their_boss_back_for_a_quest() {
    let price = r#"{"Levels":[],"Prices":{"9044":80}}"#;
    let catalog = |prices: Option<&str>| {
        let temp = tempfile::tempdir().unwrap();
        let prices = prices.unwrap_or(r#"{"Levels":[],"Prices":{}}"#);
        std::fs::write(temp.path().join("adventure_coins.json"), prices).unwrap();
        tera_datacenter::RuntimeCatalog::from_cache(temp.path()).unwrap()
    };
    // The end of the main story, Bahaar's Sanctum, and the tower that opens twice a day.
    let [free, paid] = [None, Some(price)].map(|prices| Arc::new(catalog(prices)));
    for dungeon in [3011, 3008, 3009, 9044] {
        assert!(is_free(&free, dungeon), "{dungeon}");
    }
    assert!(!is_free(&free, 9069) && !is_free(&paid, 9044));
    // Nor does a quest that is given up and taken again begin a dungeon anew that has a price.
    let copy = |zone| WorldSpace::Copy(zone, CopyId::private(1));
    for (catalog, space, again) in [
        (&free, copy(3008), true),
        (&free, copy(9069), false),
        (&free, copy(5), true),
    ] {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.quest_progress(space, 1, &[(700, 1)]);
        assert!(!registry.begins_again(space, 1, &[]));
        assert_eq!(registry.begins_again(space, 1, &[(700, 1)]), again);
    }
}

#[test]
fn a_killed_clear_boss_is_not_brought_again() {
    let world = r#"{"dungeonEvents": [{"zoneId": 9044, "trigger": "initialize", "tasks": []}],
        "eventTerritories": [{"id": 1, "eventOnly": true, "npcs": [
            {"npc": {"huntingZoneId": 444, "templateId": 2000}, "x": 0.0, "y": 0.0, "z": 0.0}]}]}"#;
    let catalog = Arc::new(super::super::tests::catalog_with(world));
    for space in [
        WorldSpace::Copy(9044, CopyId::matched(2)),
        WorldSpace::Copy(9044, CopyId::private(1)),
    ] {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        let mut spawned = |killed| {
            registry.npcs.clear();
            if killed {
                registry.note_spent(space, CLEAR);
            }
            registry.fill_territory(&catalog, space, 1);
            registry.npcs.len()
        };
        assert_eq!(spawned(false), 1);
        // Taken away alive, as after a lost fight, it comes back.
        assert_eq!(spawned(false), 1);
        assert_eq!(spawned(true), 0);
        // Nor does one stand up that was there from the start.
        registry.fill_territory(&catalog, WorldSpace::Shared(1), 1);
        let (id, mut boss) = registry.npcs.drain().next().unwrap();
        (boss.space, boss.event_territory) = (space, None);
        let killed = Instant::now();
        boss.die(killed);
        boss.respawn_at = Some(killed);
        registry.npcs.insert(id, boss);
        registry.note_spent(space, CLEAR);
        assert!(registry.npcs.get(&id).unwrap().respawn_at.is_none());
        registry.npcs.clear();
        // The next run has its boss again.
        registry.forget_spaces(|_| true);
        registry.fill_territory(&catalog, space, 1);
        assert_eq!(registry.npcs.len(), 1);
    }
}

/// Everything the scripts of the dungeon know and have done in a copy. What belongs to a fight for a
/// quest is marked.
fn state_of(registry: &NpcRegistry, space: WorldSpace) -> Vec<String> {
    let events = &registry.events;
    let mark = |layer: Layer| if layer.encore.is_some() { "HIS " } else { "" };
    let mut state: Vec<String> = Vec::new();
    for npc in registry
        .npcs
        .within(space)
        .filter(|npc| npc.alive && !npc.back)
    {
        let key = npc.template.key;
        let mut effects: Vec<u32> = npc.abnormalities.iter().map(|&(id, _)| id).collect();
        effects.sort_unstable();
        state.push(format!(
            "{}npc {} {}:{} in {:?}, ai {} {} {}, {effects:?}",
            mark(npc.layer()),
            npc.game_id,
            key.hunting_zone_id,
            key.template_id,
            npc.event_territory,
            !npc.ai_off,
            npc.ai_switched,
            npc.combat_ai.has_pattern_list(),
        ));
    }
    let mut add = |layer: &Layer, what: String| {
        if layer.space == space {
            state.push(format!("{}{what}", mark(*layer)));
        }
    };
    for ((layer, name), value) in &events.flags {
        add(layer, format!("flag {name} {value}"));
    }
    for ((layer, name), timer) in &events.timers {
        add(
            layer,
            format!("timer {name} {} {}", timer.running, timer.forward),
        );
    }
    for ((layer, id), on) in &events.groups {
        add(layer, format!("group {id} {on}"));
    }
    for ((layer, name), gauge) in &events.gauges {
        add(layer, format!("gauge {name} {gauge:?}"));
    }
    for ((layer, id), times) in &events.removals {
        add(layer, format!("removed {id} {times}"));
    }
    for (layer, id) in &events.cleared {
        add(layer, format!("cleared {id}"));
    }
    for run in &events.running {
        add(
            &run.layer,
            format!("running {} {:?}", run.event, run.waits_for),
        );
    }
    for (at, id) in &events.abnormal_territories {
        add(&Layer::from(*at), format!("area {id}"));
    }
    for id in registry.geo.open_doors(space) {
        add(&space.into(), format!("door {id}"));
    }
    state.sort_unstable();
    state
}

/// Whoever a quest asks for in a dungeon and who comes back for it has his fight with the scripts
/// of the dungeon, can be beaten, and leaves nothing of it behind: neither when he dies nor when
/// his players do.
#[test]
#[ignore = "requires a local GF catalog"]
fn nothing_outlives_the_fight_of_one_who_is_back() {
    let path = std::env::var_os("TERA_TEST_CATALOG").expect("TERA_TEST_CATALOG");
    let mut catalog = tera_datacenter::RuntimeCatalog::load(std::path::Path::new(&path)).unwrap();
    catalog.load_embedded_world_content().unwrap();
    let catalog = Arc::new(catalog);
    let mut asked: HashMap<QuestNpc, Vec<(i32, i32)>> = HashMap::new();
    for quest in (1..500_000).filter_map(|id| catalog.quest(id)) {
        for task in quest.tasks() {
            for npc in task.target_npcs() {
                asked
                    .entry(npc)
                    .or_default()
                    .push((quest.quest_id, task.id));
            }
        }
    }
    let mut kinds = Vec::new();
    let mut zones: Vec<i32> = catalog.combat.dungeon_events().zones().collect();
    zones.sort_unstable();
    zones.dedup();
    for zone in zones {
        let space = WorldSpace::Copy(zone, CopyId::private(1));
        let own = catalog.combat.hunting_zones(zone);
        for (&npc, tasks) in asked.iter().filter(|_| is_dungeon(space)) {
            let clears = tera_assets::dungeon_clear(zone, npc.hunting_zone_id, npc.template_id);
            let stays = clears.is_some() || catalog.is_requested(npc);
            let monster = catalog.combat.npc(npc).is_some_and(|it| !it.is_villager);
            let comes = is_free(&catalog, zone) || !stays;
            if monster && own.contains(&npc.hunting_zone_id) && comes {
                kinds.push((zone, npc, tasks[0], clears.map_or(0, |_| tasks.len())));
            }
        }
    }
    kinds.sort_unstable_by_key(|(zone, npc, ..)| (*zone, npc.template_id));
    let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = parking_lot::Mutex::new((0, 0, 0, Vec::new(), Vec::new()));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(&(zone, npc, task, tasks)) =
                    kinds.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    // Alone, and with the dungeon holding every territory he fills as well.
                    let alone = play_return(&catalog, zone, npc, task, &[]);
                    let result = alone.and_then(|brought| {
                        let there = brought.is_some();
                        let Some(brought) = brought.filter(|it| !it.is_empty()) else {
                            return Ok((there, false));
                        };
                        let both = play_return(&catalog, zone, npc, task, &brought);
                        let both = both.map_err(|what| format!("beside the dungeon: {what}"))?;
                        Ok((true, both.is_some()))
                    });
                    let mut all = results.lock();
                    let told =
                        |what| format!("{zone} {}:{} {what}", npc.hunting_zone_id, npc.template_id);
                    match result {
                        Ok((true, both)) => {
                            all.0 += 1;
                            all.1 += tasks;
                            all.2 += usize::from(both);
                        }
                        Ok(_) if tasks > 0 => all.3.push(told("is never there".to_owned())),
                        Ok(_) => all.4.push(told(String::new())),
                        Err(what) => all.3.push(told(what)),
                    }
                }
            });
        }
    });
    let (played, tasks, both, mut wrong, mut left_out) = results.into_inner();
    wrong.sort_unstable();
    left_out.sort_unstable();
    println!("not there, or back by itself: {}", left_out.join(", "));
    println!("{played} kinds, {tasks} tasks for whoever clears a dungeon, {both} beside waves");
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Plays it while the dungeon holds the territories `beside`. Returns those he has filled himself,
/// `None` if nobody of the kind is there or the dungeon does not come to rest.
fn play_return(
    catalog: &Arc<tera_datacenter::RuntimeCatalog>,
    zone: i32,
    kind: QuestNpc,
    task: (i32, i32),
    beside: &[u32],
) -> Result<Option<Vec<u32>>, String> {
    let copy = CopyId::private(1);
    let space = WorldSpace::Copy(zone, copy);
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(catalog.clone());
    registry.ensure_space(space, catalog);
    let (mailbox, _frames) = tokio::sync::mpsc::channel(1);
    let (work, _work) = tokio::sync::mpsc::channel(1);
    let players = crate::online::Players::default();
    let mut hero = super::super::tests::player(&registry, mailbox, work);
    (hero.zone, hero.instance) = (zone, Some(copy));
    (hero.x, hero.y, hero.z) = (9e6, 9e6, 0.0);
    players.lock().instances.insert(1, (zone, copy));
    // Another one lives on when this one dies, so that it is no matter for the dungeon.
    let other = crate::online::Player {
        id: 2,
        ..hero.clone()
    };
    players.lock().instances.insert(2, (zone, copy));
    players.lock().players.insert(1, hero);
    players.lock().players.insert(2, other);
    let living = |registry: &NpcRegistry, back: bool| -> Vec<u64> {
        let npcs = registry.npcs.within(space);
        let its = npcs.filter(|npc| npc.alive && npc.template.key == kind && npc.back == back);
        its.map(|npc| npc.game_id).collect()
    };
    let mut now = Instant::now();
    let mut wait = |registry: &mut NpcRegistry, seconds: u32| {
        for _ in 0..2 * seconds {
            now += Duration::from_millis(500);
            registry.run_events(&mut players.lock(), now);
        }
        // Only a tick ends these, and that goes by the real time.
        for npc in registry
            .npcs
            .within_mut(space)
            .filter(|npc| npc.encore.is_some())
        {
            npc.abnormalities.retain(|&(_, until)| until > now);
        }
    };
    wait(&mut registry, 5);
    let events = catalog.combat.dungeon_events();
    for territory in events.territories_of(kind).collect::<Vec<_>>() {
        if living(&registry, false).is_empty() {
            registry.fill_territory(catalog, space, territory);
        }
    }
    if living(&registry, false).is_empty() {
        return Ok(None);
    }
    // Too early, with whatever his death sets off, until nothing changes any more.
    for _ in 0..20 {
        for id in living(&registry, false) {
            registry.kill_npc(&players.lock(), id, None, Instant::now());
        }
        wait(&mut registry, 30);
    }
    for &territory in beside {
        registry.fill_territory(catalog, space, territory);
    }
    let mut before = state_of(&registry, space);
    let mut quiet = false;
    for _ in 0..10 {
        wait(&mut registry, 60);
        let after = state_of(&registry, space);
        quiet = after == before;
        before = after;
        if quiet {
            break;
        }
    }
    if !quiet || !living(&registry, false).is_empty() {
        return Ok(None);
    }
    let called = |registry: &mut NpcRegistry| {
        registry.renew_monsters(space, 1, &[(task.0, task.1, kind)]);
        for npc in registry.npcs.within_mut(space).filter(|npc| npc.back) {
            npc.respawn_at = npc.respawn_at.map(|_| Instant::now());
        }
        registry.npcs.wake(|_| true, Instant::now());
        for npc in registry.npcs.within_mut(space) {
            if npc.back && npc.respawn_at.take().is_some() {
                (npc.alive, npc.hp) = (true, npc.max_hp);
            }
        }
        living(registry, true)
    };
    let missing = |registry: &NpcRegistry, when: &str, over: bool| {
        let mut after = state_of(registry, space);
        after.retain(|it| over || !it.starts_with("HIS "));
        let more = after.iter().filter(|it| !before.contains(it));
        let less = before.iter().filter(|it| !after.contains(it));
        let (more, less): (Vec<_>, Vec<_>) = (more.collect(), less.collect());
        let same = more.is_empty() && less.is_empty() && after.len() == before.len();
        (!same).then(|| format!("{when}: more {more:?}, less {less:?}"))
    };
    let mut there = called(&mut registry);
    if there.is_empty() {
        // Whoever has a time of its own needs nobody to call it.
        let mut waits = registry.npcs.within(space);
        let waits = waits.any(|npc| npc.template.key == kind && npc.respawn_at.is_some());
        if waits || registry.awaits(space, kind) {
            return Ok(None);
        }
        return Err("does not come back".to_owned());
    }
    let mut brought = std::collections::BTreeSet::new();
    for wipe in [true, false] {
        for percent in [99, 74, 49, 24, 4] {
            for &id in &there {
                let Some(npc) = registry.npcs.get(&id).filter(|npc| npc.alive) else {
                    return Err(format!("is gone at {percent}%"));
                };
                let damage = npc.hp - npc.max_hp * percent / 100;
                registry.apply_damage(space, id, 1, damage.max(1));
                // What his AI may start in the dungeon.
                let npc = &registry.npcs[&id];
                let ai = npc.template.behavior.combat_ai.iter();
                let groups: Vec<u32> = ai
                    .flat_map(|ai| &ai.attacks)
                    .filter_map(|attack| match attack.action {
                        tera_datacenter::NpcAiAction::Event(group) => Some(group),
                        _ => None,
                    })
                    .collect();
                // Whom his AI and his skills call.
                let ai = npc.template.behavior.combat_ai.iter();
                let spawns: Vec<u32> = ai.flat_map(|ai| &ai.spawns).map(|it| it.id).collect();
                let skills = npc.attack_skills.iter().map(|it| it.skill_id);
                let calls: Vec<_> = skills
                    .flat_map(|skill| {
                        tera_assets::npc_skill_calls(kind.hunting_zone_id, kind.template_id, skill)
                    })
                    .collect();
                for group in groups {
                    registry.in_layer(Layer::of_encore(space, Some(kind)), |world| {
                        world.queue_group(space, group)
                    });
                }
                let mut online = players.lock();
                let now = Instant::now();
                for group in spawns {
                    registry.queue_summons(&online, id, group, now);
                }
                for call in calls {
                    registry.answer_call(&online, id, call, 1, now);
                }
                registry.update_summons(&mut online, now + Duration::from_secs(60));
            }
            wait(&mut registry, 20);
            let helpers = registry.npcs.within(space);
            let helpers = helpers.filter(|npc| npc.encore.is_some() && !npc.is_companion());
            brought.extend(helpers.filter_map(|npc| npc.event_territory));
            // All the while the dungeon has gone on as if he were not there.
            if let Some(what) = missing(&registry, &format!("at {percent}%"), false) {
                return Err(what);
            }
        }
        if wipe {
            // His player dies, and he goes home as in the game.
            let hp = |hp| players.lock().players.get_mut(&1).unwrap().hp = hp;
            hp(0);
            let fights = |registry: &NpcRegistry| {
                let mut back = registry
                    .npcs
                    .within(space)
                    .filter(|npc| npc.back && npc.alive);
                back.any(|npc| npc.state != NpcStatus::Peace || npc.in_fight || npc.returning)
            };
            for _ in 0..100 {
                if !fights(&registry) {
                    break;
                }
                registry.tick(&players, &Default::default(), None);
            }
            hp(1_000_000);
            if fights(&registry) {
                return Err("does not go home".to_owned());
            }
            wait(&mut registry, 1);
            if let Some(what) = missing(&registry, "after a wipe", true) {
                return Err(what);
            }
            there = living(&registry, true);
            let whole = |id: &u64| registry.npcs[id].hp == registry.npcs[id].max_hp;
            if there.is_empty() || !there.iter().all(whole) {
                return Err("does not stand there again".to_owned());
            }
        }
    }
    // Whoever protects him is beaten first, and the scripts get time to see it.
    for _ in 0..10 {
        let brought: Vec<u64> = registry
            .npcs
            .within(space)
            .filter(|npc| npc.alive && npc.encore.is_some() && !npc.back)
            .map(|npc| npc.game_id)
            .collect();
        for one in brought {
            registry.kill_npc(&players.lock(), one, None, Instant::now());
        }
        wait(&mut registry, 30);
        // What a skill of his own takes off him; nobody casts anything here.
        for id in &there {
            let Some(npc) = registry.npcs.get_mut(id) else {
                continue;
            };
            let key = npc.template.key;
            let skills: Vec<u32> = npc.attack_skills.iter().map(|it| it.skill_id).collect();
            npc.abnormalities.retain(|&(id, _)| {
                let kind = catalog.abnormality_kind(id);
                !skills.iter().any(|&skill| {
                    let skill = (key.hunting_zone_id, key.template_id, skill);
                    let taken = tera_assets::npc_skill_removals(skill, (0, 0));
                    taken.iter().any(|it| match *it {
                        tera_assets::Removal::Kind { kind: its, .. } => its == kind,
                        _ => false,
                    })
                })
            });
        }
        there.retain(|&id| {
            // A script may kill him, too.
            if !registry.npcs.get(&id).is_some_and(|npc| npc.alive) {
                return false;
            }
            let hit = registry.apply_damage(space, id, 1, i64::MAX / 4);
            !hit.is_some_and(|hit| hit.killed && hit.encore)
        });
        if there.is_empty() {
            break;
        }
    }
    if let Some(npc) = there.first().and_then(|id| registry.npcs.get(id)) {
        let effects: Vec<u32> = npc.abnormalities.iter().map(|&(id, _)| id).collect();
        return Err(format!("cannot be killed under {effects:?}"));
    }
    wait(&mut registry, 1);
    if let Some(what) = missing(&registry, "after his death", true) {
        return Err(what);
    }
    wait(&mut registry, 330);
    missing(&registry, "minutes later", true)
        .map_or_else(|| Ok(Some(brought.into_iter().collect())), Err)
}
