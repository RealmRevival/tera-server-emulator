// SPDX-License-Identifier: AGPL-3.0-only
//! What the character does for each kind of quest task.

use super::*;

impl Walker {
    /// The first target of a hunt that a kill would still credit and that exists.
    pub(super) fn prey(&self, quest: i32, step: i32) -> Vec<QuestNpc> {
        let task = self.catalog.quest(quest).unwrap().task(step).unwrap();
        let mut counts = vec![0; task.objectives()];
        if counts.len() == 1 {
            counts[0] = self.row(quest).unwrap().progress;
        } else {
            self.db
                .lock()
                .quest_objectives(1, quest, step, &mut counts)
                .unwrap();
        }
        let mut targets: Vec<_> = task
            .incomplete_target_npcs(&counts)
            .into_iter()
            .filter(|&npc| !task.kill_credits(npc).is_empty())
            .collect();
        targets.sort_by_key(|npc| !self.places.contains_key(npc));
        targets
    }

    pub(super) async fn hunt(&mut self, quest: i32, step: i32) -> Result<(), String> {
        let same = |walker: &Self| walker.row(quest).is_some_and(|row| row.step == step);
        for _ in 0..3_000 {
            if !same(self) {
                return Ok(());
            }
            let targets = self.prey(quest, step);
            if targets.is_empty() {
                return Ok(());
            }
            let mut missing = Vec::new();
            let mut killed = false;
            for npc in targets {
                match self.kill(npc).await {
                    Ok(()) => {
                        killed = true;
                        break;
                    }
                    Err(reason) => missing.push(reason),
                }
            }
            if !killed {
                return Err(missing.join("; "));
            }
        }
        Err("3,000 kills were not enough".into())
    }

    pub(super) async fn gather(&mut self, collection: i32) -> Result<(), String> {
        let places = self.catalog.quest_collection(collection).to_vec();
        let here = self.visit.location().0;
        let place = places
            .iter()
            .find(|place| place.zone_id == here)
            .or(places.first());
        let Some(place) = place else {
            return Err(format!("plant {collection} is not placed"));
        };
        if place.zone_id != here {
            self.go((place.zone_id, [place.x, place.y, place.z]))
                .await?;
        }
        for _ in 0..200 {
            let node = self
                .nodes
                .iter()
                .find(|(_, (template, _))| *template == collection)
                .map(|(&id, &(_, xyz))| (id, xyz));
            if let Some((id, xyz)) = node.filter(|_| !self.visit.gathering.in_progress()) {
                self.go((place.zone_id, xyz)).await?;
                let pick = C_COLLECTION_PICKSTART { GameId: id }.encode().unwrap();
                let frames =
                    gathering::dispatch(&mut self.visit, opcode::C_COLLECTION_PICKSTART, &pick)
                        .unwrap();
                if frames.is_empty() {
                    return Err(format!("plant {collection} refuses"));
                }
            }
            let Some(deadline) = self.visit.gathering.deadline() else {
                return Err(format!("plant {collection} never grows"));
            };
            tokio::time::sleep_until(deadline).await;
            let picking = self.visit.gathering.in_progress();
            let frames = gathering::tick(
                self.db.clone(),
                self.catalog.clone(),
                &self.npcs,
                &mut self.visit,
            )
            .await
            .unwrap();
            self.read(frames);
            if picking && !self.visit.gathering.in_progress() {
                self.settle().await;
                return Ok(());
            }
        }
        Err(format!("plant {collection} cannot be picked"))
    }

    pub(super) async fn work(&mut self, object: i32) -> Result<(), String> {
        let Some(work) = self.catalog.work_object(object).cloned() else {
            return Err(format!("object {object} is unknown"));
        };
        let here = self.visit.location().0;
        let mut places = work.locations.clone();
        places.sort_by_key(|place| place.zone_id != here);
        if places.is_empty() {
            return Err(format!("object {object} is not placed"));
        }
        let mut tried = String::new();
        for place in places.into_iter().take(12) {
            let at = [place.x, place.y, place.z];
            if let Err(reason) = self.go((place.zone_id, at)).await {
                tried = reason;
                continue;
            }
            let ids: Vec<_> = self
                .objects
                .iter()
                .filter(|(_, (template, xyz))| *template == object && *xyz == at)
                .map(|(&id, _)| id)
                .collect();
            for id in ids {
                let frames = work_objects::dispatch(
                    self.db.clone(),
                    self.catalog.clone(),
                    &mut self.visit,
                    opcode::C_PREPARE_WORKOBJECT,
                    &C_PREPARE_WORKOBJECT { GameId: id }.encode().unwrap(),
                )
                .await
                .unwrap();
                if !frames.is_empty() {
                    self.read(frames);
                    self.settle().await;
                    return Ok(());
                }
            }
            tried = format!(
                "object {object} cannot be used (quest {}, tasks {} to {})",
                work.quest_id, work.first_task, work.last_task
            );
        }
        Err(tried)
    }

    pub(super) async fn use_item(&mut self, item: u32) -> Result<(), String> {
        if self.holds(item) == 0 {
            return Err(format!("item {item} is not in the bag"));
        }
        let (_, [x, y, z]) = self.visit.location();
        self.merge = None;
        self.chat.clear();
        let request = C_USE_ITEM {
            OwnerId: self.visit.game_id(),
            ItemId: item,
            Amount: 1,
            X: x,
            Y: y,
            Z: z,
            ..Default::default()
        };
        let frames = consumables::dispatch(
            self.db.clone(),
            self.catalog.clone(),
            &mut self.visit,
            opcode::C_USE_ITEM,
            &request.encode().unwrap(),
        )
        .await
        .unwrap();
        let known = frames.is_some();
        self.read(frames.unwrap_or_default());
        if let Some(due) = self
            .visit
            .contracts
            .pending_recipe
            .as_ref()
            .map(|recipe| recipe.deadline())
        {
            let frames = if let Some(id) = self.merge.take() {
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
                consumables::dispatch(
                    self.db.clone(),
                    self.catalog.clone(),
                    &mut self.visit,
                    opcode::C_MERGE_ITEM_EXECUTE,
                    &C_MERGE_ITEM_EXECUTE { ContractId: id }.encode().unwrap(),
                )
                .await
                .unwrap()
                .unwrap_or_default()
            } else {
                tokio::time::sleep_until(due).await;
                consumables::finish_recipe(self.db.clone(), self.catalog.clone(), &mut self.visit)
                    .await
                    .unwrap()
            };
            self.read(frames);
        }
        for _ in 0..30 {
            let Some(due) = self.visit.combat.deadline() else {
                break;
            };
            tokio::time::sleep_until(due).await;
            let frames = crate::combat::tick(
                self.db.clone(),
                self.catalog.clone(),
                self.npcs.clone(),
                &mut self.visit,
                None,
            )
            .await
            .unwrap();
            self.read(frames);
            if self.loading {
                break;
            }
        }
        self.settle().await;
        if !known {
            return Err(format!("nothing happens when item {item} is used"));
        }
        Ok(())
    }

    /// Does the active task of a quest once.
    pub(super) async fn perform(&mut self, quest: i32, step: i32) -> Result<(), String> {
        let catalog = self.catalog.clone();
        let task = catalog.quest(quest).unwrap().task(step).unwrap();
        let place = task.position.map(|at| (at.zone_id, [at.x, at.y, at.z]));
        match task.kind() {
            TaskKind::VisitNpc | TaskKind::DeliverWorkSample | TaskKind::Branch => {
                for npc in task.target_npcs() {
                    if self.row(quest).is_some_and(|row| row.step == step) {
                        self.talk(npc, quest).await?;
                    }
                }
                Ok(())
            }
            TaskKind::DeliverItem => {
                for craft in &task.crafts {
                    if self.holds(craft.result.item_id) == 0 && self.holds(craft.tool) > 0 {
                        self.use_item(craft.tool).await?;
                    }
                }
                for item in &task.consumed_items {
                    if self.holds(item.item_id) < i64::from(item.amount) {
                        return Err(format!(
                            "{} of item {} are missing",
                            item.amount, item.item_id
                        ));
                    }
                }
                self.talk(task.target_npcs().next().unwrap(), quest).await
            }
            TaskKind::Kill | TaskKind::RepeatHunt | TaskKind::HuntCollect => {
                self.hunt(quest, step).await
            }
            TaskKind::HuntDeliver => {
                self.hunt(quest, step).await?;
                self.settle().await;
                self.talk(task.delivery_npc().unwrap(), quest).await
            }
            TaskKind::Gather | TaskKind::GatherDeliver => {
                for collection in task.collection_ids() {
                    for _ in 0..200 {
                        let needed = self.row(quest).is_some_and(|row| {
                            row.step == step
                                && (task.kind() == TaskKind::Gather
                                    || row.progress < task.collect_target())
                        });
                        if !needed {
                            break;
                        }
                        let before = self.state(quest);
                        self.gather(collection).await?;
                        if self.state(quest) == before {
                            break;
                        }
                    }
                }
                match task.delivery_npc() {
                    Some(npc) => self.talk(npc, quest).await,
                    None => Ok(()),
                }
            }
            TaskKind::WorkObject => {
                for object in task.work_object_ids() {
                    for _ in 0..50 {
                        let before = self.state(quest);
                        if self.row(quest).is_none_or(|row| row.step != step) {
                            break;
                        }
                        self.work(object).await?;
                        if self.state(quest) == before {
                            break;
                        }
                    }
                }
                Ok(())
            }
            TaskKind::UseItem | TaskKind::ConditionUseItem => {
                // The place of the task is a hint for the client; it may lie on another map.
                let here = self.visit.location().0;
                if let Some(place) = place.filter(|place| place.0 == here) {
                    self.go(place).await?;
                }
                let bag = self.db.lock().items(1, Container::Inventory).unwrap();
                let wanted = |item: u32| {
                    !task.use_item_credits(item).is_empty()
                        || !task.condition_item_credits(item).is_empty()
                };
                let mut tools: Vec<_> = bag
                    .iter()
                    .map(|item| item.template)
                    .filter(|&item| wanted(item))
                    .collect();
                tools.dedup();
                if tools.is_empty() {
                    return Err("the item to use is not in the bag".into());
                }
                // Some items work only in an area, which the task's place may miss.
                let (map, [x, y, z]) = self.visit.location();
                let works = |at: [f32; 3]| {
                    tera_assets::item_sections(map)
                        .iter()
                        .any(|area| area.enabled.contains(&tools[0]) && area.contains(at))
                };
                let bound = tera_assets::item_sections(map)
                    .iter()
                    .any(|area| area.enabled.contains(&tools[0]));
                if bound && !works([x, y, z]) {
                    let near = (1..40)
                        .flat_map(|ring| (0..16).map(move |way| (ring as f32 * 250.0, way)))
                        .map(|(far, way)| {
                            let angle = way as f32 * std::f32::consts::TAU / 16.0;
                            [x + far * angle.cos(), y + far * angle.sin(), z]
                        })
                        .find(|&at| works(at));
                    if let Some(at) = near {
                        self.go((map, at)).await?;
                    }
                }
                let used = tools.clone();
                let tools_left = |walker: &Self| -> Vec<(u32, i64)> {
                    used.iter()
                        .map(|&item| (item, walker.holds(item)))
                        .collect()
                };
                let mut last = Ok(());
                for item in tools {
                    for _ in 0..20 {
                        let before = self.state(quest);
                        last = self.use_item(item).await;
                        // The item may rest before its next use.
                        tokio::time::sleep(std::time::Duration::from_secs(31)).await;
                        self.visit.forget_item_cooldowns();
                        if self.state(quest) == before {
                            break;
                        }
                        if self.row(quest).is_none_or(|row| row.step != step) {
                            return Ok(());
                        }
                    }
                }
                last.and_then(|()| {
                    Err(format!(
                        "using it changes nothing: {} (state {:?}, bag {:?})",
                        self.chat.join(" | "),
                        self.state(quest),
                        tools_left(self)
                    ))
                })
            }
            TaskKind::ReachArea => {
                let area = task.reach_area().unwrap();
                let Some(point) = area.point_inside() else {
                    return Err(format!("area {} has no inside", area.territory_id));
                };
                self.go((area.zone_id, point)).await
            }
            TaskKind::Escort => {
                let npc = task.escort_target().unwrap();
                if self.visit.escorted().is_none() {
                    return Err(format!(
                        "{}:{} does not follow",
                        npc.hunting_zone_id, npc.template_id
                    ));
                }
                let area = task.reach_area().unwrap();
                let point = area.point_inside().ok_or("the goal has no inside")?;
                self.go((area.zone_id, point)).await?;
                // Over a map load the NPC arrives beside the player, as if it had walked along.
                let heading = self.visit.heading();
                let frames = self
                    .visit
                    .teleport_to(area.zone_id, point, heading)
                    .unwrap();
                self.read(frames);
                self.settle().await;
                territory::apply(self.db.clone(), catalog.clone(), &self.visit, None)
                    .await
                    .unwrap();
                self.settle().await;
                Ok(())
            }
            TaskKind::Defend => {
                let npc = task.defended().unwrap();
                self.approach(npc).await?;
                tokio::time::sleep(std::time::Duration::from_secs(
                    u64::from(task.time_limit_s) + 1,
                ))
                .await;
                let frames = quests::escort::tick(
                    self.db.clone(),
                    catalog.clone(),
                    &self.npcs,
                    &mut self.visit,
                )
                .await
                .unwrap();
                self.read(frames);
                self.settle().await;
                Ok(())
            }
            TaskKind::DungeonEvent => {
                let events = catalog.combat.dungeon_events();
                let mut zones = Vec::new();
                for zone in 1..10_000 {
                    for (_, event) in events.in_zone(zone) {
                        if event.tasks.iter().any(|task| {
                            matches!(task.action, DungeonEventAction::UpdateQuest(step_of)
                                if (step_of.quest, step_of.task) == (quest, step))
                        }) {
                            zones.push(zone);
                        }
                    }
                }
                if zones.is_empty() {
                    return Err("no scripted event finishes it".into());
                }
                let here = self.visit.location().0;
                if !zones.contains(&here) {
                    let spawn = catalog.combat.spawns(zones[0]).first();
                    let start = spawn.ok_or("its map is empty")?.xyz;
                    self.go((zones[0], start)).await?;
                }
                self.explore(None, |walker| {
                    walker.row(quest).is_none_or(|row| row.step != step)
                })
                .await;
                Err(format!("the event of map {zones:?} does not come"))
            }
            TaskKind::Abnormality => {
                let npc = task.target_npcs().next().unwrap();
                let name = format!("{}:{}", npc.hunting_zone_id, npc.template_id);
                let actor = self.approach(npc).await?;
                let life = catalog.combat.npc(npc).unwrap().max_hp.max(1);
                let done = |walker: &Self| walker.row(quest).is_none_or(|row| row.step != step);
                // A fight of two minutes, during which it uses its skills.
                for _ in 0..40 {
                    let Some((_, xyz)) = self.find(npc) else {
                        self.simulate(5, done).await;
                        let used = self.skills.get(&actor);
                        return Err(format!(
                            "{name} dies without the abnormality, used {used:?}"
                        ));
                    };
                    let _ = self.go((self.visit.location().0, xyz)).await;
                    self.strike(xyz, life / 38);
                    self.simulate(3, done).await;
                    if done(self) {
                        return Ok(());
                    }
                }
                self.simulate(30, done).await;
                let used = self.skills.get(&actor);
                Err(format!("{name} never takes the abnormality, used {used:?}"))
            }
            TaskKind::Social => {
                if let Some(place) = place {
                    self.go(place).await?;
                }
                // Every emote is tried, as the client offers them all.
                for emote in 1..200 {
                    let frames = quests::credit_objectives(
                        self.db.clone(),
                        catalog.clone(),
                        &mut self.visit,
                        move |_, task| task.social_credits(emote),
                    )
                    .await
                    .unwrap();
                    self.read(frames);
                }
                self.settle().await;
                Ok(())
            }
            TaskKind::Movie => Err("the movie does not end it".into()),
            TaskKind::Teleport => Err("the teleport has no destination".into()),
            TaskKind::Unsupported => Err("the server does not know this task".into()),
            kind => Err(format!("the walker cannot do {kind:?}")),
        }
    }

    pub(super) fn block(&mut self, reason: &str) {
        let (quest, task) = self.at;
        let level = self.visit.character().Level;
        self.blocks
            .push(format!("{quest}/{task} at level {level}: {reason}"));
    }

    /// Moves a stuck quest on without its task.
    pub(super) async fn force(&mut self, quest: i32, step: i32) {
        let catalog = self.catalog.clone();
        let journal = catalog.quest(quest).unwrap();
        let next = journal.task(step).and_then(|task| {
            task.next_id
                .or_else(|| task.branches.first().map(|branch| branch.next_id))
        });
        match next.and_then(|next| journal.task(next)) {
            Some(next) if step > 0 => {
                let (rules, next) = (catalog.clone(), next.id);
                let progress = quests::engine::run(
                    &mut self.db.lock(),
                    &rules,
                    1,
                    self.visit.character().Class,
                    quests::engine::Scope {
                        only: Some((quest, step)),
                        item: None,
                    },
                    |_, _| {
                        Ok(Some(quests::engine::Finish {
                            branch: Some(next),
                            ..Default::default()
                        }))
                    },
                )
                .unwrap();
                if progress.is_empty() {
                    // The items of the task are missing.
                    let count = journal.task(next).and_then(|task| task.target_count());
                    self.db
                        .lock()
                        .gm_set_quest_step(1, quest, next, count.unwrap_or(1).max(1))
                        .unwrap();
                }
            }
            _ => {
                let done = dialog::force_complete_quest(
                    self.db.clone(),
                    catalog.clone(),
                    &mut self.visit,
                    quest,
                )
                .await
                .unwrap();
                assert!(done.is_some(), "quest {quest} cannot be forced");
                let follow = quests::journal::initial(self.db.clone(), catalog, &mut self.visit)
                    .await
                    .unwrap();
                self.read(follow);
            }
        }
        self.settle().await;
    }

    /// Hunts, by the experience it takes, until the player has a level.
    pub(super) async fn reach_level(&mut self, quest: i32, level: i32) {
        let now = self.db.lock().progression(1).unwrap().unwrap();
        let missing =
            tera_assets::cumulative_exp(level, 0) - tera_assets::cumulative_exp(now.level, now.exp);
        self.hunts.push(format!(
            "{quest} asks for level {level}: {missing} experience short at level {}",
            now.level
        ));
        let next = crate::progression::calculate_progression(
            now,
            missing,
            0,
            self.visit.character().Class,
        );
        self.db.lock().save_progression(1, next).unwrap();
        let next = CharacterProgression { ..next };
        let frames = self.visit.apply_progression(next, missing).unwrap();
        self.read(frames);
        self.settle().await;
    }

    /// Takes a quest the way the game offers it.
    pub(super) async fn accept(&mut self, id: i32) {
        self.at = (id, 0);
        let catalog = self.catalog.clone();
        let quest = catalog.quest(id).unwrap();
        let level = self.visit.character().Level;
        if level < quest.min_level {
            self.reach_level(id, quest.min_level).await;
        }
        if self.row(id).is_some() {
            return;
        }
        let taken = if let Some(npc) = quest.start_npc {
            self.talk(npc, id).await
        } else if let Some(area) = &quest.start_area {
            match area.point_inside() {
                Some(point) => self.go((area.zone_id, point)).await,
                None => Err("the start area has no inside".into()),
            }
        } else {
            Err("nothing starts it".into())
        };
        if self.row(id).is_some() {
            return;
        }
        let reason = taken.err().unwrap_or_else(|| "it does not start".into());
        self.block(&reason);
        let first = quest.first_task().unwrap();
        self.db
            .lock()
            .accept_quest(
                1,
                QuestStart {
                    id,
                    step: first.id,
                    target_count: first.target_count().unwrap_or(1).max(1),
                },
            )
            .unwrap();
        self.settle().await;
    }

    /// Sells what no quest needs once the bag gets full, as every player does.
    pub(super) fn sell_spare_items(&mut self, quest: i32) {
        let mut store = self.db.lock();
        let bag = store.items(1, Container::Inventory).unwrap();
        let slots = store.container_slots(1, Container::Inventory).unwrap() as usize;
        if bag.len() + 12 <= slots {
            return;
        }
        self.sales
            .push(format!("{quest}: {} of {slots} slots used", bag.len()));
        for item in bag {
            if !self.catalog.items.is_quest_item(item.template)
                && !self.needed.contains(&item.template)
            {
                let stack = tera_database::SaleStack {
                    container: Container::Inventory,
                    db_id: item.db_id,
                    slot: item.position.slot,
                    item: item.template,
                    amount: item.amount,
                };
                store.commit_storefront(1, &[], &[stack], 1).unwrap();
            }
        }
    }

    pub(super) async fn play(&mut self, id: i32) {
        let started = std::time::Instant::now();
        self.play_quest(id).await;
        if started.elapsed().as_secs() > 4 {
            self.slow.push(format!("{id}: {:?}", started.elapsed()));
        }
    }

    /// Ends the quests before `first` and gives their experience.
    pub(super) async fn skip_to(&mut self, earlier: &[i32], first: i32) {
        let catalog = self.catalog.clone();
        for &id in earlier {
            let done =
                dialog::force_complete_quest(self.db.clone(), catalog.clone(), &mut self.visit, id)
                    .await
                    .unwrap();
            assert!(done.is_some(), "quest {id} cannot be skipped");
            self.sell_spare_items(id);
        }
        // Skipping pays only the reward; the next quest may need what the tasks gave.
        let given = earlier
            .iter()
            .rev()
            .take(5)
            .filter_map(|&id| catalog.quest(id))
            .flat_map(|quest| quest.tasks())
            .flat_map(|task| &task.granted_items);
        for item in given {
            self.db
                .lock()
                .grant_loot(1, item.item_id, item.amount as u32, 0)
                .unwrap();
        }
        self.sales.clear();
        let level = catalog.quest(first).unwrap().min_level;
        if self.visit.character().Level < level {
            self.reach_level(first, level).await;
        }
        // A new login starts what follows the skipped quests.
        self.loading = true;
        self.settle().await;
    }

    pub(super) async fn play_quest(&mut self, id: i32) {
        self.sell_spare_items(id);
        self.accept(id).await;
        let level = self.visit.character().Level;
        self.levels.push(format!("{id}@{level}"));
        // Leaving goes over the way to each task once more.
        let mut left = std::env::var_os("TERA_STORY_LEAVE").map(|_| BTreeSet::new());
        for _ in 0..if left.is_some() { 400 } else { 80 } {
            let row = self.row(id).unwrap();
            if row.completed {
                return;
            }
            self.at = (id, row.step);
            self.chat.clear();
            let zone = self.visit.location().0;
            if row.step > 0
                && tera_assets::quest_dungeons(id).contains(&zone)
                && left.as_mut().is_some_and(|left| left.insert(row.step))
                && let Some(place) = tera_assets::dungeon_place(zone)
                && let Some((outside, xyz, _)) = place.exit
            {
                self.go((outside, xyz)).await.unwrap();
                if std::env::var("TERA_STORY_LEAVE").is_ok_and(|how| how == "long") {
                    self.wait_outside().await;
                }
                // A quest that has gone back to a task outside goes on there.
                if self.row(id).is_some_and(|now| now.step == row.step)
                    && let Some((start, _)) = place.start
                {
                    self.go((zone, start)).await.unwrap();
                }
                continue;
            }
            let before = self.state(id);
            let catalog = self.catalog.clone();
            let outcome = if row.step == 0 {
                let quest = catalog.quest(id).unwrap();
                match quest.turn_in_npc_at(row.terminal_task.unwrap_or(0)) {
                    Some(npc) => self.talk(npc, id).await,
                    None => Err("nobody ends it".into()),
                }
            } else {
                self.perform(id, row.step).await
            };
            self.settle().await;
            if self.state(id) == before {
                let reason = outcome.err().unwrap_or_else(|| "nothing happens".into());
                self.block(&reason);
                self.force(id, row.step).await;
            }
        }
        self.block("it never ends");
    }
}
