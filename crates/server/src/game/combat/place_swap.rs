// SPDX-License-Identifier: AGPL-3.0-only
//! Soul Reversal: a cable marks its target, and the next use of the skill lets the Reaper switch
//! places with it (`combat/skills/place_swaps.tsv`). Behind one that does not give way it
//! appears instead, as with any skill that catches from behind.

use super::*;
use crate::online::WorkEvent;
use tera_assets::PlaceSwap;

/// Whom the cable of a caster has marked.
#[derive(Clone, Copy)]
pub(super) struct Mark {
    pub(super) target: u64,
    swap: &'static PlaceSwap,
}

/// Marks `target` when a debuff among `begun` is a cable, and gives the caster what lets it use
/// the skill again. It cannot switch places with bosses, large monsters and objects.
pub(super) fn mark(
    npcs: &WorldNpcs,
    visit: &mut Visit,
    target: u64,
    begun: &[u32],
) -> io::Result<Vec<Vec<u8>>> {
    let swap = tera_assets::place_swap(visit.template_id());
    let Some(swap) = swap.filter(|swap| begun.contains(&swap.cable)) else {
        return Ok(Vec::new());
    };
    visit.combat.swap_mark = Some(Mark { target, swap });
    let space = visit.world_space();
    let gives_way = npcs.lock().gives_way(space, target).unwrap_or(true);
    let ready = if gives_way {
        swap.ready
    } else {
        swap.ready_behind
    };
    let Some(duration) = visit.catalog_handle().abnormality_duration(ready) else {
        return Ok(Vec::new());
    };
    visit.apply_abnormality(ready, duration)
}

/// Lets the caster and whom its cable holds switch places, each looking where it did. Then the
/// cable is gone, and the target is stunned. Nothing happens if a wall is in between or one of
/// them could not stand there.
pub(super) fn swap(
    catalog: &RuntimeCatalog,
    npcs: &WorldNpcs,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    let Some(Mark { target, swap }) = visit.combat.swap_mark.take() else {
        return Ok(frames);
    };
    let space = visit.world_space();
    let (_, own) = visit.location();
    let monster = npcs.lock().npc_position(space, target);
    let place = match monster {
        Some(at) => {
            let registry = npcs.lock();
            let held = registry.carries(space, target, swap.cable);
            (held && registry.gives_way(space, target) == Some(true)).then_some(at)
        }
        None => rival_on_foot(visit, target, swap.cable),
    };
    let Some(there) = place.filter(|&there| free_way(space.zone_id(), own, there)) else {
        return Ok(frames);
    };
    let heading = match monster {
        Some(_) => npcs.lock().place_at(space, target, own),
        None => rival_to(visit, target, own),
    };
    let Some(heading) = heading else {
        return Ok(frames);
    };
    visit.set_down_at(there, visit.heading());
    for (who, [x, y, z], heading) in [
        (visit.game_id(), there, visit.heading()),
        (target, own, heading),
    ] {
        let frame = S_POSITION_SWAP {
            GameId: who,
            X: x,
            Y: y,
            Z: z,
            Heading: heading,
        }
        .encode()?;
        visit.broadcast_space_except(&frame);
        frames.push(frame);
    }
    if monster.is_some() {
        let stun = crate::npcs::SkillAbnormality {
            id: swap.stun,
            landing: None,
            strength: Default::default(),
            shift: Default::default(),
            source: visit.game_id(),
            caster_stats: None,
            duration_scale: 1.0,
            strength_scale: 1.0,
        };
        let mut roll = crate::damage::SplitMix(target);
        let mut registry = npcs.lock();
        let mut shown = registry.strip(space, target, swap.gone, visit.game_id());
        let stunned = registry.apply_skill_abnormality(space, target, &stun, &mut roll);
        shown.extend(stunned.frames);
        drop(registry);
        for frame in shown {
            visit.broadcast_npc_viewers(target, &frame);
            frames.push(frame);
        }
    } else {
        rivals::take_and_give(catalog, visit, target, (&swap.gone, swap.stun));
    }
    Ok(frames)
}

/// Whether the ground leads from one place to the other and back.
fn free_way(zone: i32, from: [f32; 3], to: [f32; 3]) -> bool {
    let leads = |from: [f32; 3], to: [f32; 3]| {
        let end = crate::game::terrain::walk_reachable(zone, from, to, false).end;
        (end[0] - to[0]).hypot(end[1] - to[1]) <= crate::npcs::CHAIN_NEAR
    };
    dist_sq(from, to) <= crate::npcs::CHAIN_REACH.powi(2) && leads(from, to) && leads(to, from)
}

/// Where the rival stands that carries `cable`, unless it rides or flies.
fn rival_on_foot(visit: &Visit, target: u64, cable: u32) -> Option<[f32; 3]> {
    let online = visit.online().lock();
    let mut rivals = online.rivals(visit.character().Id).into_iter();
    let rival = rivals.find(|rival| rival.game_id() == target)?;
    let on_foot = !rival.flying && rival.soaring.is_none() && !rival.mounted();
    (rival.hp > 0 && on_foot && rival.held_abnormalities().contains(&cable))
        .then(|| rival.place(Instant::now()))
}

/// Puts the rival `target` at `place`; returns where it looks.
fn rival_to(visit: &Visit, target: u64, place: [f32; 3]) -> Option<i16> {
    let mut online = visit.online().lock();
    let mut others = online.players.values_mut();
    let rival = others.find(|it| it.game_id() == target)?;
    rival.put_down(place);
    let _ = rival.work_mailbox.try_send(WorkEvent::Dragged(place));
    Some(rival.heading)
}
