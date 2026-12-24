// SPDX-License-Identifier: AGPL-3.0-only
//! Hooks: a strike or a lock catches, and then the caster drags whom it has caught to itself, or
//! flies to them (`combat/skills/hooks.tsv`).

use super::*;
use crate::{npcs::Dragged, online::WorkEvent};
use tera_assets::{Hook, HookKind};

/// How near the caster must land to whom it has caught.
const NEAR: f32 = 500.0;
/// How far off the place that the client names a flight may end.
const OFF: f32 = 1.0;

/// A hook that waits for its moment.
pub(super) struct PendingHook {
    pub(super) due_at: Instant,
    action_id: u32,
    skill_id: u64,
    hook: Hook,
    /// Where the client wants to land.
    dest: [f32; 3],
}

/// Puts the hook of a skill that starts at `now` on its time.
pub(super) fn schedule(
    visit: &mut Visit,
    (action_id, skill_id): (u32, u64),
    now: Instant,
    speed: f32,
    dest: [f32; 3],
) {
    let hook = tera_assets::skill_hook(visit.template_id(), skill_template(skill_id));
    visit
        .combat
        .pending_hooks
        .extend(hook.map(|hook| PendingHook {
            due_at: now + Duration::from_millis(scale_ms(hook.at_ms, speed).max(0) as u64),
            action_id,
            skill_id,
            hook,
            dest,
        }));
}

/// Pulls the hooks due by `now`. Those of a cut action are forgotten.
pub(super) fn tick(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
    now: Instant,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if visit.combat.pending_hooks.iter().all(|it| it.due_at > now) {
        return Ok(frames);
    }
    let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut visit.combat.pending_hooks)
        .into_iter()
        .partition(|pending| pending.due_at <= now);
    visit.combat.pending_hooks = waiting;
    for pending in due {
        let active = visit.combat.active_skill.as_ref();
        let Some(active) = active.filter(|it| it.action_id == pending.action_id) else {
            continue;
        };
        if pending.hook.kind == HookKind::Swap {
            follow(visit, pending.due_at);
            frames.extend(place_swap::swap(catalog, npcs, visit)?);
            continue;
        }
        let mut caught: Vec<_> = match pending.hook.kind {
            HookKind::Fetch => visit.combat.fired_locks.targets.iter().copied().collect(),
            _ => active.hit_targets.iter().map(|&(_, id)| id).collect(),
        };
        caught.sort_unstable();
        caught.dedup();
        if visit.vitals().hp <= 0 || caught.is_empty() {
            continue;
        }
        follow(visit, pending.due_at);
        if pending.hook.kind == HookKind::Fly {
            frames.extend(fly(npcs, visit, &pending, caught[0])?);
            continue;
        }
        let (_, at) = visit.location();
        let to = placed::ahead(at, visit.heading(), pending.hook.ahead);
        let by = visit.game_id();
        for target in caught {
            frames.extend(pull((catalog, npcs), visit, (by, false), target, to)?);
        }
    }
    Ok(frames)
}

/// Draws `target`, a monster or a player, `to` a place on the chain of `by`, and shows it.
/// `captures` for one that a projectile has laid around it. `None` when there is nobody.
pub(super) fn pull(
    (catalog, npcs): (&RuntimeCatalog, &WorldNpcs),
    visit: &Visit,
    (by, captures): (u64, bool),
    target: u64,
    to: [f32; 3],
) -> io::Result<Option<Vec<u8>>> {
    let monster = npcs.lock().drag(visit.world_space(), target, to);
    let is_player = monster.is_none();
    let dragged = monster.or_else(|| drag_player((catalog, npcs), visit, target, to));
    let Some(dragged) = dragged else {
        return Ok(None);
    };
    let [x, y, z] = dragged.at;
    let frame = S_INSTANT_PULL {
        Projectile: by,
        Target: target,
        // Its client does not have to be in a certain skill.
        Skill: u64::MAX,
        X: x,
        Y: y,
        Z: z,
        Heading: dragged.heading,
        Moved: dragged.moved,
        Captures: captures,
    }
    .encode()?;
    if is_player {
        visit.broadcast_space_except(&frame);
    } else {
        visit.broadcast_npc_viewers(target, &frame);
    }
    Ok(Some(frame))
}

/// Draws a player as [`crate::npcs::NpcRegistry::drag`] does with a monster. Nobody on a mount or
/// in the air follows.
fn drag_player(
    (catalog, npcs): (&RuntimeCatalog, &WorldNpcs),
    visit: &Visit,
    target: u64,
    to: [f32; 3],
) -> Option<Dragged> {
    let now = Instant::now();
    let id = visit.character().Id;
    let (from, heading, follows) = {
        let online = visit.online().lock();
        let caster = online.players.get(&id)?;
        let mut others = online.players.values();
        let player = others.find(|it| it.game_id() == target)?;
        if player.id == id || player.hp <= 0 || !online.same_space(caster, player) {
            return None;
        }
        let held = player.is_held(catalog) || player.reacting(now).is_some();
        let on_foot = !player.flying && player.soaring.is_none() && !player.mounted();
        (player.place(now), player.heading, held && on_foot)
    };
    let stay = Dragged {
        at: from,
        heading,
        moved: false,
    };
    if !follows || dist_sq(from, to) > crate::npcs::CHAIN_REACH.powi(2) {
        return Some(stay);
    }
    let body = crate::npcs::PLAYER_BODY;
    let clear = npcs
        .lock()
        .stop_at_obstacles(visit.world_space(), Some(target), body, from, to);
    let zone = visit.location().0;
    let end = crate::game::terrain::walk_reachable(zone, from, clear, false).end;
    if (end[0] - to[0]).hypot(end[1] - to[1]) > crate::npcs::CHAIN_NEAR {
        return Some(stay);
    }
    let mut online = visit.online().lock();
    let mut others = online.players.values_mut();
    let player = others.find(|it| it.game_id() == target)?;
    player.put_down(end);
    let _ = player.work_mailbox.try_send(WorkEvent::Dragged(end));
    Some(Dragged {
        at: end,
        moved: true,
        ..stay
    })
}

/// Lets the caster fly to `target`, where its client wants to land. It stays if that is too far
/// from the target or the way is not free.
fn fly(
    npcs: &WorldNpcs,
    visit: &mut Visit,
    pending: &PendingHook,
    target: u64,
) -> io::Result<Option<Vec<u8>>> {
    let to = pending.dest;
    let body = rivals::body_of(&rivals::bodies(visit), target)
        .or_else(|| npcs.lock().hit_body(visit.world_space(), target));
    let Some(body) = body.filter(|_| is_valid_coord(to)) else {
        return Ok(None);
    };
    let (zone, from) = visit.location();
    let near = (body.center[0] - to[0]).hypot(body.center[1] - to[1]) <= NEAR;
    let end = crate::game::terrain::walk_reachable(zone, from, to, false).end;
    if !near || (end[0] - to[0]).hypot(end[1] - to[1]) > OFF {
        return Ok(None);
    }
    let way = (to[1] - from[1]).atan2(to[0] - from[0]);
    let heading = (way * (32_768.0 / std::f32::consts::PI)) as i32 as i16;
    visit.set_down_at(to, heading);
    let frame = S_START_INVERSE_CAPTURE {
        Caster: visit.game_id(),
        Target: target,
        SkillId: pending.skill_id,
        X: to[0],
        Y: to[1],
        Z: to[2],
        Success: true,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&frame);
    Ok(Some(frame))
}
