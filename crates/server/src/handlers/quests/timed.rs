// SPDX-License-Identifier: AGPL-3.0-only
//! Tasks with a time limit (`제한시간`), such as a hunt to finish in five minutes. When the time
//! runs out, the task's progress is lost and the clock starts again. Escorts and defences keep
//! their own clock (see [`super::escort`]).

use std::{io, sync::Arc};

use tera_database::SavedQuest;
use tera_datacenter::{RuntimeCatalog, TaskKind};
use tokio::time::{Duration, Instant};

use crate::{
    persistence::{Database, with_database},
    social::system_chat,
    world::Visit,
};

/// A running time limit. It belongs to the session: logging in again starts it anew.
pub struct TimedTask {
    quest: i32,
    task: i32,
    limit: Duration,
    ends: Instant,
}

/// Starts the clocks of the tasks that became active and drops those of finished ones.
pub fn sync(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    rows: &[SavedQuest],
) -> io::Result<Vec<Vec<u8>>> {
    let active: Vec<_> = rows
        .iter()
        .filter(|row| !row.completed && row.step > 0)
        .filter_map(|row| {
            let task = catalog.quest(row.id)?.task(row.step)?;
            let timed = task.time_limit_s > 0
                && !matches!(
                    task.kind(),
                    TaskKind::Unsupported | TaskKind::Escort | TaskKind::Defend
                );
            timed.then_some((row.id, row.step, task.time_limit_s))
        })
        .collect();
    let clocks = &mut visit.quest.timed;
    clocks.retain(|clock| {
        active
            .iter()
            .any(|&(quest, task, _)| (quest, task) == (clock.quest, clock.task))
    });
    let mut frames = Vec::new();
    for (quest, task, seconds) in active {
        if clocks
            .iter()
            .any(|clock| (clock.quest, clock.task) == (quest, task))
        {
            continue;
        }
        let limit = Duration::from_secs(u64::from(seconds));
        clocks.push(TimedTask {
            quest,
            task,
            limit,
            ends: Instant::now() + limit,
        });
        frames.extend(system_chat(&format!(
            "This task has a time limit of {} minutes.",
            seconds.div_ceil(60)
        ))?);
    }
    Ok(frames)
}

/// When the next time limit runs out.
pub fn next_check(visit: &Visit) -> Option<Instant> {
    visit.quest.timed.iter().map(|clock| clock.ends).min()
}

/// Starts the tasks whose time ran out over.
pub async fn tick(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let now = Instant::now();
    let mut late = Vec::new();
    for clock in &mut visit.quest.timed {
        if now >= clock.ends {
            clock.ends = now + clock.limit;
            late.push((clock.quest, clock.task));
        }
    }
    if late.is_empty() {
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let restarted = with_database(db.clone(), move |store| {
        let mut restarted = Vec::new();
        for (quest, task) in late {
            if store
                .restart_quest_task(owner, quest, task)
                .map_err(io::Error::other)?
            {
                restarted.push(quest);
            }
        }
        Ok(restarted)
    })
    .await?;
    if restarted.is_empty() {
        return Ok(Vec::new());
    }
    let mut frames = system_chat("Time ran out; the task starts again.")?;
    frames.extend(super::journal::changed(db, catalog, visit, restarted, Vec::new()).await?);
    Ok(frames)
}
