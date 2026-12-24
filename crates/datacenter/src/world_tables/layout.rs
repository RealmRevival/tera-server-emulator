// SPDX-License-Identifier: AGPL-3.0-only

//! Relative paths shared by the build script, importer and inspection tools.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const TABLES: &[(&str, &str)] = &[
    ("dungeonEvents", "events/dungeon/events.tsv"),
    ("dungeonEvents_tasks", "events/dungeon/tasks.tsv"),
    (
        "dungeonEvents_tasks_action_killCount_npcs",
        "events/dungeon/kill_count_npcs.tsv",
    ),
    ("eventTerritories", "events/territories/territories.tsv"),
    ("fieldMissions", "events/missions/missions.tsv"),
    ("fieldMissions_clears", "events/missions/cleared_npcs.tsv"),
    ("fieldMissions_events", "events/missions/events.tsv"),
    ("fieldMissions_events_tasks", "events/missions/tasks.tsv"),
    (
        "fieldMissions_events_tasks_action_killCount_npcs",
        "events/missions/counted_npcs.tsv",
    ),
    ("fieldMissions_points", "events/missions/points.tsv"),
    (
        "fieldMissions_untouchable",
        "events/missions/untouchable_npcs.tsv",
    ),
    (
        "fieldMissions_territories",
        "events/missions/territories.tsv",
    ),
    (
        "fieldMissions_territories_routes",
        "events/missions/routes.tsv",
    ),
    (
        "fieldMissions_territories_npcs",
        "events/missions/territory_npcs.tsv",
    ),
    ("geoDoors", "geo/doors.tsv"),
    ("geoShuttles", "geo/shuttles.tsv"),
    ("geoShuttles_stops", "geo/shuttle_stops.tsv"),
    ("eventTerritories_npcs", "events/territories/npcs.tsv"),
    ("instanceQuests", "quests/instances/quests.tsv"),
    ("instanceQuests_stages", "quests/instances/stages.tsv"),
    (
        "instanceQuests_stages_area_fence",
        "quests/instances/stage_fence.tsv",
    ),
    (
        "instanceQuests_stages_consumedItems",
        "quests/instances/consumed_items.tsv",
    ),
    (
        "instanceQuests_stages_encounterSpawns",
        "quests/instances/encounter_spawns.tsv",
    ),
    (
        "instanceQuests_startArea_fence",
        "quests/instances/start_fence.tsv",
    ),
    (
        "instanceQuests_startingItems",
        "quests/instances/starting_items.tsv",
    ),
    ("lootBags", "loot/bags.tsv"),
    ("lootBags_items", "loot/items.tsv"),
    ("npcAggro", "npc/aggro/mappings.tsv"),
    ("npcAggro_profiles", "npc/aggro/profiles.tsv"),
    ("npcAiRelatives", "npc/ai_relatives.tsv"),
    ("npcBalloons", "npc/balloons/mappings.tsv"),
    ("npcBalloons_profiles", "npc/balloons/profiles.tsv"),
    ("npcCombatAi", "npc/combat_ai/mappings.tsv"),
    ("npcCombatAi_profiles", "npc/combat_ai/profiles.tsv"),
    ("npcCombatAi_profiles_attacks", "npc/combat_ai/attacks.tsv"),
    (
        "npcCombatAi_profiles_attacks_conditions",
        "npc/combat_ai/attack_conditions.tsv",
    ),
    (
        "npcCombatAi_profiles_attacks_nexts",
        "npc/combat_ai/attack_nexts.tsv",
    ),
    ("npcCombatAi_profiles_cuts", "npc/combat_ai/cuts.tsv"),
    (
        "npcCombatAi_profiles_cuts_conditions",
        "npc/combat_ai/cut_conditions.tsv",
    ),
    ("npcCombatAi_profiles_phases", "npc/combat_ai/phases.tsv"),
    (
        "npcCombatAi_profiles_phases_triggers",
        "npc/combat_ai/phase_triggers.tsv",
    ),
    (
        "npcCombatAi_profiles_phases_rage_triggers",
        "npc/combat_ai/rage_triggers.tsv",
    ),
    (
        "npcCombatAi_profiles_phases_rage_works",
        "npc/combat_ai/rage_works.tsv",
    ),
    (
        "npcCombatAi_profiles_phases_works",
        "npc/combat_ai/phase_works.tsv",
    ),
    (
        "npcCombatAi_profiles_rotations",
        "npc/combat_ai/rotations.tsv",
    ),
    (
        "npcCombatAi_profiles_rotations_turns",
        "npc/combat_ai/rotation_turns.tsv",
    ),
    ("npcCombatAi_profiles_spawns", "npc/combat_ai/spawns.tsv"),
    (
        "npcCombatAi_profiles_spawns_members",
        "npc/combat_ai/spawn_members.tsv",
    ),
    (
        "npcCombatAi_profiles_spawns_territories",
        "npc/combat_ai/spawn_territories.tsv",
    ),
    (
        "npcCombatAi_profiles_triggers",
        "npc/combat_ai/triggers.tsv",
    ),
    (
        "npcCombatAi_profiles_triggers_conditions",
        "npc/combat_ai/trigger_conditions.tsv",
    ),
    ("npcLoot", "npc/loot/mappings.tsv"),
    ("npcLoot_profiles", "npc/loot/profiles.tsv"),
    ("npcLoot_profiles_bags", "npc/loot/bags.tsv"),
    ("npcLoot_profiles_classBags", "npc/loot/class_bags.tsv"),
    ("npcParties", "npc/parties.tsv"),
    ("npcParties_members", "npc/party_members.tsv"),
    ("npcPatrols", "npc/patrols.tsv"),
    ("npcPerceptions", "npc/perception/mappings.tsv"),
    ("npcPerceptions_profiles", "npc/perception/profiles.tsv"),
    ("npcPhases", "npc/phases.tsv"),
    ("npcPlacements", "npc/placements.tsv"),
    ("npcRandomMoves", "npc/random_moves/mappings.tsv"),
    ("npcRandomMoves_profiles", "npc/random_moves/profiles.tsv"),
    ("openingQuests", "quests/opening.tsv"),
    ("teleports", "teleports.tsv"),
    ("workEffects", "work/effects.tsv"),
    ("workEffects_grantItems", "work/grant_items.tsv"),
    ("workEffects_outcomes", "work/outcomes.tsv"),
    (
        "workEffects_outcomes_abnormalities",
        "work/abnormalities.tsv",
    ),
    ("workEffects_outcomes_spawns", "work/spawns.tsv"),
    ("workHeadings", "work/headings.tsv"),
    ("workVisuals", "work/visuals.tsv"),
];

pub fn path(id: &str) -> io::Result<&'static str> {
    TABLES
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(_, path)| *path)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unregistered world table {id}"),
            )
        })
}

pub fn discover(root: &Path) -> io::Result<Vec<(&'static str, PathBuf)>> {
    fn visit(root: &Path, dir: &Path, files: &mut Vec<(&'static str, PathBuf)>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let file = entry.path();
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected link {}", file.display()),
                ));
            }
            if kind.is_dir() {
                visit(root, &file, files)?;
            } else if file.extension().is_some_and(|ext| ext == "tsv") {
                let relative = file.strip_prefix(root).unwrap();
                let Some(&(id, _)) = TABLES.iter().find(|(_, p)| Path::new(p) == relative) else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("unregistered table {}", file.display()),
                    ));
                };
                if !kind.is_file() || root.join(path(id)?) != file {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("invalid table {}", file.display()),
                    ));
                }
                files.push((id, file));
            }
        }
        Ok(())
    }
    let mut names = std::collections::BTreeSet::new();
    let mut paths = std::collections::BTreeSet::new();
    for &(id, relative) in TABLES {
        if !names.insert(id)
            || !paths.insert(relative.to_ascii_lowercase())
            || Path::new(relative)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid or duplicate table {id} ({relative})"),
            ));
        }
    }
    let mut files = Vec::new();
    visit(root, root, &mut files)?;
    files.sort();
    Ok(files)
}
