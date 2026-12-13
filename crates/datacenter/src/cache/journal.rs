// SPDX-License-Identifier: AGPL-3.0-only
//! Quest and quest task rules: objectives, deliveries, branches and rewards.

use super::*;

impl JournalQuest {
    pub fn prerequisites(&self) -> impl Iterator<Item = i32> + '_ {
        std::iter::once(self.required_quest_id)
            .chain(self.required_quest_ids.iter().copied())
            .filter(|&id| id > 0)
    }

    /// Turn-ins allowed when the quest repeats: `Some(0)` without limit, `None` when it does not.
    pub fn repeat_limit(&self) -> Option<u32> {
        let task = self.final_task()?;
        (task.kind() == TaskKind::RepeatHunt).then_some(task.repeat_limit)
    }

    pub fn final_task(&self) -> Option<&JournalTask> {
        let mut current = self.tasks.first()?;
        // Supported branches converge, so the first branch reaches the final task.
        while let Some(next) = current
            .next_id
            .or_else(|| current.branches.first().map(|branch| branch.next_id))
        {
            if next <= current.id {
                return None;
            }
            current = self.tasks.iter().find(|task| task.id == next)?;
        }
        Some(current)
    }

    pub fn turn_in_npc(&self) -> Option<QuestNpc> {
        self.turn_in_npc_at(0)
    }

    pub fn turn_in_npc_at(&self, ending: i32) -> Option<QuestNpc> {
        let task = self.task(ending)?;
        match task.kind() {
            kind if kind.is_contact() => task.objectives.first()?.targets.first().copied(),
            kind if kind.delivers() => task.delivery_npc(),
            TaskKind::RepeatHunt => task.turn_in_npc.or(self.start_npc),
            TaskKind::WorkObject | TaskKind::Movie | TaskKind::Teleport => None,
            _ => self.start_npc,
        }
    }

    pub fn terminal_delivery(&self, ending: i32) -> Option<&JournalTask> {
        self.task(ending).filter(|task| {
            task.kind == 7 && task.next_id.is_none() && !task.consumed_items.is_empty()
        })
    }

    pub fn reward(&self, group: i32) -> Option<&QuestReward> {
        self.rewards.get(group.checked_sub(1)? as usize)?.as_ref()
    }

    pub fn final_reward(&self) -> Option<&QuestReward> {
        self.final_reward_at(0)
    }

    pub fn final_reward_at(&self, ending: i32) -> Option<&QuestReward> {
        let task = self.task(ending)?;
        self.reward(task.reward_group).or_else(|| {
            (self.rewards.len() == 1 && self.tasks.iter().all(|task| task.reward_group == 0))
                .then(|| self.rewards[0].as_ref())
                .flatten()
        })
    }

    pub fn story_dialog(&self, step: i32, npc: QuestNpc) -> Option<&JournalTask> {
        let task = if step == 0 {
            self.final_task()?
        } else {
            self.task(step)?
        };
        (task.dialog_text_id > 0 && task.supports_dialog(npc)).then_some(task)
    }

    pub fn crosses_area(&self, before: Option<(i32, [f32; 3])>, now: (i32, [f32; 3])) -> bool {
        self.start_area
            .iter()
            .chain(self.tasks.iter().filter_map(JournalTask::reach_area))
            .any(|area| area.entered(before, now))
    }

    pub fn contains_area(&self, now: (i32, [f32; 3])) -> bool {
        self.start_area
            .iter()
            .chain(self.tasks.iter().filter_map(JournalTask::reach_area))
            .any(|area| area.contains(now))
    }

    pub fn has_supported_task(&self) -> bool {
        !self.unavailable && !self.blocked_routes && self.tasks.iter().any(|task| task.kind != 0)
    }

    /// Check only reachable tasks. Every branch must lead forward to a supported ending.
    /// The original options remain intact so a later world overlay can repair a route.
    pub(super) fn validate_routes(&mut self) {
        if !self.tasks.iter().any(|t| t.kind() == TaskKind::Branch) {
            self.blocked_routes = false;
            return;
        }
        let mut pending = vec![self.tasks[0].id];
        let mut visited = std::collections::HashSet::new();
        self.blocked_routes = true;
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            let Some(task) = self.task(id) else { return };
            match task.kind() {
                TaskKind::Unsupported => return,
                TaskKind::Branch => {
                    if task.branches.is_empty() || task.branches.iter().any(|b| b.next_id <= id) {
                        return;
                    }
                    pending.extend(task.branches.iter().map(|b| b.next_id));
                }
                _ => {
                    if let Some(next) = task.next_id {
                        if next <= id {
                            return;
                        }
                        pending.push(next);
                    }
                }
            }
        }
        self.blocked_routes = false;
    }

    pub fn first_task(&self) -> Option<&JournalTask> {
        self.tasks.first()
    }

    pub fn task(&self, id: i32) -> Option<&JournalTask> {
        if id > 0 {
            return self.tasks.iter().find(|task| task.id == id);
        }
        let mut current = self.tasks.first()?;
        // Supported branches converge, so the first branch reaches the final task.
        while let Some(next) = current
            .next_id
            .or_else(|| current.branches.first().map(|branch| branch.next_id))
        {
            if next <= current.id {
                return None;
            }
            current = self.tasks.iter().find(|task| task.id == next)?;
        }
        Some(current)
    }
}

impl JournalTask {
    pub fn kind(&self) -> TaskKind {
        TaskKind::from_number(self.kind)
    }

    /// The branch NPC of a branch task.
    pub fn branch_npc(&self) -> Option<QuestNpc> {
        (self.kind() == TaskKind::Branch)
            .then(|| self.objectives.first()?.targets.first().copied())
            .flatten()
    }

    /// Picks an automatic branch from `roll` in `0..100` by the branches' weights; with no
    /// weights the first branch is taken.
    pub fn automatic_branch(&self, roll: u32) -> Option<i32> {
        let total: u64 = self
            .branches
            .iter()
            .map(|branch| u64::from(branch.percent))
            .sum();
        if total == 0 {
            return self.branches.first().map(|branch| branch.next_id);
        }
        let mut point = u64::from(roll % 100) * total / 100;
        for branch in &self.branches {
            let weight = u64::from(branch.percent);
            if point < weight {
                return Some(branch.next_id);
            }
            point -= weight;
        }
        self.branches.last().map(|branch| branch.next_id)
    }

    /// The delivery NPC of a hunt-and-deliver task.
    pub fn delivery_npc(&self) -> Option<QuestNpc> {
        self.kind()
            .delivers()
            .then(|| self.objectives.last()?.targets.first().copied())
            .flatten()
    }

    /// Items a hunt-and-deliver task collects before its delivery.
    pub fn collect_target(&self) -> i32 {
        self.objectives
            .iter()
            .take(self.objectives.len().saturating_sub(1))
            .map(|objective| objective.required_count.max(0))
            .sum()
    }

    /// Objectives the client tracks: a hunt-and-deliver task shows only its collections.
    pub fn tracked_objectives(&self) -> usize {
        if self.kind().delivers() {
            self.objectives.len().saturating_sub(1)
        } else {
            self.objectives.len()
        }
    }

    /// Chance in percent that killing `npc` credits objective `index`.
    pub fn kill_credit_percent(&self, index: i32, npc: QuestNpc) -> u32 {
        let Some(objective) = usize::try_from(index)
            .ok()
            .and_then(|index| self.objectives.get(index))
        else {
            return 0;
        };
        objective
            .targets
            .iter()
            .position(|&target| target == npc)
            .and_then(|position| objective.credit_percents.get(position))
            .map_or(100, |&percent| u32::from(percent).min(100))
    }

    pub fn dialog_text_id(&self) -> u32 {
        self.dialog_text_id
    }

    pub fn supports_dialog(&self, npc: QuestNpc) -> bool {
        self.objectives
            .iter()
            .any(|objective| objective.targets.contains(&npc))
    }

    pub fn target_npcs(&self) -> impl Iterator<Item = QuestNpc> + '_ {
        self.objectives
            .iter()
            .flat_map(|objective| objective.targets.iter().copied())
    }

    pub fn incomplete_target_npcs(&self, counts: &[i32]) -> Vec<QuestNpc> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        if self.kind().delivers() {
            let collections = self.objectives.len().saturating_sub(1);
            let collected =
                self.objectives[..collections]
                    .iter()
                    .enumerate()
                    .all(|(index, goal)| {
                        counts.get(index).copied().unwrap_or(0) >= goal.required_count
                    });
            if collected {
                return self.delivery_npc().into_iter().collect();
            }
        }
        for (index, objective) in self.objectives.iter().enumerate() {
            if matches!(
                self.kind(),
                TaskKind::Kill
                    | TaskKind::HuntDeliver
                    | TaskKind::RepeatHunt
                    | TaskKind::HuntCollect
            ) && counts.get(index).copied().unwrap_or(0) >= objective.required_count
            {
                continue;
            }
            if self.kind().delivers() && index + 1 == self.objectives.len() {
                continue;
            }
            for &npc in &objective.targets {
                if seen.insert(npc) {
                    out.push(npc);
                }
            }
        }
        out
    }

    pub fn objectives(&self) -> usize {
        self.objectives.len()
    }

    pub fn delivers_work_sample(&self) -> bool {
        self.kind() == TaskKind::DeliverWorkSample
    }

    pub fn reach_area(&self) -> Option<&QuestArea> {
        self.area
            .as_ref()
            .filter(|_| self.kind() == TaskKind::ReachArea)
    }

    pub fn target_count(&self) -> Option<i32> {
        self.objectives.iter().try_fold(0i32, |total, objective| {
            total.checked_add(objective.required_count.max(0))
        })
    }

    pub fn territory_credits(&self, territory: i32) -> Vec<(i32, i32)> {
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| goal.territory_id == territory && goal.required_count > 0)
            .map(|(index, goal)| (index as i32, goal.required_count))
            .collect()
    }

    pub fn contact_credits(&self, npc: QuestNpc) -> Vec<(i32, i32)> {
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, objective)| {
                objective.targets.contains(&npc) && objective.required_count > 0
            })
            .map(|(index, objective)| (index as i32, objective.required_count))
            .collect()
    }

    pub fn work_object_ids(&self) -> impl Iterator<Item = i32> + '_ {
        self.objectives.iter().filter_map(|objective| {
            (objective.work_object_id > 0).then_some(objective.work_object_id)
        })
    }

    pub fn work_object_credits(&self, work_object_id: i32) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::WorkObject {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, objective)| {
                objective.work_object_id == work_object_id && objective.required_count > 0
            })
            .map(|(index, objective)| (index as i32, objective.required_count))
            .collect()
    }

    /// Objectives a kill of `npc` advances, with each objective's required count as the cap.
    pub fn kill_credits(&self, npc: QuestNpc) -> Vec<(i32, i32)> {
        let collections = match self.kind() {
            TaskKind::Kill | TaskKind::RepeatHunt | TaskKind::HuntCollect => self.objectives.len(),
            TaskKind::HuntDeliver => self.objectives.len().saturating_sub(1),
            _ => return Vec::new(),
        };
        self.objectives
            .iter()
            .take(collections)
            .enumerate()
            .filter(|(_, objective)| {
                objective.targets.contains(&npc) && objective.required_count > 0
            })
            .map(|(index, objective)| (index as i32, objective.required_count))
            .collect()
    }

    /// The credit a scripted event's `updateQuest` step gives a dungeon-event task.
    pub fn dungeon_event_credits(&self) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::DungeonEvent {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .map(|(index, objective)| (index as i32, objective.required_count.max(1)))
            .collect()
    }

    /// The delivery credit of a hunt-and-deliver task, once `progress` holds every item.
    pub fn delivery_credits(&self, npc: QuestNpc, progress: i32) -> Vec<(i32, i32)> {
        if self.delivery_npc() != Some(npc) || progress < self.collect_target() {
            return Vec::new();
        }
        vec![(self.objectives.len() as i32 - 1, 1)]
    }

    pub fn collection_ids(&self) -> impl Iterator<Item = i32> + '_ {
        matches!(self.kind(), TaskKind::Gather | TaskKind::GatherDeliver)
            .then(|| {
                self.objectives
                    .iter()
                    .map(|goal| goal.collection_id)
                    .filter(|&id| id > 0)
            })
            .into_iter()
            .flatten()
    }

    /// Objectives a gather of `collection_id` advances, capped at their required counts.
    pub fn gather_credits(&self, collection_id: i32) -> Vec<(i32, i32)> {
        if !matches!(self.kind(), TaskKind::Gather | TaskKind::GatherDeliver) || collection_id <= 0
        {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| goal.collection_id == collection_id && goal.required_count > 0)
            .map(|(index, goal)| (index as i32, goal.required_count))
            .collect()
    }

    /// Objectives a use of `item_id` advances in a condition task.
    pub fn condition_item_credits(&self, item_id: u32) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::ConditionUseItem || item_id == 0 {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| goal.item_id == item_id && goal.required_count > 0)
            .map(|(index, goal)| (index as i32, goal.required_count))
            .collect()
    }

    /// Objectives learning `skill_id` completes in a condition task.
    pub fn learned_skill_credits(&self, skill_id: u32) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::ConditionLearnSkill || skill_id == 0 {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| goal.skill_id == skill_id && goal.required_count > 0)
            .map(|(index, goal)| (index as i32, goal.required_count))
            .collect()
    }

    /// Objectives an abnormality task completes when the player puts `abnormality_id` on a
    /// monster of template `npc`.
    pub fn abnormality_credits(&self, npc: QuestNpc, abnormality_id: u32) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::Abnormality {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| {
                goal.abnormality_id == abnormality_id
                    && goal.targets.contains(&npc)
                    && goal.required_count > 0
            })
            .map(|(index, goal)| (index as i32, goal.required_count))
            .collect()
    }

    pub fn use_item_credits(&self, item_id: u32) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::UseItem || item_id == 0 {
            return Vec::new();
        }
        let matches_ingredient = self.consumed_items.iter().any(|c| c.item_id == item_id);
        let matches_objective = self.objectives.iter().any(|goal| goal.item_id == item_id);
        if !matches_objective && !matches_ingredient {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| {
                goal.required_count > 0 && (matches_ingredient || goal.item_id == item_id)
            })
            .map(|(index, _)| (index as i32, 1))
            .collect()
    }

    pub fn matches_deliver_item(&self, item_id: u32) -> bool {
        self.kind() == TaskKind::DeliverItem
            && item_id != 0
            && self.objectives.iter().any(|goal| goal.item_id == item_id)
    }
}

#[cfg(test)]
mod journal_task_tests {
    use super::*;

    fn quest(json: &str) -> JournalQuest {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn kill_credits_cap_each_objective_at_its_required_count() {
        let quest = quest(
            r#"{"QuestId":1,"IsMission":false,"Tasks":[{"Id":1,"Kind":2,"Objectives":[
                {"Targets":[{"HuntingZoneId":2,"TemplateId":7}],"RequiredCount":5}]}]}"#,
        );
        let wolf = QuestNpc {
            hunting_zone_id: 2,
            template_id: 7,
        };
        assert_eq!(quest.task(1).unwrap().kill_credits(wolf), [(0, 5)]);
    }

    #[test]
    fn branch_routes_recover_only_when_all_targets_are_supported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("quests.json"),
            r#"[{"QuestId":7,"IsMission":true,"Tasks":[
            {"Id":1,"Kind":16,"Branches":[{"NextId":2},{"NextId":3}]},
            {"Id":2,"Kind":1,"NextId":4},{"Id":3,"Kind":0,"NextId":4},
            {"Id":4,"Kind":1}]}]"#,
        )
        .unwrap();
        let mut catalog = RuntimeCatalog::from_cache(dir.path()).unwrap();
        assert!(!catalog.quest(7).unwrap().has_supported_task());
        catalog
            .apply_world_content(
                r#"{"instanceQuests":[{"questId":7,"stages":[
            {"taskId":3,"movieId":42}]}]}"#,
            )
            .unwrap();
        let q = catalog.quests.get_mut(&7).unwrap();
        assert!(q.has_supported_task());
        assert_eq!(q.tasks[0].branches.len(), 2);
        for id in [1, 99] {
            q.tasks[2].next_id = Some(id);
            q.validate_routes();
            assert!(!q.has_supported_task());
        }
        q.tasks[2].next_id = Some(4);
        q.tasks[0].branches.clear();
        q.validate_routes();
        assert!(!q.has_supported_task());
    }

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn gf_branch_routes_after_world_stages() {
        let dir = std::env::var_os("TERA_TEST_CATALOG")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
            });
        let mut catalog = RuntimeCatalog::load(&dir).unwrap();
        let blocked: Vec<_> = catalog
            .quests
            .values()
            .filter(|q| q.blocked_routes)
            .map(|q| q.quest_id)
            .collect();
        catalog.load_embedded_world_content().unwrap();
        let mut restored: Vec<_> = blocked
            .into_iter()
            .filter(|&id| catalog.quest(id).unwrap().has_supported_task())
            .collect();
        restored.sort_unstable();
        eprintln!("Restored routes: {restored:?}");
        for id in [801, 3901, 4001] {
            assert!(restored.contains(&id));
        }
    }

    #[test]
    fn world_content_restores_stripped_teleport_movie_and_use_item_tasks() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("quests.json"),
            r#"[{"QuestId":7,"IsMission":false,"Tasks":[
                {"Id":1,"NextId":2,"Kind":0},
                {"Id":2,"NextId":3,"Kind":0},
                {"Id":3,"NextId":4,"Kind":0,"Objectives":[{"ItemId":500,"RequiredCount":1}]},
                {"Id":4,"Kind":0}]}]"#,
        )
        .unwrap();
        let overlay = directory.path().join("world.json");
        std::fs::write(
            &overlay,
            r#"{"instanceQuests":[{"questId":7,"stages":[
                {"taskId":1,"destination":{"zoneId":5,"x":1,"y":2,"z":3},"arrivalHeading":3640},
                {"taskId":2,"movieId":3004},
                {"taskId":3,"useItemId":500},
                {"taskId":4,"useItemId":600}]}]}"#,
        )
        .unwrap();
        let mut catalog = RuntimeCatalog::from_cache(directory.path()).unwrap();
        catalog.load_world_content(&overlay).unwrap();
        let quest = catalog.quest(7).unwrap();
        let teleport = quest.task(1).unwrap();
        assert_eq!(teleport.kind(), TaskKind::Teleport);
        assert_eq!(teleport.arrival_heading, Some(3640));
        assert!(teleport.destination.is_some_and(|dest| dest.zone_id == 5));
        assert_eq!(quest.task(2).unwrap().kind(), TaskKind::Movie);
        assert_eq!(quest.task(3).unwrap().kind(), TaskKind::UseItem);
        assert_eq!(quest.task(3).unwrap().target_count(), Some(1));
        // A use-item task without the objective gains it.
        assert_eq!(quest.task(4).unwrap().kind(), TaskKind::UseItem);
        assert!(
            quest
                .task(4)
                .unwrap()
                .objectives
                .iter()
                .any(|goal| goal.item_id == 600)
        );
    }

    #[test]
    fn hunt_collect_credits_kills_with_their_chance_and_needs_no_delivery() {
        let quest = quest(
            r#"{"QuestId":203,"IsMission":false,"Tasks":[{"Id":4,"Kind":17,"Objectives":[
                {"Targets":[{"HuntingZoneId":2,"TemplateId":259}],"RequiredCount":3,
                 "CreditPercents":[40]}]}]}"#,
        );
        let task = quest.task(4).unwrap();
        assert_eq!(task.kind(), TaskKind::HuntCollect);
        let monster = QuestNpc {
            hunting_zone_id: 2,
            template_id: 259,
        };
        assert_eq!(task.kill_credits(monster), [(0, 3)]);
        assert_eq!(task.kill_credit_percent(0, monster), 40);
        assert_eq!(task.tracked_objectives(), 1);
        assert!(task.incomplete_target_npcs(&[3]).is_empty());
        assert!(task.dungeon_event_credits().is_empty());
    }

    #[test]
    fn abnormality_tasks_need_the_abnormality_on_the_listed_monster() {
        let quest = quest(
            r#"{"QuestId":604,"IsMission":false,"Tasks":[{"Id":3,"Kind":19,"Objectives":[
                {"Targets":[{"HuntingZoneId":420,"TemplateId":4000}],"RequiredCount":1,
                 "AbnormalityId":70455}]}]}"#,
        );
        let task = quest.task(3).unwrap();
        let monster = QuestNpc {
            hunting_zone_id: 420,
            template_id: 4000,
        };
        assert_eq!(task.abnormality_credits(monster, 70455), [(0, 1)]);
        assert!(task.abnormality_credits(monster, 70456).is_empty());
        let other = QuestNpc {
            hunting_zone_id: 420,
            template_id: 4001,
        };
        assert!(task.abnormality_credits(other, 70455).is_empty());
    }

    #[test]
    fn dungeon_event_tasks_take_only_the_event_credit() {
        let quest = quest(
            r#"{"QuestId":46901,"IsMission":false,"Tasks":[{"Id":6,"Kind":18,"Objectives":[
                {"RequiredCount":1}]}]}"#,
        );
        let task = quest.task(6).unwrap();
        assert_eq!(task.kind(), TaskKind::DungeonEvent);
        assert_eq!(task.dungeon_event_credits(), [(0, 1)]);
        let anyone = QuestNpc {
            hunting_zone_id: 1,
            template_id: 1,
        };
        assert!(task.kill_credits(anyone).is_empty());
    }

    #[test]
    fn hunt_delivery_collects_then_delivers_to_its_npc() {
        let quest = quest(
            r#"{"QuestId":223,"IsMission":false,"Tasks":[{"Id":1,"Kind":11,"Objectives":[
                {"Targets":[{"HuntingZoneId":2,"TemplateId":57},{"HuntingZoneId":2,"TemplateId":7}],
                 "RequiredCount":7,"CreditPercents":[90,80]},
                {"Targets":[{"HuntingZoneId":202,"TemplateId":1031}],"RequiredCount":1}]}]}"#,
        );
        let task = quest.task(1).unwrap();
        let monster = QuestNpc {
            hunting_zone_id: 2,
            template_id: 7,
        };
        let npc = QuestNpc {
            hunting_zone_id: 202,
            template_id: 1031,
        };
        assert_eq!(task.kill_credits(monster), [(0, 7)]);
        assert!(task.kill_credits(npc).is_empty());
        assert_eq!(task.kill_credit_percent(0, monster), 80);
        assert_eq!(task.target_count(), Some(8));
        assert_eq!(task.tracked_objectives(), 1);
        assert!(task.delivery_credits(npc, 6).is_empty());
        assert_eq!(task.delivery_credits(npc, 7), [(1, 1)]);
        assert!(task.delivery_credits(monster, 7).is_empty());
        assert_eq!(task.incomplete_target_npcs(&[3, 0]).len(), 2);
        assert!(task.incomplete_target_npcs(&[7, 0]) == [npc]);
        assert!(quest.turn_in_npc() == Some(npc));
    }

    #[test]
    fn gather_delivery_requires_the_collection_count_and_the_delivery_npc() {
        let quest = quest(
            r#"{"QuestId":1,"IsMission":false,"Tasks":[{"Id":1,"Kind":13,"Objectives":[
                {"CollectionId":42,"RequiredCount":3},
                {"Targets":[{"HuntingZoneId":2,"TemplateId":7}],"RequiredCount":1}]}]}"#,
        );
        let task = quest.task(1).unwrap();
        let npc = QuestNpc {
            hunting_zone_id: 2,
            template_id: 7,
        };
        assert_eq!(task.collection_ids().collect::<Vec<_>>(), [42]);
        assert_eq!(task.gather_credits(42), [(0, 3)]);
        assert!(task.gather_credits(43).is_empty());
        assert!(task.delivery_credits(npc, 2).is_empty());
        assert_eq!(task.delivery_credits(npc, 3), [(1, 1)]);
    }

    #[test]
    fn item_and_skill_conditions_require_their_own_trigger() {
        let quest = quest(
            r#"{"QuestId":1,"IsMission":false,"Tasks":[
                {"Id":1,"Kind":14,"Objectives":[{"ItemId":500,"RequiredCount":2}]},
                {"Id":2,"Kind":15,"Objectives":[{"SkillId":500,"RequiredCount":1}]}]}"#,
        );
        let item = quest.task(1).unwrap();
        let skill = quest.task(2).unwrap();
        assert_eq!(item.condition_item_credits(500), [(0, 2)]);
        assert!(item.condition_item_credits(501).is_empty());
        assert!(item.learned_skill_credits(500).is_empty());
        assert_eq!(skill.learned_skill_credits(500), [(0, 1)]);
        assert!(skill.learned_skill_credits(501).is_empty());
        assert!(skill.condition_item_credits(500).is_empty());
    }
}
