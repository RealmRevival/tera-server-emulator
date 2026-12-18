// SPDX-License-Identifier: AGPL-3.0-only
//! Escort tasks (`호위Task`). GF strips the escort's route and AI, so the escorted NPC follows
//! the player like a companion; the task completes when the player enters the goal territory
//! with the NPC close by, and a missed time limit restarts the escort beside the player.

use std::io;

use tera_database::SavedQuest;
use tera_datacenter::{ActorTemplate, QuestNpc, RuntimeCatalog};
use tera_protocol::packets::S_SPAWN_NPC;
use tokio::time::{Duration, Instant};

use crate::{actors, social::system_chat, world::Visit};

/// How close the escorted NPC must be when the player reaches the goal territory.
pub const ESCORT_RANGE: f32 = 400.0;
/// Run speed of the escorted NPC, the companions' speed.
const SPEED: i16 = 220;

/// The escort the player is running.
pub struct Escort {
    pub quest: i32,
    pub task: i32,
    pub npc: QuestNpc,
    /// The companion the escort replaced, restored when it ends.
    previous: Option<S_SPAWN_NPC>,
    deadline: Option<Instant>,
    time_limit_s: u32,
}

/// Starts the escort of the player's active escort task, or ends one that is no longer
/// active.
pub fn sync(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    rows: &[SavedQuest],
) -> io::Result<Vec<Vec<u8>>> {
    let active = rows.iter().filter(|row| !row.completed).find_map(|row| {
        let task = catalog.quest(row.id)?.task(row.step)?;
        Some((row.id, row.step, task.escort_target()?, task.time_limit_s))
    });
    match (active, &visit.escort) {
        (Some((quest, task, _, _)), Some(escort))
            if escort.quest == quest && escort.task == task =>
        {
            Ok(Vec::new())
        }
        (Some((quest, task, npc, time_limit_s)), _) => {
            let previous = match visit.escort.take() {
                Some(escort) => escort.previous,
                None => visit.companion(),
            };
            let Some(actor) = escort_actor(catalog, visit, npc) else {
                return Ok(Vec::new());
            };
            let frames = visit.set_companion(Some(actor))?;
            visit.escort = Some(Escort {
                quest,
                task,
                npc,
                previous,
                deadline: deadline(time_limit_s),
                time_limit_s,
            });
            Ok(frames)
        }
        (None, Some(_)) => {
            let previous = visit.escort.take().and_then(|escort| escort.previous);
            visit.set_companion(previous)
        }
        (None, None) => Ok(Vec::new()),
    }
}

/// A missed time limit restarts the escort: the NPC comes back beside the player.
pub fn check_deadline(catalog: &RuntimeCatalog, visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some((npc, time_limit_s)) = visit
        .escort
        .as_ref()
        .filter(|escort| escort.deadline.is_some_and(|due| Instant::now() >= due))
        .map(|escort| (escort.npc, escort.time_limit_s))
    else {
        return Ok(Vec::new());
    };
    let Some(actor) = escort_actor(catalog, visit, npc) else {
        return Ok(Vec::new());
    };
    let mut frames = visit.set_companion(Some(actor))?;
    if let Some(escort) = visit.escort.as_mut() {
        escort.deadline = deadline(time_limit_s);
    }
    frames.extend(system_chat("The escort took too long and starts again.")?);
    Ok(frames)
}

/// The escorted NPC when it follows the player within [`ESCORT_RANGE`].
pub fn escorted_nearby(visit: &Visit) -> Option<QuestNpc> {
    let escort = visit.escort.as_ref()?;
    let actor = visit.companion()?;
    let (_, [x, y, z]) = visit.location();
    let distance = ((actor.X - x).powi(2) + (actor.Y - y).powi(2) + (actor.Z - z).powi(2)).sqrt();
    (actor.TemplateId == escort.npc.template_id && distance <= ESCORT_RANGE).then_some(escort.npc)
}

fn deadline(time_limit_s: u32) -> Option<Instant> {
    (time_limit_s > 0).then(|| Instant::now() + Duration::from_secs(u64::from(time_limit_s)))
}

fn escort_actor(catalog: &RuntimeCatalog, visit: &Visit, npc: QuestNpc) -> Option<S_SPAWN_NPC> {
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
    Some(actor)
}
