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

    /// Whether any task asks to hit somebody with this skill.
    pub fn asks_to_hit_with(&self, skill: u32) -> bool {
        self.skills_to_hit_with
            .get_or_init(|| {
                let tasks = self.quests.values().flat_map(|quest| &quest.tasks);
                tasks
                    .filter(|task| task.kind() == TaskKind::SkillHit)
                    .flat_map(|task| &task.objectives)
                    .map(|goal| goal.skill_id)
                    .collect()
            })
            .contains(&skill)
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

    /// Whether some quest task sends the player to `npc`, villager or not.
    pub fn is_quest_contact(&self, npc: QuestNpc) -> bool {
        self.quest_contacts.contains(&npc)
    }

    /// The quests that begin by themselves for `who` on the map `zone`, missions first, then by
    /// level. `state` tells of a quest whether the character completed it, or `None` for one it
    /// never took.
    ///
    /// Nobody asks whether the quest has a giver as well: he offers it to whom it did not come to.
    /// One that opens a map begins on that map.
    pub fn beginning_quests(
        &self,
        who: Applicant,
        zone: i32,
        state: impl Fn(i32) -> Option<bool>,
    ) -> Vec<&JournalQuest> {
        let opens_elsewhere = |id: i32| {
            let mut opening = self.opening_quests.values().filter(|it| it.quest_id == id);
            opening.next().is_some_and(|it| it.zone_id != zone)
        };
        let mut quests: Vec<_> = self
            .quests
            .values()
            .filter(|quest| {
                state(quest.quest_id).is_none()
                    && quest.accepts(who)
                    && quest.prerequisites_met(|id| state(id) == Some(true))
                    && quest.begins_by_itself()
                    && !opens_elsewhere(quest.quest_id)
                    && self.marks_can_come(quest)
            })
            .collect();
        quests.sort_unstable_by_key(|quest| (!quest.is_mission, quest.min_level, quest.quest_id));
        quests
    }

    /// Whether everything `task` sends the player to lies outside of `dungeons`: its area, its
    /// people and monsters, its objects and plants. False when it sends nowhere, or to somebody
    /// whose place is not known.
    pub fn leads_out(&self, task: &JournalTask, dungeons: &[i32]) -> bool {
        let mut inside = Vec::new();
        inside.extend(
            task.reach_area()
                .map(|area| dungeons.contains(&area.zone_id)),
        );
        for npc in task.target_npcs() {
            let mut zones = dungeons.iter();
            let belongs = zones.any(|&zone| {
                self.combat
                    .hunting_zones(zone)
                    .contains(&npc.hunting_zone_id)
            });
            let spawns = self.combat.all_spawns();
            let mut placed = spawns
                .filter(|(_, spawn)| spawn.npc == npc)
                .map(|(zone, _)| zone)
                .peekable();
            if !belongs && placed.peek().is_none() {
                return false;
            }
            inside.push(belongs || placed.any(|zone| dungeons.contains(&zone)));
        }
        let objects = task.work_object_ids().filter_map(|id| self.work_object(id));
        let objects = objects.flat_map(|object| &object.locations);
        inside.extend(objects.map(|place| dungeons.contains(&place.zone_id)));
        let plants = task
            .collection_ids()
            .flat_map(|id| self.quest_collection(id));
        inside.extend(plants.map(|place| dungeons.contains(&place.zone_id)));
        !inside.is_empty() && !inside.contains(&true)
    }

    /// Whether the monsters of every abnormality task have a skill that gives the mark.
    /// Whether the giver of `quest` stands on a map that is no dungeon, so that everybody can ask
    /// for the quest again.
    pub fn giver_stands_outside(&self, quest: &JournalQuest) -> bool {
        let Some(giver) = quest.start_npc else {
            return false;
        };
        let placed = self.combat.all_spawns();
        placed
            .filter(|(zone, _)| tera_assets::dungeon_place(*zone).is_none())
            .any(|(_, spawn)| spawn.npc == giver)
    }

    /// Whether a card or a set of cards marks its owner with `mark` when somebody strikes.
    fn card_marks(&self, mark: u32) -> bool {
        let cards = self.cards.cards.iter().map(|card| &card.passivities);
        let sets = self.cards.sets.iter().map(|set| &set.passivities);
        let given: Vec<i32> = cards.chain(sets).flatten().copied().collect();
        let when_hit = [tera_assets::effects::PassivityEffectType::AbnormalityWhenHit];
        let mut brought = self.passive_answers(&given, &when_hit).into_iter();
        brought.any(|trigger| trigger.abnormality == mark)
    }

    pub(super) fn marks_can_come(&self, quest: &JournalQuest) -> bool {
        let marks = quest.tasks().iter().flat_map(|task| task.marks());
        marks.into_iter().all(|(npc, mark)| {
            let skills = self.combat.npc_attack_skills(npc).iter();
            let mut given = skills.flat_map(|skill| &skill.target_abnormalities);
            given.any(|given| given.abnormality_id == mark) || self.card_marks(mark)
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
