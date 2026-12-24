// SPDX-License-Identifier: AGPL-3.0-only
//! Escort (`호위Task`) and defence (`수호Task`) tasks. Without a fixed route,
//! the escorted NPC follows the player like a companion; the task completes when the player
//! enters the goal territory with the NPC close by, and a missed time limit restarts the escort
//! beside the player. A defence task completes when its time limit runs
//! out with the defended NPC alive, and the NPC's death restarts the clock.

use std::io;

use tera_database::SavedQuest;
use tera_datacenter::{ActorTemplate, QuestNpc, RuntimeCatalog};
use tokio::time::{Duration, Instant};

use crate::{
    actors,
    followers::{Follower, FollowerKind},
    npcs::WorldNpcs,
    persistence::Database,
    social::quest_message,
    world::Visit,
};

/// How often a running defence checks that its NPC lives.
const DEFENCE_CHECK: Duration = Duration::from_secs(1);

/// The defence the player is running.
pub struct Defence {
    quest: i32,
    task: i32,
    npc: QuestNpc,
    time_limit_s: u32,
    ends: Instant,
}

/// How close the escorted NPC must be when the player reaches the goal territory.
pub const ESCORT_RANGE: f32 = 400.0;
/// Run speed of the escorted NPC, the companions' speed.
const SPEED: i16 = 220;

/// The escort the player is running.
pub struct Escort {
    pub quest: i32,
    pub task: i32,
    pub npc: QuestNpc,
    deadline: Option<Instant>,
    time_limit_s: u32,
}

/// Starts the escort of the player's active escort task, or ends one that is no longer
/// active, and does the same for a defence.
pub fn sync(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    rows: &[SavedQuest],
) -> io::Result<Vec<Vec<u8>>> {
    sync_defence(catalog, visit, rows);
    sync_escort(catalog, visit, rows)
}

fn sync_defence(catalog: &RuntimeCatalog, visit: &mut Visit, rows: &[SavedQuest]) {
    let active = rows.iter().filter(|row| !row.completed).find_map(|row| {
        let task = catalog.quest(row.id)?.task(row.step)?;
        Some((row.id, row.step, task.defended()?, task.time_limit_s))
    });
    visit.quest.defence = match (active, visit.quest.defence.take()) {
        (Some((quest, task, _, _)), Some(defence))
            if defence.quest == quest && defence.task == task =>
        {
            Some(defence)
        }
        (Some((quest, task, npc, time_limit_s)), _) => Some(Defence {
            quest,
            task,
            npc,
            time_limit_s,
            ends: Instant::now() + Duration::from_secs(u64::from(time_limit_s.max(1))),
        }),
        (None, _) => None,
    };
}

/// When the escort or defence next needs attention.
pub fn next_check(visit: &Visit) -> Option<Instant> {
    let escort = visit
        .quest
        .escort
        .as_ref()
        .and_then(|escort| escort.deadline);
    let defence = visit
        .quest
        .defence
        .as_ref()
        .map(|defence| defence.ends.min(Instant::now() + DEFENCE_CHECK));
    escort.into_iter().chain(defence).min()
}

/// Restarts a late escort, restarts a defence whose NPC died, and completes a defence whose
/// time ran out.
pub async fn tick(
    db: Database,
    catalog: std::sync::Arc<RuntimeCatalog>,
    npcs: &WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = check_deadline(&catalog, visit)?;
    let Some((npc, quest, time_limit_s, ends)) = visit.quest.defence.as_ref().map(|defence| {
        let Defence { npc, quest, .. } = *defence;
        (npc, quest, defence.time_limit_s, defence.ends)
    }) else {
        return Ok(frames);
    };
    if npcs.lock().living(visit.world_space(), npc) == Some(false) {
        if let Some(defence) = visit.quest.defence.as_mut() {
            defence.ends = Instant::now() + Duration::from_secs(u64::from(time_limit_s.max(1)));
        }
        // The defence starts again.
        frames.extend(quest_message("SMT_FAILED_QUEST", quest)?);
        return Ok(frames);
    }
    if Instant::now() >= ends {
        visit.quest.defence = None;
        frames.extend(
            super::credit_objectives(db, catalog, visit, |_, task| task.defend_credits()).await?,
        );
    }
    Ok(frames)
}

fn sync_escort(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    rows: &[SavedQuest],
) -> io::Result<Vec<Vec<u8>>> {
    let active = rows.iter().filter(|row| !row.completed).find_map(|row| {
        let task = catalog.quest(row.id)?.task(row.step)?;
        Some((row.id, row.step, task.escort_target()?, task.time_limit_s))
    });
    match (active, &visit.quest.escort) {
        (Some((quest, task, npc, _)), Some(escort))
            if escort.quest == quest && escort.task == task =>
        {
            // A map change leaves the NPC behind; it comes back beside the player, and a
            // time limit keeps running.
            if visit.escorted().is_some() {
                return Ok(Vec::new());
            }
            match escort_actor(catalog, visit, npc) {
                Some(actor) => visit.set_follower(FollowerKind::Escort, Some(actor)),
                None => Ok(Vec::new()),
            }
        }
        (Some((quest, task, npc, time_limit_s)), _) => {
            let Some(actor) = escort_actor(catalog, visit, npc) else {
                return Ok(Vec::new());
            };
            let frames = visit.set_follower(FollowerKind::Escort, Some(actor))?;
            visit.quest.escort = Some(Escort {
                quest,
                task,
                npc,
                deadline: limit_end(time_limit_s),
                time_limit_s,
            });
            Ok(frames)
        }
        (None, Some(_)) => {
            visit.quest.escort = None;
            visit.set_follower(FollowerKind::Escort, None)
        }
        (None, None) => Ok(Vec::new()),
    }
}

/// A missed time limit restarts the escort: the NPC comes back beside the player.
pub fn check_deadline(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some((npc, quest, time_limit_s)) = visit
        .quest
        .escort
        .as_ref()
        .filter(|escort| escort.deadline.is_some_and(|due| Instant::now() >= due))
        .map(|escort| (escort.npc, escort.quest, escort.time_limit_s))
    else {
        return Ok(Vec::new());
    };
    let Some(actor) = escort_actor(catalog, visit, npc) else {
        return Ok(Vec::new());
    };
    let mut frames = visit.set_follower(FollowerKind::Escort, Some(actor))?;
    if let Some(escort) = visit.quest.escort.as_mut() {
        escort.deadline = limit_end(time_limit_s);
    }
    // It took too long and starts again.
    frames.extend(quest_message("SMT_FAILED_QUEST", quest)?);
    Ok(frames)
}

/// The escorted NPC when it follows the player within [`ESCORT_RANGE`].
pub fn escorted_nearby(visit: &Visit) -> Option<QuestNpc> {
    let escort = visit.quest.escort.as_ref()?;
    let actor = visit.escorted()?;
    let (_, [x, y, z]) = visit.location();
    let distance = ((actor.X - x).powi(2) + (actor.Y - y).powi(2) + (actor.Z - z).powi(2)).sqrt();
    (actor.TemplateId == escort.npc.template_id && distance <= ESCORT_RANGE).then_some(escort.npc)
}

fn limit_end(time_limit_s: u32) -> Option<Instant> {
    (time_limit_s > 0).then(|| Instant::now() + Duration::from_secs(u64::from(time_limit_s)))
}

fn escort_actor(catalog: &RuntimeCatalog, visit: &Visit, npc: QuestNpc) -> Option<Follower> {
    let template = catalog.combat.npc(npc)?;
    let (_, [x, y, z]) = visit.location();
    let mut actor = actors::spawn(
        ActorTemplate {
            hunting_zone_id: npc.hunting_zone_id,
            template_id: npc.template_id,
            shape_id: i32::try_from(template.shape_id).unwrap_or_default(),
        },
        [x - 80.0, y, z],
    );
    actor.Owner = visit.game_id();
    actor.Heading = visit.heading();
    actor.RunSpeed = SPEED;
    Some(Follower::Escort(actor))
}
