// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

async fn journal_rows(
    ctx: &ServerContext,
    owner: i32,
) -> io::Result<Vec<tera_database::SavedQuest>> {
    crate::quests::load_journal(ctx.db.clone(), owner).await
}

/// Journal, skill list and quest markers after a quest state change.
async fn quest_frames(ctx: &ServerContext, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = journal::initial(ctx.db.clone(), ctx.catalog.clone(), visit).await?;
    frames.extend(crate::handlers::vanguard::enter(ctx.db.clone(), &ctx.catalog, visit).await?);
    frames.extend(dialog::refresh_markers(ctx.db.clone(), ctx.catalog.clone(), visit).await?);
    Ok(frames)
}

async fn set_quest_step(
    ctx: &ServerContext,
    visit: &mut Visit,
    quest_id: i32,
    step: i32,
    target_count: i32,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let saved = with_database(ctx.db.clone(), move |db| {
        db.gm_set_quest_step(owner, quest_id, step, target_count)
            .map_err(io::Error::other)
    })
    .await?;
    if !saved {
        return Ok(Outcome::fail(format!(
            "Quest #{quest_id} could not be saved."
        )));
    }
    let frames = quest_frames(ctx, visit).await?;
    Ok(Outcome::done(
        format!("Quest #{quest_id} is at task {step}."),
        frames,
    ))
}

pub(super) async fn start_quest(
    ctx: &ServerContext,
    visit: &mut Visit,
    args: &Args,
) -> io::Result<Outcome> {
    let quest_id = int(args, 0) as i32;
    let Some(quest) = ctx.catalog.quest(quest_id) else {
        return Ok(Outcome::fail(format!("Unknown quest #{quest_id}.")));
    };
    let task = match args.int(1) {
        Some(task) => quest.task(task as i32),
        None => quest.first_task(),
    };
    let Some(task) = task else {
        return Ok(Outcome::fail(format!(
            "Quest #{quest_id} has no such task."
        )));
    };
    set_quest_step(
        ctx,
        visit,
        quest_id,
        task.id,
        task.target_count().unwrap_or(1),
    )
    .await
}

pub(super) async fn next_task(
    ctx: &ServerContext,
    visit: &mut Visit,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let quest_id = int(args, 0) as i32;
    let Some(quest) = ctx.catalog.quest(quest_id) else {
        return Ok(Outcome::fail(format!("Unknown quest #{quest_id}.")));
    };
    let row = journal_rows(ctx, owner)
        .await?
        .into_iter()
        .find(|row| row.id == quest_id && !row.completed);
    let Some(row) = row else {
        return Ok(Outcome::fail(format!(
            "Quest #{quest_id} is not in progress."
        )));
    };
    let next = quest
        .task(row.step)
        .and_then(|task| {
            task.next_id
                .or_else(|| task.branches.first().map(|branch| branch.next_id))
        })
        .and_then(|next| quest.task(next));
    let Some(next) = next else {
        return Ok(Outcome::fail(format!(
            "Task {} is the last task of #{quest_id}; use /@complete_all_quest.",
            row.step
        )));
    };
    set_quest_step(
        ctx,
        visit,
        quest_id,
        next.id,
        next.target_count().unwrap_or(1),
    )
    .await
}

pub(super) async fn clear_journal(ctx: &ServerContext, visit: &mut Visit) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let count = with_database(ctx.db.clone(), move |db| {
        db.gm_clear_all_quests(owner).map_err(io::Error::other)
    })
    .await?;
    let frames = quest_frames(ctx, visit).await?;
    Ok(Outcome::done(format!("Forgot {count} quests."), frames))
}

pub(super) async fn clear_quest(
    ctx: &ServerContext,
    visit: &mut Visit,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let quest_id = int(args, 0) as i32;
    let cleared = with_database(ctx.db.clone(), move |db| {
        db.gm_clear_quest(owner, quest_id).map_err(io::Error::other)
    })
    .await?;
    if !cleared {
        return Ok(Outcome::fail(format!(
            "Quest #{quest_id} has no saved state."
        )));
    }
    let frames = quest_frames(ctx, visit).await?;
    Ok(Outcome::done(
        format!("Quest #{quest_id} forgotten."),
        frames,
    ))
}

/// Fails (abandons) an active quest (`fail_quest`).
pub(super) async fn fail_quest(
    ctx: &ServerContext,
    visit: &mut Visit,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let quest_id = int(args, 0) as i32;
    let when = tera_database::GivenUp {
        level: visit.character().Level,
        day: crate::quests::starts::today(visit),
    };
    let failed = with_database(ctx.db.clone(), move |db| {
        db.abandon_quests(owner, &[quest_id], when)
            .map_err(io::Error::other)
    })
    .await?;
    if failed.is_empty() {
        return Ok(Outcome::fail(format!("Quest #{quest_id} is not active.")));
    }
    visit.quest.abandoned.insert(quest_id);
    visit.quest.given_up.insert(quest_id, when);
    let frames = quest_frames(ctx, visit).await?;
    Ok(Outcome::done(format!("Failed quest #{quest_id}."), frames))
}

pub(super) async fn complete_all_quest(
    ctx: &ServerContext,
    visit: &mut Visit,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let open: Vec<i32> = journal_rows(ctx, owner)
        .await?
        .into_iter()
        .filter(|row| !row.completed)
        .map(|row| row.id)
        // Requests are reported in their window.
        .filter(|&quest| ctx.catalog.quest_request(quest).is_none())
        .collect();
    let mut frames = Vec::new();
    let mut completed = 0;
    for quest_id in &open {
        if let Some((quest_frames, _, _)) =
            dialog::force_complete_quest(ctx.db.clone(), ctx.catalog.clone(), visit, *quest_id)
                .await?
        {
            frames.extend(quest_frames);
            completed += 1;
        }
    }
    frames.extend(quest_frames(ctx, visit).await?);
    Ok(Outcome::done(
        format!("Completed {completed} of {} open quests.", open.len()),
        frames,
    ))
}

pub(super) async fn refresh_quest(ctx: &ServerContext, visit: &mut Visit) -> io::Result<Outcome> {
    let frames = quest_frames(ctx, visit).await?;
    Ok(Outcome::done("Quest journal resent.", frames))
}

pub(super) async fn get_quest(
    ctx: &ServerContext,
    visit: &mut Visit,
    args: &Args,
) -> io::Result<Outcome> {
    let owner = visit.character().Id;
    let quest_id = int(args, 0) as i32;
    let row = journal_rows(ctx, owner)
        .await?
        .into_iter()
        .find(|row| row.id == quest_id);
    let title = ctx
        .catalog
        .quest(quest_id)
        .map_or("unknown quest", |quest| quest.title.as_str());
    let message = match row {
        None => format!("#{quest_id} {title}: not started."),
        Some(row) if row.completed => format!("#{quest_id} {title}: completed."),
        Some(row) => format!(
            "#{quest_id} {title}: task {}, progress {}/{}.",
            row.step, row.progress, row.target_count
        ),
    };
    Ok(Outcome::done(message, Vec::new()))
}

pub(super) async fn run(
    ctx: &ServerContext,
    visit: &mut Visit,
    name: &str,
    args: &Args,
) -> io::Result<Outcome> {
    match name {
        "start_quest" | "jump_task" => start_quest(ctx, visit, args).await,
        "next_task" => next_task(ctx, visit, args).await,
        "clear_quest" if args.int(0).is_none() => clear_journal(ctx, visit).await,
        "clear_quest" => clear_quest(ctx, visit, args).await,
        "complete_all_quest" => complete_all_quest(ctx, visit).await,
        "refresh_quest" => refresh_quest(ctx, visit).await,
        "reset_daily_event_quest" => {
            let (db, catalog) = (ctx.db.clone(), &ctx.catalog);
            let frames = crate::handlers::vanguard::gm_new_day(db, catalog, visit).await?;
            Ok(Outcome::done(
                "The day of Vanguard requests starts over.",
                frames,
            ))
        }
        "get_quest" => get_quest(ctx, visit, args).await,
        "fail_quest" => fail_quest(ctx, visit, args).await,
        _ => Ok(Outcome::unhandled()),
    }
}
