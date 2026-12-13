// SPDX-License-Identifier: AGPL-3.0-only

//! Relative paths shared by the build script, importer and inspection tools.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const TABLES: &[(&str, &str)] = &[
    ("dungeonEvents", "dungeonEvents.tsv"),
    ("dungeonEvents_tasks", "dungeonEvents_tasks.tsv"),
    (
        "dungeonEvents_tasks_action_killCount_npcs",
        "dungeonEvents_tasks_action_killCount_npcs.tsv",
    ),
    ("eventTerritories", "eventTerritories.tsv"),
    ("eventTerritories_npcs", "eventTerritories_npcs.tsv"),
    ("instanceQuests", "instanceQuests.tsv"),
    ("instanceQuests_stages", "instanceQuests_stages.tsv"),
    (
        "instanceQuests_stages_area_fence",
        "instanceQuests_stages_area_fence.tsv",
    ),
    (
        "instanceQuests_stages_consumedItems",
        "instanceQuests_stages_consumedItems.tsv",
    ),
    (
        "instanceQuests_stages_encounterSpawns",
        "instanceQuests_stages_encounterSpawns.tsv",
    ),
    (
        "instanceQuests_startArea_fence",
        "instanceQuests_startArea_fence.tsv",
    ),
    (
        "instanceQuests_startingItems",
        "instanceQuests_startingItems.tsv",
    ),
    ("lootBags", "lootBags.tsv"),
    ("lootBags_items", "lootBags_items.tsv"),
    ("npcAggro", "npcAggro.tsv"),
    ("npcAggro_profiles", "npcAggro_profiles.tsv"),
    ("npcBalloons", "npcBalloons.tsv"),
    ("npcBalloons_profiles", "npcBalloons_profiles.tsv"),
    ("npcCombatAi", "npcCombatAi.tsv"),
    ("npcCombatAi_profiles", "npcCombatAi_profiles.tsv"),
    (
        "npcCombatAi_profiles_attacks",
        "npcCombatAi_profiles_attacks.tsv",
    ),
    (
        "npcCombatAi_profiles_attacks_conditions",
        "npcCombatAi_profiles_attacks_conditions.tsv",
    ),
    (
        "npcCombatAi_profiles_triggers",
        "npcCombatAi_profiles_triggers.tsv",
    ),
    (
        "npcCombatAi_profiles_triggers_conditions",
        "npcCombatAi_profiles_triggers_conditions.tsv",
    ),
    ("npcLoot", "npcLoot.tsv"),
    ("npcLoot_profiles", "npcLoot_profiles.tsv"),
    ("npcLoot_profiles_bags", "npcLoot_profiles_bags.tsv"),
    ("npcPatrols", "npcPatrols.tsv"),
    ("npcPerceptions", "npcPerceptions.tsv"),
    ("npcPerceptions_profiles", "npcPerceptions_profiles.tsv"),
    ("npcPhases", "npcPhases.tsv"),
    ("npcPlacements", "npcPlacements.tsv"),
    ("npcRandomMoves", "npcRandomMoves.tsv"),
    ("npcRandomMoves_profiles", "npcRandomMoves_profiles.tsv"),
    ("openingQuests", "openingQuests.tsv"),
    ("teleports", "teleports.tsv"),
    ("workEffects", "workEffects.tsv"),
    ("workEffects_grantItems", "workEffects_grantItems.tsv"),
    ("workEffects_outcomes", "workEffects_outcomes.tsv"),
    (
        "workEffects_outcomes_abnormalities",
        "workEffects_outcomes_abnormalities.tsv",
    ),
    (
        "workEffects_outcomes_spawns",
        "workEffects_outcomes_spawns.tsv",
    ),
    ("workHeadings", "workHeadings.tsv"),
    ("workVisuals", "workVisuals.tsv"),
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
    let mut files = Vec::new();
    visit(root, root, &mut files)?;
    files.sort();
    Ok(files)
}
