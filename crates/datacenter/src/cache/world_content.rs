// SPDX-License-Identifier: AGPL-3.0-only
//! Applying the world content overlay (NPC phases, AI, placements, quest stages).

use serde::de::{IntoDeserializer, value::MapDeserializer};
use serde_json::Value;

use super::*;
use crate::combat::WorldContentFile;

/// The sections of [`WorldContentWorkFile`]; the others are for the combat catalog.
const WORK_SECTIONS: [&str; 7] = [
    "workshop",
    "workVisuals",
    "workEffects",
    "workHeadings",
    "teleports",
    "instanceQuests",
    "openingQuests",
];

fn invalid(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldContentWorkFile {
    #[serde(default)]
    workshop: Workshop,
    #[serde(default)]
    work_visuals: Vec<WorldWorkVisual>,
    #[serde(default)]
    work_effects: Vec<WorldWorkEffect>,
    #[serde(default)]
    work_headings: Vec<WorldWorkHeading>,
    #[serde(default)]
    teleports: Vec<WorldTeleport>,
    #[serde(default)]
    instance_quests: Vec<WorldInstanceQuest>,
    #[serde(default)]
    opening_quests: Vec<OpeningQuest>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldInstanceQuest {
    quest_id: i32,
    #[serde(default)]
    starting_items: Vec<QuestItemAmount>,
    #[serde(default)]
    required_quest_id: i32,
    #[serde(default)]
    start_area: Option<WorldArea>,
    #[serde(default)]
    stages: Vec<WorldInstanceStage>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldInstanceStage {
    task_id: i32,
    #[serde(default)]
    consumed_items: Vec<QuestItemAmount>,
    #[serde(default)]
    area: Option<WorldArea>,
    #[serde(default)]
    movie_id: u32,
    #[serde(default)]
    destination: Option<WorldPos>,
    #[serde(default)]
    arrival_heading: Option<i16>,
    /// Item the task asks the player to use (a use-item task stripped from GF).
    #[serde(default)]
    use_item_id: u32,
    #[serde(default)]
    encounter_spawns: Vec<WorldEncounterSpawn>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldEncounterSpawn {
    npc: WorldNpcRef,
    position: WorldPos,
    #[serde(default)]
    heading: i16,
    #[serde(default)]
    delay_ms: u32,
    #[serde(default)]
    boss: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldArea {
    zone_id: i32,
    territory_id: i32,
    #[serde(default)]
    fence: Vec<WorldFenceVertex>,
    min_z: f32,
    max_z: f32,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldFenceVertex {
    x: f32,
    y: f32,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldWorkVisual {
    template_id: i32,
    npc: WorldNpcRef,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcRef {
    hunting_zone_id: u16,
    template_id: u32,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldWorkEffect {
    template_id: i32,
    #[serde(default)]
    quest_id: i32,
    #[serde(default)]
    first_task: i32,
    #[serde(default)]
    last_task: i32,
    #[serde(default)]
    teleport_id: i32,
    #[serde(default)]
    departure_script_id: u32,
    #[serde(default)]
    departure_script_ms: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    grant_items: Vec<QuestItemAmount>,
    #[serde(default, deserialize_with = "null_to_default")]
    outcomes: Vec<WorkOutcome>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldWorkHeading {
    template_id: i32,
    position: QuestPosition,
    heading: i16,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldTeleport {
    id: i32,
    #[serde(default)]
    destination: Option<WorldPos>,
    #[serde(default)]
    heading: Option<i16>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldPos {
    zone_id: i32,
    x: f32,
    y: f32,
    z: f32,
}

impl RuntimeCatalog {
    /// Applies a world-content JSON file; a missing file is not an error.
    pub fn load_world_content(&mut self, path: &Path) -> io::Result<()> {
        match fs::read_to_string(path) {
            Ok(text) => self.apply_world_content(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Applies the world-content tables tracked in `assets/world`.
    pub fn load_embedded_world_content(&mut self) -> io::Result<()> {
        self.apply_world_sections(crate::world_tables::embedded_sections())
    }

    /// Applies world content given as JSON text.
    pub fn apply_world_content(&mut self, text: &str) -> io::Result<()> {
        let sections: serde_json::Map<String, Value> = serde_json::from_str(text)?;
        self.apply_world_sections(sections.into_iter().map(Ok))
    }

    /// Reads each section into its own types before it takes the next one, so that the document
    /// is never in memory as a whole.
    fn apply_world_sections<N, S>(
        &mut self,
        sections: impl Iterator<Item = io::Result<(N, S)>>,
    ) -> io::Result<()>
    where
        N: AsRef<str>,
        S: for<'de> IntoDeserializer<'de, serde_json::Error>,
    {
        let mut work = Vec::new();
        let mut failed = None;
        let combat = sections.map_while(|section| match section {
            Ok((name, items)) => Some((name.as_ref().to_owned(), items)),
            Err(error) => {
                failed = Some(error);
                None
            }
        });
        let combat = combat.filter_map(|(name, items)| {
            if WORK_SECTIONS.contains(&name.as_str()) {
                work.push((name, items));
                return None;
            }
            Some((name, items))
        });
        let combat = WorldContentFile::deserialize(MapDeserializer::new(combat));
        if let Some(error) = failed {
            return Err(error);
        }
        self.combat.apply_world_content(combat.map_err(invalid)?)?;
        let work = MapDeserializer::new(work.into_iter());
        let content = WorldContentWorkFile::deserialize(work).map_err(invalid)?;
        let rules = content.workshop;
        let mut keys = std::collections::HashSet::new();
        if rules.revive_wear > 100
            || rules.pocket_cost < 0
            || rules.unbind_cost < 0
            || rules.repair_per_point < 0
            || rules.recipes.iter().any(|r| {
                !matches!(r.operation.as_str(), "combine" | "dismantle")
                    || r.input == r.output
                    || r.cost < 0
                    || [r.input, r.output, r.required, r.amount]
                        .iter()
                        .any(|&v| v == 0 || v > i32::MAX as u32)
                    || !keys.insert((&r.operation, r.input))
            })
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid workshop rule",
            ));
        }
        self.workshop = rules;
        for opening in content.opening_quests {
            if opening.zone_id > 0 && self.quests.contains_key(&opening.quest_id) {
                self.opening_quests.insert(opening.zone_id, opening);
            }
        }
        for placement in content.work_headings {
            if self
                .work_objects
                .get(&placement.template_id)
                .is_some_and(|work| work.locations.contains(&placement.position))
            {
                let headings = self.work_headings.entry(placement.template_id).or_default();
                headings.retain(|(pos, _)| *pos != placement.position);
                headings.push((placement.position, placement.heading));
            }
        }
        let teleports: HashMap<i32, (QuestPosition, Option<i16>)> = content
            .teleports
            .into_iter()
            .filter_map(|tp| {
                let dest = tp.destination?;
                Some((
                    tp.id,
                    (
                        QuestPosition {
                            zone_id: dest.zone_id,
                            x: dest.x,
                            y: dest.y,
                            z: dest.z,
                        },
                        tp.heading,
                    ),
                ))
            })
            .collect();
        for visual in content.work_visuals {
            if let Some(work) = self.work_objects.get_mut(&visual.template_id) {
                work.visual_npc = Some(QuestNpc {
                    hunting_zone_id: visual.npc.hunting_zone_id,
                    template_id: visual.npc.template_id,
                });
            }
        }
        for effect in content.work_effects {
            if let Some(work) = self.work_objects.get_mut(&effect.template_id) {
                if effect.quest_id > 0 {
                    work.quest_id = effect.quest_id;
                }
                if effect.first_task > 0 {
                    work.first_task = effect.first_task;
                }
                if effect.last_task > 0 {
                    work.last_task = effect.last_task;
                }
                if effect.departure_script_id > 0 {
                    work.departure_script_id = effect.departure_script_id;
                    work.departure_script_ms = effect.departure_script_ms;
                }
                if work.grant_items.is_empty() {
                    work.grant_items = effect.grant_items;
                }
                if work.outcomes.is_empty() {
                    work.outcomes = effect.outcomes;
                }
                if effect.teleport_id > 0 {
                    if let Some(&(dest, heading)) = teleports.get(&effect.teleport_id) {
                        work.teleport_id = effect.teleport_id;
                        work.destination = Some(dest);
                        if heading.is_some() {
                            work.teleport_heading = heading;
                        }
                    } else if work.destination.is_none() {
                        work.teleport_id = effect.teleport_id;
                    }
                }
            }
        }
        let mut territory_dirty = false;
        for instance in content.instance_quests {
            let Some(quest) = self.quests.get_mut(&instance.quest_id) else {
                continue;
            };
            if instance.required_quest_id > 0 {
                quest.required_quest_id = instance.required_quest_id;
            }
            if !instance.starting_items.is_empty() {
                quest.starting_items = instance.starting_items;
            }
            if let Some(area) = instance.start_area {
                quest.requires_explicit_start = false;
                quest.start_area = Some(QuestArea::new(
                    area.zone_id,
                    area.territory_id,
                    area.fence.into_iter().map(|v| (v.x, v.y)).collect(),
                    area.min_z,
                    area.max_z,
                ));
                territory_dirty = true;
            }
            for stage in instance.stages {
                let Some(task) = quest.tasks.iter_mut().find(|t| t.id == stage.task_id) else {
                    continue;
                };
                if !stage.consumed_items.is_empty() {
                    task.consumed_items = stage.consumed_items;
                }
                for spawn in stage.encounter_spawns {
                    let npc = QuestNpc {
                        hunting_zone_id: spawn.npc.hunting_zone_id,
                        template_id: spawn.npc.template_id,
                    };
                    let position = QuestPosition {
                        zone_id: spawn.position.zone_id,
                        x: spawn.position.x,
                        y: spawn.position.y,
                        z: spawn.position.z,
                    };
                    if self.combat.npc(npc).is_none() {
                        continue;
                    }
                    let entries = self
                        .encounters
                        .entry(position.zone_id)
                        .or_default()
                        .entry((instance.quest_id, stage.task_id))
                        .or_default();
                    let spawn = EncounterSpawn {
                        npc,
                        position,
                        heading: spawn.heading,
                        delay_ms: spawn.delay_ms,
                        boss: spawn.boss,
                    };
                    if !entries.contains(&spawn) {
                        entries.push(spawn);
                    }
                }
                if let Some(area) = stage.area {
                    let territory_id = area.territory_id;
                    task.kind = TaskKind::ReachArea as u8;
                    task.area = Some(QuestArea::new(
                        area.zone_id,
                        territory_id,
                        area.fence.into_iter().map(|v| (v.x, v.y)).collect(),
                        area.min_z,
                        area.max_z,
                    ));
                    if task.objectives.is_empty() {
                        task.objectives.push(JournalObjective {
                            targets: Vec::new(),
                            required_count: 1,
                            work_object_id: 0,
                            collection_id: 0,
                            item_id: 0,
                            territory_id,
                            credit_percents: Vec::new(),
                            skill_id: 0,
                            abnormality_id: 0,
                            battleground_id: 0,
                            social_id: 0,
                            dialog_text_id: 0,
                        });
                    } else {
                        for obj in &mut task.objectives {
                            if obj.territory_id == 0 {
                                obj.territory_id = territory_id;
                            }
                            if obj.required_count <= 0 {
                                obj.required_count = 1;
                            }
                        }
                    }
                    territory_dirty = true;
                }
                if stage.movie_id > 0 {
                    task.kind = TaskKind::Movie as u8;
                    task.movie_id = stage.movie_id;
                }
                if stage.use_item_id > 0 {
                    task.kind = TaskKind::UseItem as u8;
                    if let Some(goal) = task
                        .objectives
                        .iter_mut()
                        .find(|goal| goal.item_id == stage.use_item_id)
                    {
                        goal.required_count = goal.required_count.max(1);
                    } else {
                        task.objectives.push(JournalObjective {
                            targets: Vec::new(),
                            required_count: 1,
                            work_object_id: 0,
                            collection_id: 0,
                            item_id: stage.use_item_id,
                            territory_id: 0,
                            credit_percents: Vec::new(),
                            skill_id: 0,
                            abnormality_id: 0,
                            battleground_id: 0,
                            social_id: 0,
                            dialog_text_id: 0,
                        });
                    }
                }
                if let Some(dest) = stage.destination {
                    task.kind = TaskKind::Teleport as u8;
                    task.destination = Some(QuestPosition {
                        zone_id: dest.zone_id,
                        x: dest.x,
                        y: dest.y,
                        z: dest.z,
                    });
                    if stage.arrival_heading.is_some() {
                        task.arrival_heading = stage.arrival_heading;
                    }
                }
            }
            quest.validate_routes();
        }
        if territory_dirty {
            let mut quests_by_territory: HashMap<i32, Vec<i32>> = HashMap::new();
            for quest in self.quests.values() {
                let zones: std::collections::BTreeSet<_> = quest
                    .start_area
                    .iter()
                    .chain(quest.tasks.iter().filter_map(JournalTask::reach_area))
                    .map(|area| area.zone_id)
                    .collect();
                for zone in zones {
                    quests_by_territory
                        .entry(zone)
                        .or_default()
                        .push(quest.quest_id);
                }
            }
            for ids in quests_by_territory.values_mut() {
                ids.sort_unstable();
            }
            self.quests_by_territory = quests_by_territory;
        }
        Ok(())
    }
}
