// SPDX-License-Identifier: AGPL-3.0-only
//! Quest, quest actor, encounter and work-object lookups.

use super::*;

impl RuntimeCatalog {
    pub fn encounter_zones(&self) -> impl Iterator<Item = i32> + '_ {
        self.encounters.keys().copied()
    }

    pub fn encounter_stages(
        &self,
        zone: i32,
    ) -> impl Iterator<Item = ((i32, i32), &[EncounterSpawn])> {
        self.encounters
            .get(&zone)
            .into_iter()
            .flat_map(|stages| stages.iter().map(|(&key, rows)| (key, rows.as_slice())))
    }

    pub fn quest(&self, id: i32) -> Option<&JournalQuest> {
        self.quests.get(&id)
    }

    pub fn work_object(&self, template_id: i32) -> Option<&QuestWorkObject> {
        self.work_objects.get(&template_id)
    }

    pub fn work_objects(&self) -> impl Iterator<Item = &QuestWorkObject> {
        self.work_objects.values()
    }

    pub fn work_object_heading(&self, template_id: i32, pos: QuestPosition) -> Option<i16> {
        if let Some(door) = tera_assets::doors()
            .iter()
            .find(|door| door.template_id == template_id)
        {
            return Some(door.heading);
        }
        self.work_headings
            .get(&template_id)?
            .iter()
            .find_map(|&(position, heading)| (position == pos).then_some(heading))
    }

    /// The doors of `zone` as work objects.
    pub fn doors(&self, zone: i32) -> impl Iterator<Item = QuestWorkObject> {
        let place = |zone_id, [x, y, z]: [f32; 3]| QuestPosition { zone_id, x, y, z };
        tera_assets::doors()
            .iter()
            .filter(move |door| door.zone == zone)
            .map(move |door| QuestWorkObject {
                template_id: door.template_id,
                quest_id: door.quest,
                first_task: 0,
                last_task: 0,
                despawn_after_work: Some(false),
                prepare_ms: door.prepare_ms,
                interaction_distance: 0.0,
                locations: vec![place(door.zone, door.xyz)],
                social_motion_id: door.social,
                visual_npc: None,
                start_script_id: 0,
                end_script_id: 0,
                departure_script_id: door.script,
                departure_script_ms: door.script_ms,
                destination: Some(place(door.to_zone, door.to_xyz)),
                teleport_heading: None,
                grant_items: Vec::new(),
                teleport_id: 0,
                outcomes: Vec::new(),
            })
    }

    pub fn opening_quest(&self, zone: i32) -> Option<OpeningQuest> {
        self.opening_quests.get(&zone).copied()
    }

    /// Every quest collection template with its placements.
    pub fn quest_collections(&self) -> impl Iterator<Item = (i32, &[QuestPosition])> {
        self.quest_collections
            .iter()
            .map(|(&template, positions)| (template, positions.as_slice()))
    }

    pub fn quest_collection(&self, template_id: i32) -> &[QuestPosition] {
        self.quest_collections
            .get(&template_id)
            .map_or(&[], Vec::as_slice)
    }

    pub fn quests_for_npc(&self, npc: QuestNpc) -> impl Iterator<Item = &JournalQuest> {
        self.quests_by_npc
            .get(&npc)
            .into_iter()
            .flatten()
            .filter_map(|&id| self.quest(id))
    }

    pub fn chained_quests(&self, quest_id: i32) -> impl Iterator<Item = &JournalQuest> {
        self.quests.values().filter(move |quest| {
            quest.has_supported_task()
                && quest.prerequisites().any(|id| id == quest_id)
                && quest.start_npc.is_none()
                && quest.start_area.is_none()
                && !quest.requires_explicit_start
        })
    }

    pub fn quest_actors(&self, zone_id: i32) -> impl Iterator<Item = (usize, &QuestActor)> {
        self.quest_actors
            .iter()
            .enumerate()
            .filter(move |(_, actor)| actor.zone_id() == zone_id)
    }

    pub fn quest_actor(&self, index: usize) -> Option<&QuestActor> {
        self.quest_actors.get(index)
    }

    pub fn territory_quests(&self, zone: i32) -> impl Iterator<Item = &JournalQuest> {
        self.quests_by_territory
            .get(&zone)
            .into_iter()
            .flatten()
            .filter_map(|&id| self.quest(id))
    }
}
