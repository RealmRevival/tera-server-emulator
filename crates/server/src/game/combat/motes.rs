// SPDX-License-Identifier: AGPL-3.0-only
//! Motes (`combat/skills/motes.tsv`): drops a skill puts on the ground ahead of its caster,
//! farther the longer it was charged. They work on whoever picks them up.

use super::*;
use crate::game::{npcs::PLAYER_BODY, terrain};

/// A mote comes this much nearer to its caster until there is a place for it.
const STEP: f32 = 15.0;
/// It falls no deeper than this.
const DEEPEST: f32 = 300.0;

/// A mote waiting for its time in the cast.
pub(super) struct Pending {
    action_id: u32,
    mote: tera_assets::Mote,
    distance: f32,
    pub(super) at: tokio::time::Instant,
}

/// Plans the mote of the cast `action_id`, which starts at `now`. It uses up the charge.
pub(super) fn schedule(
    visit: &mut Visit,
    skill_id: u32,
    (action_id, speed): (u32, f32),
    now: tokio::time::Instant,
) {
    let charged = std::mem::take(&mut visit.combat.charged);
    if let Some(mote) = tera_assets::mote(visit.template_id(), skill_id) {
        let delay = scale_ms(mote.delay_ms as i32, speed).max(0) as u64;
        visit.combat.motes.push(Pending {
            action_id,
            mote,
            distance: PLAYER_BODY.0 + charged * mote.distance,
            at: now + Duration::from_millis(delay),
        });
    }
}

/// Puts down the motes that are due. A cast that was broken off makes none, nor do the dead.
pub(super) fn tick(
    npcs: &WorldNpcs,
    visit: &mut Visit,
    now: tokio::time::Instant,
) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    for pending in visit
        .combat
        .motes
        .extract_if(.., |mote| mote.at <= now)
        .collect::<Vec<_>>()
    {
        let running = visit.combat.active_skill.as_ref();
        if visit.vitals().hp <= 0
            || running.is_none_or(|action| action.action_id != pending.action_id)
        {
            continue;
        }
        follow(visit, pending.at);
        let (zone, xyz) = visit.location();
        let place = landing(zone, xyz, visit.heading(), pending.distance);
        let (owners, name) = (visit.drop_owners(), visit.character().Name.clone());
        let frame = npcs.lock().place_drop(
            visit.world_space(),
            place,
            (&owners, &name),
            (pending.mote.item_id, 1),
            visit.game_id(),
        )?;
        visit.broadcast_space_except(&frame);
        frames.push(frame);
    }
    Ok(frames)
}

/// Where a mote thrown `distance` ahead comes to lie: on the ground, in sight of its caster, or
/// else a little nearer; at the feet if there is no such place.
fn landing(zone: i32, xyz: [f32; 3], heading: i16, distance: f32) -> [f32; 3] {
    let raised = |[x, y, z]: [f32; 3]| [x, y, z + PLAYER_BODY.1 * 0.5];
    std::iter::successors(Some(distance), |far| Some(far - STEP))
        .take_while(|&far| far > 0.0)
        .find_map(|far| {
            let there = placed::ahead(xyz, heading, far);
            if !terrain::floor_in_reach(zone, there) {
                return None;
            }
            let ground = terrain::ground_below(zone, there).unwrap_or(there[2]);
            let place = [there[0], there[1], ground];
            let near = xyz[2] - ground <= DEEPEST;
            (near && terrain::sees(zone, raised(xyz), raised(place))).then_some(place)
        })
        .unwrap_or(xyz)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mote_lands_on_the_way_its_caster_faces() {
        let at = [100.0, 50.0, 7.0];
        let rounded = |place: [f32; 3]| place.map(f32::round);
        assert_eq!(rounded(landing(5, at, 0, 468.0)), [568.0, 50.0, 7.0]);
        assert_eq!(rounded(landing(5, at, 16_384, 10.0)), [100.0, 60.0, 7.0]);
        // Nowhere to go: at the feet.
        assert_eq!(landing(5, at, 0, 0.0), at);
    }
}
