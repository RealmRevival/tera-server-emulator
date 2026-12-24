// SPDX-License-Identifier: AGPL-3.0-only
//! Quest and quest task rules: objectives, deliveries, branches and rewards.

use super::*;

impl JournalQuest {
    pub fn prerequisites(&self) -> impl Iterator<Item = i32> + '_ {
        std::iter::once(self.required_quest_id)
            .chain(self.required_quest_ids.iter().copied())
            .filter(|&id| id > 0)
    }

    /// Whether a character meets the conditions of the quest (`수행조건`), its prerequisites aside.
    pub fn accepts(&self, who: Applicant) -> bool {
        who.level >= self.min_level
            && (self.max_level == 0 || who.level <= self.max_level)
            && who.item_level >= self.min_item_level as f32
            && (self.classes.is_empty() || self.classes.contains(&who.class))
            && (self.races.is_empty() || self.races.contains(&who.race))
    }

    /// Whether its giver has the quest for `who` now. `state` tells of a quest whether the
    /// character completed it, or `None` for one it never took.
    pub fn is_offered(&self, who: Applicant, state: impl Fn(i32) -> Option<bool>) -> bool {
        state(self.quest_id).is_none()
            && self.has_supported_task()
            && !self.festival
            && self.accepts(who)
            && self.prerequisites_met(|id| state(id) == Some(true))
    }

    /// Whether the completed quests open this one: all prerequisites, or one of them where the
    /// quest says so.
    pub fn prerequisites_met(&self, completed: impl Fn(i32) -> bool) -> bool {
        let mut required = self.prerequisites();
        if self.any_prerequisite {
            required.next().is_none_or(&completed) || required.any(completed)
        } else {
            required.all(completed)
        }
    }

    /// Whether the quest starts on its own as soon as its conditions hold: `즉시수주` says so, and
    /// so does a prerequisite without anybody who would hand it out. A quest nobody asked for has
    /// to run in every task. Festivals start their own.
    pub fn begins_by_itself(&self) -> bool {
        let follows = self.prerequisites().next().is_some();
        let mut tasks = self.tasks.iter();
        self.start_area.is_none()
            && !self.requires_explicit_start
            && !self.festival
            && self.has_supported_task()
            && (follows && self.start_npc.is_none() || self.starts_itself)
            && tasks.all(|task| task.kind() != TaskKind::Unsupported)
    }

    /// Whether some task uses, delivers or takes `item`.
    pub fn needs_item(&self, item: u32) -> bool {
        self.tasks.iter().any(|task| {
            let mut taken = task.consumed_items.iter();
            let mut goals = task.objectives.iter();
            taken.any(|taken| taken.item_id == item) || goals.any(|goal| goal.item_id == item)
        })
    }

    /// What the character must still have at `task` of what the quest gave it before: the items
    /// the task takes or wants used, at most as many as the start and the earlier tasks gave.
    pub fn items_due(&self, task: i32) -> Vec<QuestItemAmount> {
        let Some(active) = self.task(task) else {
            return Vec::new();
        };
        let uses = matches!(
            active.kind(),
            TaskKind::UseItem | TaskKind::ConditionUseItem
        );
        let mut wanted: Vec<(u32, i32)> = active
            .consumed_items
            .iter()
            .map(|item| (item.item_id, item.amount))
            .collect();
        for goal in active
            .objectives
            .iter()
            .filter(|goal| uses && goal.item_id != 0)
        {
            if !wanted.iter().any(|&(item, _)| item == goal.item_id) {
                wanted.push((goal.item_id, goal.required_count));
            }
        }
        let earlier = || self.tasks.iter().filter(|earlier| earlier.id < task);
        let sum = |items: &[QuestItemAmount], id: u32| -> i32 {
            let of = items.iter().filter(|item| item.item_id == id);
            of.map(|item| item.amount).sum()
        };
        wanted
            .into_iter()
            .filter_map(|(item_id, amount)| {
                let given = sum(&self.starting_items, item_id)
                    + earlier()
                        .map(|task| sum(&task.granted_items, item_id))
                        .sum::<i32>();
                let taken = earlier().map(|task| sum(&task.consumed_items, item_id));
                let amount = amount.min(given - taken.sum::<i32>());
                (amount > 0).then_some(QuestItemAmount { item_id, amount })
            })
            .collect()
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
            if !self.leads_to(current.id, next) {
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

    /// Whether the quest is turned in to `npc` at `ending`. A round of visits ends with whichever
    /// NPC came last.
    pub fn turns_in_at(&self, ending: i32, npc: QuestNpc) -> bool {
        self.turn_in_npc_at(ending) == Some(npc)
            || self
                .task(ending)
                .is_some_and(|task| task.kind() == TaskKind::VisitNpc && task.supports_dialog(npc))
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
        (task.dialog_text_for(npc) > 0 && task.supports_dialog(npc)).then_some(task)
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

    /// Whether the link from task `from` to `to` carries the quest on: forward, or back to a task
    /// that never returns to `from`. A loop does not.
    pub fn leads_to(&self, from: i32, to: i32) -> bool {
        if to > from {
            return true;
        }
        let mut pending = vec![to];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if id == from {
                return false;
            }
            let task = self.tasks.iter().find(|task| task.id == id);
            if let Some(task) = task.filter(|_| seen.insert(id)) {
                pending.extend(task.next_id);
                pending.extend(task.branches.iter().map(|branch| branch.next_id));
            }
        }
        to > 0
    }

    /// Check only reachable tasks. Every branch must lead to a supported ending without a loop.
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
                    if task.branches.is_empty()
                        || task.branches.iter().any(|b| !self.leads_to(id, b.next_id))
                    {
                        return;
                    }
                    pending.extend(task.branches.iter().map(|b| b.next_id));
                }
                _ => {
                    if let Some(next) = task.next_id {
                        if !self.leads_to(id, next) {
                            return;
                        }
                        pending.push(next);
                    }
                }
            }
        }
        self.blocked_routes = false;
    }

    pub fn tasks(&self) -> &[JournalTask] {
        &self.tasks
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
            if !self.leads_to(current.id, next) {
                return None;
            }
            current = self.tasks.iter().find(|task| task.id == next)?;
        }
        Some(current)
    }
}

impl JournalTask {
    /// What the task wants. The server does not know one that asks for a battleground it does not
    /// run.
    pub fn kind(&self) -> TaskKind {
        let kind = TaskKind::from_number(self.kind);
        let runs =
            |goal: &JournalObjective| tera_assets::battleground(goal.battleground_id).is_some();
        if kind == TaskKind::WinBattleground && !self.objectives.iter().all(runs) {
            return TaskKind::Unsupported;
        }
        kind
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

    /// Whether the task is a delivery of `item`. One that names no item asks for all it takes.
    pub fn demands(&self, item: u32) -> bool {
        let asks = |id: u32| self.objectives.iter().any(|goal| goal.item_id == id);
        self.kind() == TaskKind::DeliverItem
            && (asks(item) || self.objectives.iter().all(|goal| goal.item_id == 0))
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

    /// What `npc` says about this task: its own lines when the task visits several NPCs.
    pub fn dialog_text_for(&self, npc: QuestNpc) -> u32 {
        self.objectives
            .iter()
            .find(|goal| goal.dialog_text_id > 0 && goal.targets.contains(&npc))
            .map_or(self.dialog_text_id, |goal| goal.dialog_text_id)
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
                    | TaskKind::VisitNpc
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

    /// The territory a move task or an escort ends in.
    pub fn reach_area(&self) -> Option<&QuestArea> {
        self.area
            .as_ref()
            .filter(|_| matches!(self.kind(), TaskKind::ReachArea | TaskKind::Escort))
    }

    /// The NPC an escort task brings to its goal territory.
    pub fn escort_target(&self) -> Option<QuestNpc> {
        (self.kind() == TaskKind::Escort)
            .then(|| self.objectives.first()?.targets.first().copied())
            .flatten()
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

    /// The battleground the task wants won.
    pub fn battleground(&self) -> Option<i32> {
        let goal = self.objectives.first()?;
        (self.kind() == TaskKind::WinBattleground).then_some(goal.battleground_id)
    }

    /// Objectives winning a match in the battleground `id` advances.
    pub fn victory_credits(&self, id: i32) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::WinBattleground {
            return Vec::new();
        }
        let goals = self.objectives.iter().enumerate();
        goals
            .filter(|(_, goal)| goal.battleground_id == id && goal.required_count > 0)
            .map(|(index, goal)| (index as i32, goal.required_count))
            .collect()
    }

    /// What a condition task wants learned: skills, or the recipe of a design.
    pub fn lessons(&self) -> impl Iterator<Item = u32> + '_ {
        let waits = self.kind() == TaskKind::ConditionLearnSkill;
        let goals = self.objectives.iter().filter(move |_| waits);
        goals.map(|goal| goal.skill_id).filter(|&id| id != 0)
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

    /// The monsters and abnormalities an abnormality task waits for.
    pub fn marks(&self) -> impl Iterator<Item = (QuestNpc, u32)> + '_ {
        let waits = self.kind() == TaskKind::Abnormality;
        self.objectives
            .iter()
            .filter(move |_| waits)
            .flat_map(|goal| {
                let mark = goal.abnormality_id;
                goal.targets.iter().map(move |&npc| (npc, mark))
            })
    }

    /// Objectives an abnormality task completes when a monster of template `npc` gives the player
    /// `abnormality_id`.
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

    /// Objectives a skill-hit task (`스킬타격Task`) credits when `skill_id` strikes `npc`.
    pub fn skill_hit_credits(&self, npc: QuestNpc, skill_id: u32) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::SkillHit || skill_id == 0 {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| {
                goal.skill_id == skill_id
                    && (goal.targets.is_empty() || goal.targets.contains(&npc))
                    && goal.required_count > 0
            })
            .map(|(index, goal)| (index as i32, goal.required_count))
            .collect()
    }

    /// Objectives a social task (`소셜Task`) completes when the player performs `emote_id`.
    /// The NPC a defence task keeps alive.
    pub fn defended(&self) -> Option<QuestNpc> {
        (self.kind() == TaskKind::Defend)
            .then(|| self.objectives.first()?.targets.first().copied())
            .flatten()
    }

    /// Credits of a defence that held until its time limit.
    pub fn defend_credits(&self) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::Defend {
            return Vec::new();
        }
        vec![(0, 1)]
    }

    /// Credits of an enchant attempt for a `강화시도` condition task.
    pub fn enchant_credits(&self) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::ConditionEnchant {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| goal.required_count > 0)
            .map(|(index, goal)| (index as i32, goal.required_count))
            .collect()
    }

    /// Credits of a fish that the player has caught.
    pub fn fish_credits(&self) -> Vec<(i32, i32)> {
        let wanted = self.objectives.first().map(|goal| goal.required_count);
        let wanted = wanted.filter(|&wanted| self.kind() == TaskKind::Fish && wanted > 0);
        wanted.map(|wanted| (0, wanted)).into_iter().collect()
    }

    /// Credits of a claimed reward (`kind` [`TaskKind::GuardianReward`]) or of earned points
    /// ([`TaskKind::GuardianPoints`]) of Guardian Legion missions.
    pub fn guardian_credits(&self, kind: TaskKind) -> Vec<(i32, i32)> {
        let wanted = self.objectives.first().map(|goal| goal.required_count);
        let wanted = wanted.filter(|&wanted| self.kind() == kind && wanted > 0);
        wanted.map(|wanted| (0, wanted)).into_iter().collect()
    }

    pub fn social_credits(&self, emote_id: u32) -> Vec<(i32, i32)> {
        if self.kind() != TaskKind::Social || emote_id == 0 {
            return Vec::new();
        }
        self.objectives
            .iter()
            .enumerate()
            .filter(|(_, goal)| goal.social_id == emote_id && goal.required_count > 0)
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
mod journal_task_tests;
#[cfg(test)]
mod supplies_tests;
