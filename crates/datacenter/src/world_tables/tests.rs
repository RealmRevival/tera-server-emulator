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
fn compiled_world_includes_each_curated_rule() {
    let world = embedded().unwrap();
    let curated = corrections().unwrap();
    assert_eq!(curated.as_object().unwrap().len(), 9);
    for (section, rows) in curated.as_object().unwrap() {
        for row in rows.as_array().unwrap() {
            let present = world[section].as_array().unwrap().iter().any(|candidate| {
                if section != "instanceQuests" {
                    return candidate == row;
                }
                row.as_object().unwrap().iter().all(|(field, value)| {
                    if field == "stages" {
                        candidate[field].as_array().is_some_and(|stages| {
                            value
                                .as_array()
                                .unwrap()
                                .iter()
                                .all(|stage| stages.contains(stage))
                        })
                    } else {
                        candidate[field] == *value
                    }
                })
            });
            assert!(present, "Missing correction in {section}: {row}");
        }
    }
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
