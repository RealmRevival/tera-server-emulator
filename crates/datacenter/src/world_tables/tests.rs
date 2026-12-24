// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use serde_json::json;

fn sample() -> Value {
    json!({
        "npcPhases": [
            {"npc": {"huntingZoneId": 827, "templateId": 233}, "shapeId": 531037,
             "hide": {"questId": 59905, "taskId": 2}, "hideAfterTask": true},
            {"npc": {"huntingZoneId": 828, "templateId": 101}, "shapeId": 531110,
             "appear": {"questId": 59906, "taskId": 1}}
        ],
        "npcRandomMoves": [
            {"npc": {"huntingZoneId": 1, "templateId": 1}, "radius": 1000.0, "socials": [1, 2]},
            {"npc": {"huntingZoneId": 1, "templateId": 2}, "radius": 1000.0, "socials": [1, 2]},
            {"npc": {"huntingZoneId": 1, "templateId": 3}, "radius": 500.0, "socials": []}
        ],
        "npcCombatAi": [
            {"npc": {"huntingZoneId": 2, "templateId": 1}, "flee": null, "attacks": [
                {"id": 101, "action": {"skill": 1101}, "conditions": [], "probability": 0.25},
                {"id": 102, "action": {"skill": 1102}, "probability": 0.5, "conditions": [
                    {"healthBelow": 0.5}, {"targetWithin": 120.0}]}
            ]},
            {"npc": {"huntingZoneId": 2, "templateId": 2}, "flee": {"distance": 300.0},
             "attacks": [{"id": 1, "action": {"flee": true}, "conditions": []}]}
        ],
        "instanceQuests": [
            {"questId": 59906, "entrance": {"zoneId": 9828, "x": 1.0}, "stages": [
                {"taskId": 1, "area": {"territoryId": 7, "fence": [{"x": 1.0}, {"x": 2.0}]}},
                {"taskId": 5, "encounterSpawns": [{"npc": {"huntingZoneId": 828, "templateId": 5000}}]}
            ]},
            {"questId": 59909, "stages": [{"taskId": 4,
             "destination": {"zoneId": 5, "x": 29295.0}, "arrivalHeading": 7281}]}
        ],
        "workEffects": [{"templateId": 1, "grantItems": [],
            "outcomes": [{"probability": 1.0, "abnormalities": [], "spawns": [{"count": 1}]}]}]
    })
}

fn with_all_sections(mut document: Value) -> Value {
    for &(section, _) in SECTIONS {
        document
            .as_object_mut()
            .unwrap()
            .entry(section)
            .or_insert_with(|| json!([]));
    }
    document
}

#[test]
fn tables_round_trip_with_child_tables_and_shared_profiles() {
    let directory = tempfile::tempdir().unwrap();
    let written = write(&sample(), directory.path()).unwrap();
    let rows = |name: &str| {
        written
            .iter()
            .find(|(table, _)| table == name)
            .map(|(_, rows)| *rows)
    };
    assert_eq!(rows("npcRandomMoves"), Some(3));
    assert_eq!(rows("npcRandomMoves_profiles"), Some(2));
    assert_eq!(rows("npcCombatAi_profiles_attacks"), Some(3));
    assert_eq!(rows("npcCombatAi_profiles_attacks_conditions"), Some(2));
    assert_eq!(rows("instanceQuests_stages"), Some(3));
    assert_eq!(rows("instanceQuests_stages_area_fence"), Some(2));
    assert_eq!(rows("workEffects_outcomes_spawns"), Some(1));
    let attacks = fs::read_to_string(directory.path().join("npc/combat_ai/attacks.tsv")).unwrap();
    assert!(attacks.starts_with("@parent\taction.flee\taction.skill\tconditions\tconditions[]"));
    assert_eq!(
        read_dir(directory.path()).unwrap(),
        with_all_sections(sample())
    );
}

#[test]
fn rewriting_removes_tables_that_no_longer_exist() {
    let directory = tempfile::tempdir().unwrap();
    write(&sample(), directory.path()).unwrap();
    write(&json!({}), directory.path()).unwrap();
    assert!(!directory.path().join("work/spawns.tsv").exists());
    assert_eq!(
        read_dir(directory.path()).unwrap(),
        with_all_sections(json!({}))
    );
}

#[test]
fn unknown_sections_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    assert!(write(&json!({"npcSomething": []}), directory.path()).is_err());
}

#[test]
fn embedded_tables_parse() {
    let world = embedded().unwrap();
    assert!(world["npcBalloons"].as_array().unwrap().iter().any(|rule| {
        rule["npc"]["huntingZoneId"] == 827
            && rule["npc"]["templateId"] == 239
            && rule["messages"][0] == 827005
    }));
    assert_eq!(world.as_object().unwrap().len(), SECTIONS.len());
}

#[test]
fn rejects_broken_links_headers_and_unused_tables() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(&sample(), root).unwrap();
    let attacks = root.join("npc/combat_ai/attacks.tsv");
    let original = fs::read_to_string(&attacks).unwrap();
    for (text, expected) in [
        ("a\ta\n", "duplicate"),
        ("a\tb\n1\n", "cells"),
        ("@parent\tid\n999\t2\n", "@parent"),
        ("id\nbad\n", ":2:id"),
    ] {
        fs::write(&attacks, text).unwrap();
        let error = read_dir(root).unwrap_err().to_string();
        assert!(
            error.contains("attacks.tsv") && error.contains(expected),
            "{error}"
        );
    }
    fs::write(&attacks, original).unwrap();
    fs::write(root.join("npc/combat_ai/profiles.tsv"), "profile\n1\n1\n").unwrap();
    assert!(
        read_dir(root)
            .unwrap_err()
            .to_string()
            .contains("duplicate ID")
    );
    write(&sample(), root).unwrap();
    fs::write(root.join("work/abnormalities.tsv"), "id\n1\n").unwrap();
    assert!(
        read_dir(root)
            .unwrap_err()
            .to_string()
            .contains("unreferenced")
    );
    fs::write(root.join("work/unknown.tsv"), "id\n").unwrap();
    assert!(write(&sample(), root).is_err());
}

#[test]
fn invalid_generation_preserves_world_and_unchanged_files_keep_line_endings() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(&sample(), root).unwrap();
    let path = root.join("npc/phases.tsv");
    let text = fs::read_to_string(&path).unwrap().replace('\n', "\r\n");
    fs::write(&path, &text).unwrap();
    write(&sample(), root).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(write(&json!({"npcPhases":[{"unknown":[{"id":1}]}]}), root).is_err());
    assert_eq!(read_dir(root).unwrap(), with_all_sections(sample()));
}

#[test]
fn regenerate_embedded_world() {
    let dir = tempfile::tempdir().unwrap();
    let world = embedded().unwrap();
    assert_eq!(write(&world, dir.path()).unwrap().len(), EMBEDDED.len());
}

/// The tracked dungeon events, as the server loads them.
fn dungeon_events() -> (Vec<crate::DungeonEvent>, Vec<crate::EventTerritory>) {
    let world = embedded().unwrap();
    let section = |name: &str| world[name].clone();
    (
        serde_json::from_value(section("dungeonEvents")).unwrap(),
        serde_json::from_value(section("eventTerritories")).unwrap(),
    )
}

#[test]
fn event_territories_hold_their_parties() {
    let (_, territories) = dungeon_events();
    let of = |id: u32, zone: u16| {
        let territory = territories.iter().find(|row| row.id == id).unwrap();
        let mut npcs: Vec<_> = territory
            .npcs_of(&[zone])
            .map(|row| (row.npc.hunting_zone_id, row.npc.template_id, row.party))
            .collect();
        npcs.sort_unstable();
        npcs
    };
    // The room of Fulminar: he alone, as his orbs only come when he summons them.
    assert_eq!(of(45_400_001, 454), [(454, 1002, Some(45_400_001))]);
    assert_eq!(of(45_400_001, 754), [(754, 1002, Some(45_400_001))]);
    let with_parties = territories
        .iter()
        .filter(|row| row.npcs.iter().any(|npc| npc.party.is_some()));
    assert!(with_parties.count() > 1_500);
    for territory in &territories {
        for npc in &territory.npcs {
            assert!(npc.count > 0, "{}", territory.id);
            if npc.random || npc.formation {
                let placed = territory.fence.len() >= 3 || !territory.spots.is_empty();
                assert!(placed, "{}: no room for a random place", territory.id);
            }
            if npc.formation || npc.respawn.is_some_and(|respawn| respawn.party) {
                assert!(npc.party.is_some(), "{}", territory.id);
            }
        }
    }
}

#[test]
fn ordinary_monsters_stand_in_their_dungeons() {
    let (_, territories) = dungeon_events();
    let standing = |zone: i32, hunting_zone: u16| -> usize {
        let here = territories
            .iter()
            .filter(|row| row.placed_in.contains(&zone));
        let npcs = here.flat_map(|row| row.npcs_of(std::slice::from_ref(&hunting_zone)));
        npcs.filter(|npc| npc.npc.hunting_zone_id == hunting_zone)
            .map(|npc| usize::from(npc.count))
            .sum()
    };
    assert!(standing(3008, 3008) > 300);
    // Nightmare Lumikan, whose dungeon has no events.
    assert_eq!(standing(3204, 3204), 1);
    // Monsters like those of the land around it, and twelve prison doors.
    assert_eq!(standing(2101, 2101), 43);
    // The ways out: Kriegar Hall has one at the entrance and one at the end, and so on.
    let leads_out = |npc: &&crate::EventTerritoryNpc| {
        let npc = npc.npc;
        matches!(
            tera_assets::travel_menu(npc.hunting_zone_id, npc.template_id),
            Some(tera_assets::TravelMenu::Teleport(list))
                if !tera_assets::teleport_list(list).is_empty()
        )
    };
    let ways_out: std::collections::HashSet<i32> = territories
        .iter()
        .filter(|row| row.npcs.iter().any(|npc| leads_out(&npc)))
        .flat_map(|row| row.placed_in.iter().copied())
        .collect();
    assert!(ways_out.len() >= 157, "{}", ways_out.len());
    assert!(
        [3008, 9087, 9871]
            .iter()
            .all(|zone| ways_out.contains(zone))
    );
    // The doors of a village are no monsters.
    assert_eq!(standing(9739, 739), 1, "only the way out");
    // One of four kinds stands in each of these places, and somebody always does.
    let draws = |row: &&crate::EventTerritory| row.npcs.iter().any(|npc| npc.chance.is_some());
    let drawn: Vec<_> = territories.iter().filter(draws).collect();
    assert!(drawn.len() > 10);
    for territory in drawn {
        assert_eq!(territory.placed_in, [3031]);
        let chances: f32 = territory.npcs.iter().filter_map(|npc| npc.chance).sum();
        assert!((chances - 1.0).abs() < 0.001, "{}: {chances}", territory.id);
    }
}

/// A stand-in for steps that nothing starts yet: the first phase in 3037, and what its death
/// brings.
#[test]
fn the_boss_of_3037_comes() {
    let (events, territories) = dungeon_events();
    let first_phase = territories.iter().find(|row| row.id == 303_701_000);
    assert_eq!(first_phase.unwrap().placed_in, [3037]);
    let comes = events.iter().any(|event| {
        let starts = matches!(&event.trigger, crate::DungeonEventTrigger::NpcHp(at)
            if at.percent == 0.0
                && (at.npc.hunting_zone_id, at.npc.template_id) == (3037, 1000));
        let spawns = |task: &crate::DungeonEventTask| {
            matches!(task.action, crate::DungeonEventAction::Spawn(303_702_000))
        };
        event.zone_id == 3037 && starts && event.tasks.iter().any(spawns)
    });
    assert!(comes);
}

/// The first two bosses of 9710 come by a skill of the mage before them.
#[test]
fn skills_bring_territories_with_somebody_of_their_zone() {
    let (_, territories) = dungeon_events();
    let called: Vec<(u16, u32)> = tera_assets::npc_called_territories().collect();
    assert!(called.contains(&(710, 71_000_001)) && called.contains(&(710, 71_000_006)));
    for (zone, id) in called {
        let territory = territories.iter().find(|row| row.id == id);
        let there = territory.is_some_and(|territory| {
            let mut npcs = territory.npcs.iter();
            npcs.any(|npc| npc.npc.hunting_zone_id == zone)
        });
        assert!(there, "{zone}: {id}");
    }
}

#[test]
fn event_steps_name_their_alternatives_and_the_territories_they_wait_for() {
    let (events, territories) = dungeon_events();
    let known: std::collections::HashSet<u32> = territories.iter().map(|row| row.id).collect();
    let (mut waits, mut choices) = (0, 0);
    for event in &events {
        let place = format!("{}: {:?}", event.zone_id, event.trigger);
        if let crate::DungeonEventTrigger::EliminateAll(ids) = &event.trigger {
            assert!(ids.len() > 1, "{place}");
        }
        choices += usize::from(!event.chances.is_empty());
        let sum: f32 = event.chances.iter().sum();
        assert!(event.chances.is_empty() || sum > 0.9, "{place}: {sum}");
        let mut spawned = Vec::new();
        for task in &event.tasks {
            let last = event.chances.len().max(1);
            assert!(usize::from(task.choice) < last, "{place}");
            if let crate::DungeonEventAction::Spawn(id) = task.action {
                spawned.push(id);
            }
            waits += usize::from(!task.wait_cleared.is_empty());
            for id in &task.wait_cleared {
                assert!(spawned.contains(id) || !known.contains(id), "{place}: {id}");
            }
        }
    }
    assert!(waits > 100 && choices > 300, "{waits} {choices}");
}

#[test]
fn event_timers_that_groups_wait_for_are_started() {
    let (events, _) = dungeon_events();
    let mut started = std::collections::HashSet::new();
    for event in &events {
        for task in &event.tasks {
            if let crate::DungeonEventAction::Timer(timer) = &task.action {
                let starts = timer.action == crate::EventTimerAction::Start;
                assert!(!starts || timer.forward.is_some() || timer.value.is_none());
                if starts {
                    started.insert((event.zone_id, timer.name.as_str()));
                }
            }
        }
    }
    let waits = events.iter().filter_map(|event| match &event.trigger {
        crate::DungeonEventTrigger::Timer(point) => Some((event.zone_id, point.name.as_str())),
        _ => None,
    });
    let (known, lost): (Vec<_>, Vec<_>) = waits.partition(|timer| started.contains(timer));
    assert!(known.len() > 800, "{}", known.len());
    // Nothing starts those of 9029, 9068 and 9768; in 3034 and 9935 a broken part does, which is
    // no trigger yet.
    let unknown = [3034, 9029, 9068, 9768, 9935];
    let known_gap = |(zone, _): &(i32, &str)| unknown.contains(zone);
    assert!(lost.iter().all(known_gap), "{lost:?}");
}

#[test]
fn quest_tasks_start_the_events_of_their_dungeons() {
    use crate::{DungeonEventAction as Action, DungeonEventTrigger as Trigger};
    let (events, territories) = dungeon_events();
    // The tasks of one player set a flag, and the event of the flag brings somebody.
    for (zone, quest, task, flag, hunting_zone, template) in [
        (9829, 59_910, 7, "미션3", 829, 5001),
        (9829, 59_910, 12, "미션5", 829, 107),
        (9821, 19_110, 2, "미션", 821, 1001),
        (9826, 19_112, 2, "미션", 826, 1000),
    ] {
        let by_task = events.iter().find(|event| {
            event.zone_id == zone
                && matches!(event.trigger, Trigger::QuestProgress(step)
                    if (step.quest, step.task) == (quest, task))
        });
        let by_task = by_task.unwrap_or_else(|| panic!("{quest} task {task} starts nothing"));
        let sets = by_task.tasks.iter().any(
            |step| matches!(&step.action, Action::Flag(set) if set.name == flag && set.value == 1),
        );
        assert!(sets, "{quest} task {task}");
        let brings = events
            .iter()
            .filter(|event| {
                event.zone_id == zone
                    && matches!(&event.trigger, Trigger::Flag(name) if name == flag)
            })
            .flat_map(|event| &event.tasks)
            .filter_map(|step| match step.action {
                Action::Spawn(id) => territories.iter().find(|row| row.id == id),
                _ => None,
            })
            .flat_map(|territory| &territory.npcs)
            .any(|row| (row.npc.hunting_zone_id, row.npc.template_id) == (hunting_zone, template));
        assert!(
            brings,
            "{flag} of {zone} does not bring {hunting_zone}:{template}"
        );
    }
}

#[test]
fn every_ai_an_event_switches_to_is_known() {
    let (events, _) = dungeon_events();
    let world = embedded().unwrap();
    let known = |npc: crate::QuestNpc, ai: u32| {
        let mut rows = world["npcCombatAi"].as_array().unwrap().iter();
        rows.any(|row| {
            let key = &row["npc"];
            key["huntingZoneId"] == npc.hunting_zone_id
                && key["templateId"] == npc.template_id
                && key["ai"].as_u64().unwrap_or(0) == u64::from(ai)
        })
    };
    let steps = events.iter().flat_map(|event| &event.tasks);
    let switches: Vec<_> = steps
        .filter_map(|task| match &task.action {
            crate::DungeonEventAction::NpcAi(change) => Some((change.npc.key(), change.ai)),
            _ => None,
        })
        .collect();
    assert_eq!(switches.len(), 19);
    for (npc, ai) in switches {
        let name = (npc.hunting_zone_id, npc.template_id, ai);
        assert!(ai == 0 || known(npc, ai), "{name:?}");
    }
}

/// The steps that show players where to go, and what a scene changes on the map.
#[test]
fn dungeons_show_the_way_and_end_only_goals_they_have_shown() {
    use crate::DungeonEventAction::{Goal, GoalOff, Scene};
    let (events, _) = dungeon_events();
    let steps = |zone: i32| {
        let events = events.iter().filter(move |event| event.zone_id == zone);
        events
            .flat_map(|event| &event.tasks)
            .map(|task| &task.action)
    };
    let zones: std::collections::BTreeSet<i32> = events.iter().map(|event| event.zone_id).collect();
    let mut shown = 0;
    for &zone in &zones {
        let goals: Vec<_> = steps(zone)
            .filter_map(|step| match step {
                Goal(goal) => Some(goal.id),
                _ => None,
            })
            .collect();
        shown += usize::from(!goals.is_empty());
        for step in steps(zone) {
            if let GoalOff(id) = step {
                assert!(goals.contains(id), "{zone}: goal {id} is never shown");
            }
        }
    }
    assert_eq!(shown, 100);
    let fans = steps(3034).filter(|step| matches!(step, Scene(scene) if scene.overlap));
    assert!(fans.count() > 40);
}

/// Every part that events open, break or wait for has HP for that stage.
#[test]
fn events_name_only_parts_that_exist() {
    use crate::DungeonEventAction::{PartBreak, PartOpen};
    let (events, _) = dungeon_events();
    let steps = events.iter().flat_map(|event| &event.tasks);
    let named = steps.filter_map(|task| match &task.action {
        PartOpen(step) => Some(step.at),
        PartBreak(part) => Some(*part),
        _ => None,
    });
    let waited = events.iter().filter_map(|event| match event.trigger {
        crate::DungeonEventTrigger::NpcPartBreak(part) => Some(part),
        _ => None,
    });
    assert_eq!(waited.clone().count(), 39);
    let mut opened = 0;
    for at in named.chain(waited) {
        let key = at.npc.key();
        let parts = tera_assets::npc_parts(key.hunting_zone_id, key.template_id);
        let part = parts.and_then(|parts| parts.get(&at.part));
        assert!(
            part.is_some_and(|part| part.stages.contains_key(&at.stage)),
            "{at:?}"
        );
        opened += 1;
    }
    assert!(opened > 100);
}

/// The champion of the arena 9830 stands in the client's map, 1,000 units below where his event
/// dropped him. At another height he would count as a second one and stand there from the start.
#[test]
fn the_champion_of_9830_waits_for_the_fifth_stage() {
    let (_, territories) = dungeon_events();
    let territory = territories.iter().find(|row| row.id == 83_000_071).unwrap();
    let champion = crate::QuestNpc {
        hunting_zone_id: 830,
        template_id: 2_000_104,
    };
    assert!(territory.stands_at(
        &territory.npcs[0],
        champion,
        [22_984.0, -130_320.0, 12_251.0],
        50.0
    ));
}
