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
    let world = format!(
        r#"{{"dungeonEvents": [{{"zoneId": 9044, "trigger": "initialize", "tasks": []}}],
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
    let back = |registry: &mut NpcRegistry| {
        for _ in 0..2 {
            registry.tick(&players, &usage, None);
        }
        let back = registry.npcs.values().filter(|npc| npc.alive);
        let mut back: Vec<_> = back.map(|npc| npc.template.key.template_id).collect();
        back.sort_unstable();
        back
    };
    assert_eq!(registry.npcs.len(), 4);
    registry.quest_progress(space, 1, &[(700, 1)]);
    kill_all(&mut registry, Instant::now());
    assert!(back(&mut registry).is_empty());
    registry.quest_progress(space, 1, &[(700, 2)]);
    assert_eq!(back(&mut registry), [2001, 2001]);
    kill_all(&mut registry, Instant::now());
    // Nobody calls them again: neither by a way outside nor with the quest given up and taken.
    registry.forget_player(1);
    registry.quest_progress(space, 1, &[]);
    registry.quest_progress(space, 1, &[(700, 2)]);
    assert!(back(&mut registry).is_empty());
    // Somebody else on the same task has them once too, but nobody has the clear boss twice.
    registry.quest_progress(space, 2, &[(700, 2)]);
    assert_eq!(back(&mut registry), [2001, 2001]);
    registry.quest_progress(space, 1, &[(700, 3)]);
    assert_eq!(back(&mut registry), [2001, 2001]);
}

#[test]
fn a_killed_clear_boss_is_not_brought_again() {
    let world = r#"{"dungeonEvents": [{"zoneId": 9044, "trigger": "initialize", "tasks": []}],
        "eventTerritories": [{"id": 1, "eventOnly": true, "npcs": [
            {"npc": {"huntingZoneId": 444, "templateId": 2000}, "x": 0.0, "y": 0.0, "z": 0.0}]}]}"#;
    let catalog = Arc::new(super::super::tests::catalog_with(world));
    for space in [
        WorldSpace::Shared(9044),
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
