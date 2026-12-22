// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

/// Only a unique, ready object for the arrow's own objective can consume the contact.
pub fn prepare_arrow(
    visit: &mut Visit,
    catalog: &RuntimeCatalog,
    arrow: &tera_datacenter::NpcTemplate,
    marker: [f32; 3],
) -> io::Result<Vec<Vec<u8>>> {
    if visit.vitals().hp <= 0 || visit.work_objects.active.is_some() {
        return Ok(Vec::new());
    }
    let Some(task) = catalog
        .quest(arrow.hide_quest_id)
        .and_then(|quest| quest.task(arrow.hide_quest_task_id))
        .filter(|task| task.kind() == tera_datacenter::TaskKind::WorkObject)
    else {
        return Ok(Vec::new());
    };
    let (zone, xyz) = visit.location();
    let mut candidates = visit.work_objects.visible.iter().filter(|w| {
        w.available
            && !w.in_use
            && w.template.quest_id == arrow.hide_quest_id
            && task
                .work_object_ids()
                .any(|id| id == w.template.template_id)
            && w.near(zone, marker, VISUAL_NPC_RANGE)
            && w.near(zone, xyz, VISUAL_NPC_RANGE)
    });
    let Some(target) = candidates.next() else {
        return Ok(Vec::new());
    };
    if candidates.next().is_some() {
        return Ok(Vec::new());
    }
    start_prepare(visit, target.game_id)
}

pub fn prepare_visual_npc(visit: &mut Visit, npc: QuestNpc) -> io::Result<Option<Vec<Vec<u8>>>> {
    if visit.vitals().hp <= 0 || visit.work_objects.active.is_some() {
        return Ok(None);
    }
    let (zone, xyz) = visit.location();
    let Some(game_id) = visit
        .work_objects
        .visible
        .iter()
        .find(|w| {
            w.available && !w.in_use && w.template.visual_npc == Some(npc) && w.in_range(zone, xyz)
        })
        .map(|w| w.game_id)
    else {
        return Ok(None);
    };
    start_prepare(visit, game_id).map(Some)
}

/// Starts the work; the callers check how far away the player may stand.
fn start_prepare(visit: &mut Visit, target_game_id: u64) -> io::Result<Vec<Vec<u8>>> {
    let (_, xyz) = visit.location();
    let user = visit.game_id();
    let Some(work) = visit
        .work_objects
        .visible
        .iter_mut()
        .find(|w| w.game_id == target_game_id && w.available && !w.in_use)
    else {
        return Ok(Vec::new());
    };
    work.in_use = true;
    let prepare_ms = work.template.prepare_ms.min(30_000);
    let start_script = work.template.start_script_id;
    let social = work.template.social_motion_id;
    let game_id = work.game_id;
    visit.work_objects.active = Some(ActivePrepare {
        game_id,
        deadline: Instant::now() + Duration::from_millis(prepare_ms),
        origin: xyz,
    });
    let mut frames = vec![
        S_SET_WORKOBJECT {
            GameId: game_id,
            State: WORK_BUSY,
        }
        .encode()?,
        S_PREPARE_WORKOBJECT {
            User: user,
            WorkObject: game_id,
        }
        .encode()?,
    ];
    if start_script > 0 {
        frames.push(
            S_START_ACTION_SCRIPT {
                GameId: game_id,
                ScriptId: start_script,
                ..Default::default()
            }
            .encode()?,
        );
    }
    if social > 0 {
        frames.push(
            S_SOCIAL {
                Target: user,
                Animation: social as u32,
                ..Default::default()
            }
            .encode()?,
        );
    }
    Ok(frames)
}

/// Cancels a work-object preparation: the object returns to ready and the social stops.
/// `destination` is the movement target of the location report: the client reports the start of
/// a walk with its current position and a distant destination, so both are checked.
pub fn on_movement(visit: &mut Visit, destination: [f32; 3]) -> io::Result<Vec<Vec<u8>>> {
    let (_, xyz) = visit.location();
    let away = |origin: [f32; 3], point: [f32; 3]| {
        let [dx, dy, dz] = std::array::from_fn(|i| origin[i] - point[i]);
        dx * dx + dy * dy + dz * dz > PREPARE_MOVE_TOLERANCE * PREPARE_MOVE_TOLERANCE
    };
    let moved = visit
        .work_objects
        .active
        .as_ref()
        .is_some_and(|active| away(active.origin, xyz) || away(active.origin, destination));
    if !moved {
        return Ok(Vec::new());
    }
    let Some(active) = visit.work_objects.active.take() else {
        return Ok(Vec::new());
    };
    let user = visit.game_id();
    let mut social = false;
    if let Some(work) = visit
        .work_objects
        .visible
        .iter_mut()
        .find(|w| w.game_id == active.game_id)
    {
        work.in_use = false;
        social = work.template.social_motion_id > 0;
    }
    let mut frames = vec![
        S_PREPARE_DONE_WORKOBJECT {
            User: user,
            WorkObject: active.game_id,
            Success: false,
        }
        .encode()?,
        S_SET_WORKOBJECT {
            GameId: active.game_id,
            State: WORK_READY,
        }
        .encode()?,
    ];
    if social {
        frames.push(S_SOCIAL_CANCEL { Target: user }.encode()?);
    }
    Ok(frames)
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    if code == opcode::C_PREPARE_WORKOBJECT {
        if visit.vitals().hp <= 0 || visit.work_objects.active.is_some() {
            return Ok(Vec::new());
        }
        let req = C_PREPARE_WORKOBJECT::decode(packet)?;
        let (zone, xyz) = visit.location();
        let reached = visit
            .work_objects
            .visible
            .iter()
            .any(|w| w.game_id == req.GameId && w.in_range(zone, xyz));
        if !reached {
            return Ok(Vec::new());
        }
        return start_prepare(visit, req.GameId);
    }

    if code == opcode::C_END_MOVIE {
        let req = C_END_MOVIE::decode(packet)?;
        let owner = visit.character().Id;
        let class = visit.character().Class;
        let rules = catalog.clone();
        let progress = with_database(db.clone(), move |store| {
            quests::engine::run(
                store,
                &rules,
                owner,
                class,
                quests::engine::Scope::default(),
                |_, task| {
                    Ok((task.kind() == tera_datacenter::TaskKind::Movie
                        && task.movie_id == req.Movie)
                        .then(quests::engine::Finish::default))
                },
            )
        })
        .await?;
        return quests::engine::publish(db, catalog, visit, progress).await;
    }

    Ok(Vec::new())
}
