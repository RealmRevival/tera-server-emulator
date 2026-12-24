// SPDX-License-Identifier: AGPL-3.0-only

use super::super::tests::ZONE;
use super::super::waves::tests::{SPACE, Scene, event, flag, npc};
use super::*;

/// The NPC whose death clears 9044.
const CLEAR: QuestNpc = QuestNpc {
    hunting_zone_id: 444,
    template_id: 2000,
};

#[test]
fn a_dungeon_starts_over_once_it_was_empty_for_a_while() {
    let placed = format!(
        r#"{{"id": 1, "placedIn": [{ZONE}], "npcs": [{}]}}"#,
        npc(6000, 100, "")
    );
    let mut scene = Scene::new(&[event(r#""initialize""#, &flag("open"))], &[placed]);
    scene.pass(10);
    let id = scene.living(1)[0];
    scene.kill(id);
    let hero = scene.players.lock().players.remove(&1).unwrap();
    scene.pass(1_000);
    scene.pass(170_000);
    assert!(scene.flag("open"), "a lost connection keeps the run");
    scene.players.lock().players.insert(1, hero);
    scene.pass(200_000);
    assert!(scene.flag("open") && scene.living(1).is_empty());
    scene.players.lock().players.remove(&1);
    scene.pass(1_000);
    scene.pass(180_000);
    assert!(!scene.flag("open"));
    let catalog = scene.registry.catalog.clone().unwrap();
    scene.registry.ensure_space(SPACE, &catalog);
    scene.pass(10);
    assert!(scene.flag("open"));
    assert_eq!(scene.living(1).len(), 1);
}

/// A cleared dungeon with one monster left.
fn cleared_scene() -> Scene {
    let placed = format!(
        r#"{{"id": 1, "placedIn": [{ZONE}], "npcs": [{}]}}"#,
        npc(6000, 100, "")
    );
    let mut scene = Scene::new(&[event(r#""initialize""#, &flag("open"))], &[placed]);
    scene.pass(10);
    let visits = scene.registry.events.visits.get_mut(&SPACE).unwrap();
    visits.just_cleared = true;
    scene.pass(10);
    scene
}

fn sent_out(scene: &mut Scene) -> usize {
    let mut count = 0;
    while let Ok(event) = scene.work().try_recv() {
        if let WorkEvent::DungeonClosed(zone) = event {
            assert_eq!(zone, ZONE);
            count += 1;
        }
    }
    count
}

#[test]
fn a_cleared_dungeon_closes_after_its_last_fight_and_starts_over() {
    let mut scene = cleared_scene();
    let monster = scene.living(1)[0];
    let fight = |scene: &mut Scene, state| {
        scene.registry.npcs.get_mut(&monster).unwrap().state = state;
    };
    scene.pass(200_000);
    fight(&mut scene, NpcStatus::Combat);
    scene.pass(10);
    fight(&mut scene, NpcStatus::Peace);
    scene.pass(299_000);
    assert_eq!(sent_out(&mut scene), 0);
    scene.pass(1_000);
    assert_eq!(sent_out(&mut scene), 1);
    // Who does not go is sent again.
    scene.pass(1_000);
    assert_eq!(sent_out(&mut scene), 0);
    scene.pass(10_000);
    assert_eq!(sent_out(&mut scene), 1);
    assert!(scene.flag("open"));
    scene.players.lock().players.remove(&1);
    scene.pass(10);
    assert!(!scene.flag("open") && scene.living(1).is_empty());
}

#[test]
fn endless_fights_keep_a_cleared_dungeon_open_for_half_an_hour() {
    let mut scene = cleared_scene();
    let monster = scene.living(1)[0];
    scene.registry.npcs.get_mut(&monster).unwrap().state = NpcStatus::Combat;
    for _ in 0..29 {
        scene.pass(60_000);
        assert_eq!(sent_out(&mut scene), 0);
    }
    scene.pass(60_000);
    assert_eq!(sent_out(&mut scene), 1);
}

#[test]
fn only_players_who_came_in_since_the_start_belong_into_a_dungeon() {
    let mut scene = cleared_scene();
    let registry = &mut scene.registry;
    assert!(registry.is_stranded(SPACE, 1));
    // It is cleared: nobody new gets in, and asking changes nothing.
    assert_eq!(registry.admit(SPACE, 1), Admission::Closed);
    let visits = registry.events.visits.get_mut(&SPACE).unwrap();
    let cleared = visits.cleared.take();
    assert_eq!(registry.admission(SPACE, 1), Admission::New);
    assert_eq!(registry.admit(SPACE, 1), Admission::New);
    // Out and in again: the same dungeon, also once it is cleared.
    assert_eq!(registry.admit(SPACE, 1), Admission::Back);
    registry.events.visits.get_mut(&SPACE).unwrap().cleared = cleared;
    assert_eq!(registry.admit(SPACE, 1), Admission::BackToCleared);
    assert!(!registry.is_stranded(SPACE, 1) && registry.is_stranded(SPACE, 2));
    // A lost connection keeps the place, a new start does not.
    let hero = scene.players.lock().players.remove(&1).unwrap();
    scene.pass(1_000);
    assert!(!scene.registry.is_stranded(SPACE, 1));
    scene.pass(180_000);
    assert!(scene.registry.is_stranded(SPACE, 1));
    scene.players.lock().players.insert(1, hero);
    assert_eq!(scene.registry.admit(SPACE, 1), Admission::New);
    // Spaces of one player and places without events do not start over.
    assert!(!scene.registry.is_stranded(WorldSpace::Solo(ZONE, 1), 1));
    assert!(!scene.registry.is_stranded(WorldSpace::Shared(ZONE + 1), 1));
}

#[test]
fn a_killed_clear_boss_is_not_brought_again() {
    let world = r#"{"dungeonEvents": [{"zoneId": 9044, "trigger": "initialize", "tasks": []}],
        "eventTerritories": [{"id": 1, "eventOnly": true, "npcs": [
            {"npc": {"huntingZoneId": 444, "templateId": 2000}, "x": 0.0, "y": 0.0, "z": 0.0}]}]}"#;
    let catalog = Arc::new(super::super::tests::catalog_with(world));
    for space in [WorldSpace::Shared(9044), WorldSpace::Solo(9044, 1)] {
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        let mut spawned = |killed| {
            registry.npcs.clear();
            if killed {
                registry.note_clear(space, CLEAR);
            }
            registry.fill_territory(&catalog, space, 1);
            registry.npcs.len()
        };
        assert_eq!(spawned(false), 1);
        // Taken away alive, as after a lost fight, it comes back.
        assert_eq!(spawned(false), 1);
        assert_eq!(spawned(true), 0);
        // The next run has its boss again.
        registry.forget_spaces(|_| true);
        registry.fill_territory(&catalog, space, 1);
        assert_eq!(registry.npcs.len(), 1);
    }
}

/// The boss stands in the dungeon by itself and would be back after its time.
#[test]
fn a_clear_boss_that_stands_there_stays_dead_until_the_next_run() {
    let temp = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(temp.path().join(name), text).unwrap();
    write("teleports.json", "[]");
    write("work_objects.json", "[]");
    write("quests.json", "[]");
    write(
        "npcs.tsv",
        "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\n\
         444\t2000\t51\t5\t4000\t1\t0\tClear boss\n\
         444\t2001\t51\t5\t4000\t1\t0\tGuard\n",
    );
    write(
        "spawns.tsv",
        "continent_id\thunting_zone_id\ttemplate_id\tx\ty\tz\n\
         9044\t444\t2000\t0\t0\t0\n9044\t444\t2001\t50\t0\t0\n",
    );
    let world = r#"{"dungeonEvents": [{"zoneId": 9044, "trigger": "initialize", "tasks": []}]}"#;
    // Without events a dungeon that everybody shares never starts over.
    for (world, space, stays_dead) in [
        (world, WorldSpace::Shared(9044), true),
        (world, WorldSpace::Solo(9044, 1), true),
        ("{}", WorldSpace::Shared(9044), false),
    ] {
        let mut catalog = tera_datacenter::RuntimeCatalog::from_cache(temp.path()).unwrap();
        catalog.apply_world_content(world).unwrap();
        let catalog = Arc::new(catalog);
        let mut registry = NpcRegistry::default();
        registry.attach_catalog(catalog.clone());
        registry.ensure_space(space, &catalog);
        let (players, now) = (crate::online::Players::default(), Instant::now());
        let ids: Vec<u64> = registry.npcs.values().map(|npc| npc.game_id).collect();
        assert_eq!(ids.len(), 2);
        for id in ids {
            registry.kill_npc(&players.lock(), id, None, now);
        }
        let back = |registry: &NpcRegistry| {
            let back = registry.npcs.values();
            let back = back.filter(|npc| npc.alive || npc.respawn_at.is_some());
            let mut back: Vec<_> = back.map(|npc| npc.template.key.template_id).collect();
            back.sort_unstable();
            back
        };
        let expected: &[u32] = if stays_dead { &[2001] } else { &[2000, 2001] };
        assert_eq!(back(&registry), expected, "{space:?}");
        registry.forget_spaces(|_| true);
        registry.ensure_space(space, &catalog);
        assert_eq!(back(&registry), [2000, 2001]);
    }
}

#[test]
fn the_death_of_its_boss_clears_a_dungeon() {
    let world = r#"{"dungeonEvents": [{"zoneId": 9044, "trigger": "initialize", "tasks": []}]}"#;
    let mut registry = NpcRegistry::default();
    registry.attach_catalog(Arc::new(super::super::tests::catalog_with(world)));
    let space = WorldSpace::Shared(9044);
    let cleared = |registry: &NpcRegistry| {
        let visits = registry.events.visits.get(&space);
        visits.is_some_and(|visits| visits.just_cleared)
    };
    let other = QuestNpc {
        template_id: 1000,
        ..CLEAR
    };
    registry.note_clear(space, other);
    assert!(!cleared(&registry));
    registry.note_clear(space, CLEAR);
    assert!(cleared(&registry));
}

#[test]
fn a_private_copy_is_new_after_every_time_outside() {
    let placed = format!(
        r#"{{"id": 1, "placedIn": [{ZONE}], "npcs": [{}]}}"#,
        npc(6000, 100, "")
    );
    let mut scene = Scene::new(&[], &[placed]);
    let catalog = scene.registry.catalog.clone().unwrap();
    let registry = &mut scene.registry;
    let [alice, bob] = [1, 2].map(|owner| WorldSpace::Solo(ZONE, owner));
    let living = |registry: &NpcRegistry, space: WorldSpace| {
        let npcs = registry.npcs.values();
        npcs.filter(|npc| npc.space == space && npc.alive).count()
    };
    let enter = |registry: &mut NpcRegistry, space, owner| {
        let kept = registry.keeps(space, owner);
        registry.enter_copy(space, owner);
        registry.ensure_space(space, &catalog);
        kept
    };
    assert!(!enter(registry, alice, 1));
    assert!(!enter(registry, bob, 2), "everybody has one");
    assert!(enter(registry, alice, 1), "a teleport inside");
    // Alice goes out: hers is gone, Bob's is not.
    enter(registry, WorldSpace::Shared(ZONE + 1), 1);
    assert_eq!(living(registry, alice), 0);
    assert!(living(registry, bob) > 0);
    assert!(!registry.keeps(alice, 1) && registry.keeps(bob, 2));
}

/// What quests of a dungeon go by that everybody shares.
#[test]
fn a_shared_dungeon_is_kept_until_it_starts_over() {
    let mut scene = cleared_scene();
    let visits = scene.registry.events.visits.get_mut(&SPACE).unwrap();
    let cleared = visits.cleared.take();
    assert!(!scene.registry.keeps(SPACE, 1), "never been inside");
    scene.registry.admit(SPACE, 1);
    assert!(scene.registry.keeps(SPACE, 1) && !scene.registry.keeps(SPACE, 2));

    // Outside for a moment, whatever map it is on.
    let hero = scene.players.lock().players.remove(&1).unwrap();
    scene.pass(1_000);
    scene.registry.enter_copy(WorldSpace::Shared(ZONE + 1), 1);
    scene.pass(170_000);
    assert!(scene.registry.keeps(SPACE, 1));
    scene.pass(10_000);
    assert!(!scene.registry.keeps(SPACE, 1), "it has started over");

    // Those it is closed for learn when it starts over.
    let catalog = scene.registry.catalog.clone().unwrap();
    scene.registry.ensure_space(SPACE, &catalog);
    scene.players.lock().players.insert(1, hero);
    scene.registry.admit(SPACE, 1);
    scene.pass(10);
    assert_eq!(scene.registry.starts_over_in(SPACE, scene.now), None);
    let now = scene.now;
    let visits = scene.registry.events.visits.get_mut(&SPACE).unwrap();
    visits.cleared = cleared.map(|cleared| Cleared {
        since: now,
        fought_at: now,
        ..cleared
    });
    assert!(scene.registry.keeps(SPACE, 1));
    assert_eq!(scene.registry.admission(SPACE, 2), Admission::Closed);
    let over = scene.registry.starts_over_in(SPACE, now);
    assert_eq!(over, Some(QUIET_DUNGEON));
    scene.players.lock().players.remove(&1);
    scene.pass(1_000);
    let over = scene.registry.starts_over_in(SPACE, scene.now);
    assert_eq!(over, Some(EMPTY_DUNGEON));
}
