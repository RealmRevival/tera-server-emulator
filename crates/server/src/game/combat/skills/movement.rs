// SPDX-License-Identifier: AGPL-3.0-only
//! Skills that move the caster to a target: `dash` rushes (Charging Slash) and `catchBack`
//! (Backstab).

use super::*;

/// How close a rush or catch stops to the target's hit cylinder.
const BODY_GAP: f32 = 25.0;
/// How much closer each catch-back retry tries (emulator choice).
const CATCH_BACK_RETRY: f32 = 10.0;

/// A dash toward a target: it stops at the target and lasts
/// its distance over `Dash@speed`.
pub(super) struct Rush {
    pub(super) end: [f32; 3],
    pub(super) heading: i16,
    /// The target the dash reaches; `0` when it only covered ground.
    pub(super) target: u64,
    pub(super) duration_ms: u64,
}

fn heading_to(from: [f32; 3], to: [f32; 3]) -> i16 {
    let angle = (to[1] - from[1]).atan2(to[0] - from[0]);
    (angle * (32_768.0 / std::f32::consts::PI)) as i32 as i16
}

/// The living enemy the skill aims at: the client's target when it is within `range`,
/// otherwise the nearest one in front.
fn aimed_target(
    npcs: &WorldNpcs,
    visit: &Visit,
    xyz: [f32; 3],
    heading: i16,
    range: f32,
    explicit: u64,
) -> Option<u64> {
    let space = visit.world_space();
    let registry = npcs.lock();
    let in_reach = |id: u64| {
        visit.visible_npcs.contains(&id)
            && registry
                .npc_hp(space, id)
                .is_some_and(|(hp, _, enemy)| hp > 0 && enemy)
            && registry
                .npc_body(space, id)
                .is_some_and(|(at, _, radius)| dist_sq(at, xyz) <= (range + radius).powi(2))
    };
    if explicit != 0 && in_reach(explicit) {
        return Some(explicit);
    }
    registry
        .find_targets(
            space,
            &visit.visible_npcs,
            crate::npcs::TargetQuery {
                origin: xyz,
                heading,
                areas: &[],
                range,
                angle_deg: 30.0,
                max_targets: 1,
                explicit_target: 0,
                explicit_locked: false,
                explicit_only: false,
            },
        )
        .into_iter()
        .next()
}

/// Plans the rush of a `dash` skill. With a target in reach it stops at the target's body;
/// without one it covers the ground toward the client's destination, up to the skill's reach.
pub(super) fn plan_dash(
    npcs: &WorldNpcs,
    visit: &Visit,
    skill: &tera_datacenter::PlayerSkill,
    dash: tera_datacenter::SkillDash,
    aim: ([f32; 3], i16, [f32; 3]),
    explicit: u64,
) -> Rush {
    let (xyz, heading, dest) = aim;
    let range = skill.attack_range.max(0.0);
    let target = aimed_target(npcs, visit, xyz, heading, range, explicit);
    let body = target.and_then(|id| npcs.lock().npc_body(visit.world_space(), id));
    let (goal, stop, target) = match (target, body) {
        (Some(id), Some((at, _, radius))) => (at, radius + BODY_GAP, id),
        _ if dist_sq(dest, xyz) >= 1.0 => (dest, 0.0, 0),
        _ => {
            let rad = f32::from(heading) * (std::f32::consts::PI / 32_768.0);
            let ahead = [
                xyz[0] + rad.cos() * range,
                xyz[1] + rad.sin() * range,
                xyz[2],
            ];
            (ahead, 0.0, 0)
        }
    };
    let (dx, dy) = (goal[0] - xyz[0], goal[1] - xyz[1]);
    let distance = (dx * dx + dy * dy).sqrt();
    let travel = (distance - stop).max(0.0).min(range.max(1.0));
    let heading = if distance > 1.0 {
        heading_to(xyz, goal)
    } else {
        heading
    };
    let end = if distance > 1.0 {
        [
            xyz[0] + dx / distance * travel,
            xyz[1] + dy / distance * travel,
            if target != 0 { goal[2] } else { xyz[2] },
        ]
    } else {
        xyz
    };
    // The rush stops at object NPCs, walks without the falling check
    // and ends at the last walkable point; it lasts the distance it actually covers.
    let end = npcs.lock().stop_at_obstacles(
        visit.world_space(),
        None,
        crate::game::npcs::PLAYER_BODY,
        xyz,
        end,
    );
    let end = crate::game::terrain::walk_reachable(visit.location().0, xyz, end, false).end;
    let covered = (end[0] - xyz[0]).hypot(end[1] - xyz[1]);
    Rush {
        end,
        heading,
        target,
        duration_ms: (f64::from(covered) * 1000.0 / f64::from(dash.speed.max(1.0))) as u64,
    }
}

/// Where a `catchBack` skill puts its caster: behind the target, facing it.
/// The spot must be walkable from the target and from
/// the caster; retries shrink the gap toward the target's body until it
/// is. `None` without a target in reach or a walkable spot. Backstab of the Valkyrie finds only
/// the enemy that carries its runemarks.
pub(super) fn plan_catch_back(
    npcs: &WorldNpcs,
    visit: &Visit,
    skill: &tera_datacenter::PlayerSkill,
    aim: ([f32; 3], i16),
    explicit: u64,
) -> Option<([f32; 3], i16)> {
    let (xyz, heading) = aim;
    let marks = !tera_assets::runemark_rules(skill.template_id, skill.skill_id).is_empty();
    let target = if marks {
        visit.marked_enemy()?
    } else {
        aimed_target(npcs, visit, xyz, heading, skill.attack_range, explicit)?
    };
    let (at, facing, radius) = npcs.lock().npc_body(visit.world_space(), target)?;
    if marks && dist_sq(at, xyz).sqrt() > skill.attack_range + radius {
        return None;
    }
    let behind = f32::from(facing) * (std::f32::consts::PI / 32_768.0) + std::f32::consts::PI;
    let zone = visit.location().0;
    let mut gap = radius + BODY_GAP;
    loop {
        let spot = [
            at[0] + behind.cos() * gap,
            at[1] + behind.sin() * gap,
            at[2],
        ];
        let clear = npcs.lock().stop_at_obstacles(
            visit.world_space(),
            Some(target),
            crate::game::npcs::PLAYER_BODY,
            at,
            spot,
        ) == spot;
        let from_target = crate::game::terrain::walk_reachable(zone, at, spot, true);
        if clear && from_target.reached {
            let spot = from_target.end;
            if crate::game::terrain::walk_reachable(zone, xyz, spot, true).reached {
                return Some((spot, heading_to(spot, at)));
            }
        }
        if gap <= radius {
            return None;
        }
        gap = (gap - CATCH_BACK_RETRY).max(radius);
    }
}
