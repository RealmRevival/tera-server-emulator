// SPDX-License-Identifier: AGPL-3.0-only
//! The single path from a gameplay event to a committed quest step.
//!
//! As on the historical server, an event source (a kill, a gathered node, a used item, a learned
//! skill, a reached area) only reports what the event credits on the player's current tasks.
//! This module picks the transition every source shares, commits it together with its effects in
//! one transaction, and then refreshes the client in one fixed order:
//!
//! 1. closing `S_UPDATE_QUEST` for a goal the next task replaces,
//! 2. level and experience, payouts and item popups,
//! 3. territory-triggered starts, the journal, NPC markers and quest collections,
//! 4. the bag and its changed slots, after the journal that explains the new items,
//! 5. work objects.

use std::{io, sync::Arc};

use tera_database::{Item, QuestEffects, QuestTransition, SavedQuest, Store};
use tera_datacenter::{JournalQuest, JournalTask, QuestReward, RuntimeCatalog};

use crate::{
    gathering, inventory,
    persistence::{Database, with_database},
    quests::{
        effects::{StepAwards, step_transition},
        journal,
    },
    world::Visit,
};

/// The task that follows `task` when it finishes along `next_id`. Only a forward link to a task
/// that exists continues the quest. A missing or backward link ends the task list: the quest
/// then waits for its turn-in, or completes at once when it is `auto_complete`.
pub(crate) fn following<'a>(
    quest: &'a JournalQuest,
    task: &JournalTask,
    next_id: Option<i32>,
) -> Option<&'a JournalTask> {
    next_id
        .filter(|&id| id > task.id)
        .and_then(|id| quest.task(id))
}

/// A finished task's database transition and the step reward it pays.
pub(crate) struct Step<'a> {
    pub transition: QuestTransition,
    pub reward: Option<&'a QuestReward>,
}

/// Builds the transition for finishing `task` into `next`: the task's own item effects, the step
/// reward when the quest continues, and `extra` effects of the event itself (work-object grants,
/// travel). A last task completes the quest only for `auto_complete` quests.
pub(crate) fn step<'a>(
    store: &Store,
    owner: i32,
    class: i32,
    quest: &'a JournalQuest,
    task: &JournalTask,
    next: Option<&JournalTask>,
    extra: QuestEffects,
) -> io::Result<Step<'a>> {
    let reward = next.and_then(|_| quest.reward(task.reward_group));
    let mut transition = step_transition(store, owner, class, task, next, reward)?;
    transition.complete = next.is_none() && quest.auto_complete;
    transition.effects.items.extend(extra.items);
    transition.effects.travel = extra.travel;
    Ok(Step { transition, reward })
}

/// Which tasks an event may credit.
#[derive(Clone, Copy, Default)]
pub(crate) struct Scope {
    /// Only this `(quest, task)`, for an action the player started on one task.
    pub only: Option<(i32, i32)>,
    /// The bag item the event uses. Its possession is checked in the same transaction, and
    /// the event credits at most one task.
    pub item: Option<(u32, Option<i64>)>,
}

/// What one event committed, collected inside the database transaction pass.
#[derive(Default)]
pub(crate) struct Progress {
    /// Quests whose progress changed.
    pub changed: Vec<i32>,
    closing: Vec<Vec<u8>>,
    awards: StepAwards,
    bag_before: Option<Vec<Item>>,
    slots: Vec<i32>,
    /// A committed transition moved the player.
    pub travelled: bool,
}

impl Progress {
    pub(crate) fn is_empty(&self) -> bool {
        self.changed.is_empty()
    }

    /// Sends the step awards and bag changes only, for a caller that refreshes the journal and
    /// world itself (an automatic teleport, which runs inside the work-object sync).
    pub(crate) async fn publish_awards(
        self,
        db: Database,
        catalog: Arc<RuntimeCatalog>,
        visit: &mut Visit,
    ) -> io::Result<Vec<Vec<u8>>> {
        let Progress {
            closing,
            mut awards,
            slots,
            ..
        } = self;
        let mut frames = closing;
        let bag_changed = awards.take_inventory();
        frames.extend(awards.frames(db.clone(), catalog.clone(), visit).await?);
        if bag_changed {
            frames.extend(inventory::initial(db, catalog, visit).await?);
            frames.extend(inventory::changed_slot_frame(slots)?);
        }
        Ok(frames)
    }
}

/// What an event does to one active task.
#[derive(Default)]
pub(crate) struct Finish {
    /// Objective credits. Empty finishes the task at once (a watched movie, a used work
    /// object, an automatic teleport).
    pub credits: Vec<(i32, i32)>,
    /// Effects of the event itself, committed with the transition: work-object grants, travel.
    pub effects: QuestEffects,
    /// Completes the quest when this was its last task, even without `auto_complete`.
    pub complete_last: bool,
    /// The branch the player (or chance) chose, instead of the task's `next_id`.
    pub branch: Option<i32>,
}

/// Credits every active task with what `credits_for` reports for it and commits each
/// transition. A task whose objectives fill advances and pays its step reward.
pub(crate) fn credit(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    class: i32,
    scope: Scope,
    mut credits_for: impl FnMut(i32, &JournalTask) -> Vec<(i32, i32)>,
) -> io::Result<Progress> {
    run(store, catalog, owner, class, scope, |row, task| {
        let credits = credits_for(row.id, task);
        Ok((!credits.is_empty()).then(|| Finish {
            credits,
            ..Default::default()
        }))
    })
}

/// Applies `finish_for` to every active task in `scope` and commits each transition in its own
/// transaction, collecting what the client must be told.
pub(crate) fn run(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    class: i32,
    scope: Scope,
    mut finish_for: impl FnMut(&SavedQuest, &JournalTask) -> io::Result<Option<Finish>>,
) -> io::Result<Progress> {
    let rows = store.quest_journal(owner).map_err(io::Error::other)?;
    let mut progress = Progress::default();
    for row in rows
        .into_iter()
        .filter(|row| !row.completed && row.step > 0)
        .filter(|row| scope.only.is_none_or(|only| only == (row.id, row.step)))
    {
        let Some(quest) = catalog.quest(row.id) else {
            continue;
        };
        let Some(task) = quest.task(row.step) else {
            continue;
        };
        let Some(finish) = finish_for(&row, task)? else {
            continue;
        };
        let next = following(quest, task, finish.branch.or(task.next_id));
        let mut step = step(store, owner, class, quest, task, next, finish.effects)?;
        step.transition.complete |= next.is_none() && finish.complete_last;
        if !step.transition.effects.items.is_empty() && progress.bag_before.is_none() {
            progress.bag_before = Some(inventory::bag_snapshot(store, owner)?);
        }
        let saved = if finish.credits.is_empty() {
            store.advance_quest(owner, row.id, task.id, &step.transition)
        } else {
            store.record_objectives_with_item(
                owner,
                row.id,
                task.id,
                &finish.credits,
                &step.transition,
                scope.item,
            )
        };
        let Some(saved) = saved.map_err(io::Error::other)? else {
            continue;
        };
        progress.changed.push(row.id);
        if saved.step != task.id {
            progress.closing.extend(closing_frame(
                store,
                owner,
                row.id,
                task,
                saved.step,
                &finish.credits,
            )?);
            progress
                .awards
                .committed(owner, row.id, &step.transition.effects, step.reward);
            progress.travelled |= step.transition.effects.travel.is_some();
        }
        if scope.item.is_some() {
            break;
        }
    }
    if let Some(before) = &progress.bag_before {
        progress.slots = inventory::changed_slots(before, &inventory::bag_snapshot(store, owner)?);
    }
    Ok(progress)
}

/// The next task's snapshot replaces a finished goal. Send its final count while the client
/// still associates it with its mobs or nodes. Terminal hunts keep their counters in the
/// turn-in update instead.
fn closing_frame(
    store: &Store,
    owner: i32,
    quest: i32,
    task: &JournalTask,
    saved_step: i32,
    credits: &[(i32, i32)],
) -> io::Result<Option<Vec<u8>>> {
    use tera_datacenter::TaskKind;
    if matches!(task.kind(), TaskKind::Kill | TaskKind::RepeatHunt) {
        if saved_step == 0 {
            return Ok(None);
        }
        let mut counts = vec![0; task.tracked_objectives()];
        store
            .quest_objectives(owner, quest, task.id, &mut counts)
            .map_err(io::Error::other)?;
        return journal::finished_step(quest, counts, 0).map(Some);
    }
    if matches!(task.kind(), TaskKind::Gather | TaskKind::GatherDeliver)
        && task.tracked_objectives() == 1
        && let [(0, required)] = credits
    {
        let collected = u16::try_from(*required).unwrap_or(u16::MAX);
        return journal::finished_step(quest, [*required], collected).map(Some);
    }
    Ok(None)
}

/// How the journal reports changed quests.
#[derive(Clone, Copy)]
pub(crate) enum JournalUpdate {
    /// Replace the whole journal, then send `S_UPDATE_QUEST` for the changed quests. Hunts use
    /// it so that markers of finished targets clear.
    Replace,
    /// Send only the changed quests' entries and updates.
    Incremental,
}

/// Sends what `progress` committed, in the order described in the module documentation.
pub(crate) async fn publish(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    progress: Progress,
    update: JournalUpdate,
) -> io::Result<Vec<Vec<u8>>> {
    let Progress {
        changed,
        closing,
        mut awards,
        slots,
        ..
    } = progress;
    let mut frames = closing;
    let mut bag_changed = awards.take_inventory();
    frames.extend(awards.frames(db.clone(), catalog.clone(), visit).await?);
    if changed.is_empty() {
        return Ok(frames);
    }
    let territory = crate::territory::apply(db.clone(), catalog.clone(), visit, None).await?;
    bag_changed |= territory.inventory;
    frames.extend(match update {
        _ if territory.journal => journal::refresh(db.clone(), catalog.clone(), visit).await?,
        JournalUpdate::Replace => {
            journal::refresh_with_updates(db.clone(), catalog.clone(), visit, changed).await?
        }
        JournalUpdate::Incremental => {
            journal::update_quests(db.clone(), catalog.clone(), visit, changed).await?
        }
    });
    let rows = super::load_journal(db.clone(), visit.character().Id).await?;
    frames.extend(visit.dialogs.reconcile_markers(&catalog, &rows)?);
    frames.extend(gathering::sync_quest_collections(&catalog, visit, &rows)?);
    if bag_changed {
        frames.extend(inventory::initial(db.clone(), catalog.clone(), visit).await?);
        frames.extend(inventory::changed_slot_frame(slots)?);
    }
    frames.extend(crate::work_objects::sync(db, catalog, visit).await?);
    Ok(frames)
}

/// Credits the active tasks from one event and publishes the result.
pub(crate) async fn credit_and_publish(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    scope: Scope,
    update: JournalUpdate,
    credits_for: impl FnMut(i32, &JournalTask) -> Vec<(i32, i32)> + Send + 'static,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let class = visit.character().Class;
    let rules = catalog.clone();
    let progress = with_database(db.clone(), move |store| {
        credit(store, &rules, owner, class, scope, credits_for)
    })
    .await?;
    publish(db, catalog, visit, progress, update).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_database::QuestStart;
    use tera_protocol::packets::C_CREATE_USER;

    fn catalog(dir: &std::path::Path, auto_complete: bool) -> RuntimeCatalog {
        std::fs::write(
            dir.join("quests.json"),
            format!(
                r#"[{{"QuestId":7,"IsMission":false,"AutoComplete":{auto_complete},
                "Rewards":[{{"Exp":0,"Money":5}}],"Tasks":[
                {{"Id":1,"NextId":2,"Kind":5,"RewardGroup":1,
                  "Objectives":[{{"CollectionId":11,"RequiredCount":1}}]}},
                {{"Id":2,"NextId":1,"Kind":5,"RewardGroup":1,
                  "Objectives":[{{"CollectionId":12,"RequiredCount":1}}]}}]}}]"#
            ),
        )
        .unwrap();
        RuntimeCatalog::from_cache(dir).unwrap()
    }

    fn store(dir: &std::path::Path) -> Store {
        let mut store = Store::open(&dir.join("test.db")).unwrap();
        store
            .create(
                "account",
                &C_CREATE_USER {
                    Name: "Alice".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .accept_quest(
                1,
                QuestStart {
                    id: 7,
                    step: 1,
                    target_count: 1,
                },
            )
            .unwrap();
        store
    }

    fn gather(store: &mut Store, catalog: &RuntimeCatalog, node: i32) -> Progress {
        credit(store, catalog, 1, 0, Scope::default(), |_, task| {
            task.gather_credits(node)
        })
        .unwrap()
    }

    #[test]
    fn forward_link_continues_and_pays_the_step_reward_once() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path(), false);
        let mut store = store(dir.path());
        let money = store.money(1).unwrap();
        let progress = gather(&mut store, &catalog, 11);
        assert_eq!(progress.changed, [7]);
        assert_eq!(
            progress.closing.len(),
            1,
            "the finished collection goal closes"
        );
        assert_eq!(store.quest_journal(1).unwrap()[0].step, 2);
        assert_eq!(store.money(1).unwrap(), money + 5);
        // A repeated event no longer matches the replaced task.
        assert!(gather(&mut store, &catalog, 11).changed.is_empty());
        assert_eq!(store.money(1).unwrap(), money + 5);
    }

    #[test]
    fn backward_link_ends_the_tasks_without_a_step_reward() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path(), false);
        let mut store = store(dir.path());
        gather(&mut store, &catalog, 11);
        let money = store.money(1).unwrap();
        gather(&mut store, &catalog, 12);
        let saved = &store.quest_journal(1).unwrap()[0];
        assert_eq!((saved.step, saved.completed), (0, false));
        assert_eq!(saved.terminal_task, Some(2));
        assert_eq!(
            store.money(1).unwrap(),
            money,
            "the turn-in pays the last reward"
        );
    }

    #[test]
    fn auto_complete_quests_finish_on_their_last_task() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = catalog(dir.path(), true);
        let mut store = store(dir.path());
        gather(&mut store, &catalog, 11);
        gather(&mut store, &catalog, 12);
        assert!(store.quest_journal(1).unwrap()[0].completed);
    }
}
