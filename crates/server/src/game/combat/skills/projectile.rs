// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

/// Room for an NPC's body around a projectile's own radius. GF ships no NPC body radii.
pub(super) const PROJECTILE_BODY_ALLOWANCE: f32 = 30.0;

/// The NPC a projectile hits and how far it flies to reach it. The client aims with the
/// cast's destination (its crosshair end point) or names a target; the projectile stops at
/// the end point, so it does not pass through the terrain the crosshair rests on.
pub(super) fn aim_projectile(
    npcs: &WorldNpcs,
    visit: &Visit,
    projectile: tera_datacenter::ProjectileSpec,
    origin: [f32; 3],
    heading: i16,
    dest: [f32; 3],
    target: u64,
) -> Option<(u64, f32)> {
    let space = visit.world_space();
    let reach = projectile.range + projectile.radius + PROJECTILE_BODY_ALLOWANCE;
    let radius = projectile.radius + PROJECTILE_BODY_ALLOWANCE;
    let registry = npcs.lock();
    if target != 0
        && visit.visible_npcs.contains(&target)
        && let Some(xyz) = registry.npc_position(space, target)
    {
        let flight = dist_sq(origin, xyz).sqrt();
        if flight <= reach {
            return Some((target, flight));
        }
    }
    let (dx, dy) = (dest[0] - origin[0], dest[1] - origin[1]);
    let aimed = (dx * dx + dy * dy).sqrt();
    let (dir, length) = if aimed > 1.0 {
        ([dx / aimed, dy / aimed], aimed.min(projectile.range))
    } else {
        let rad = f32::from(heading) * (std::f32::consts::PI / 32_768.0);
        ([rad.cos(), rad.sin()], projectile.range)
    };
    let npc = registry.projectile_target(space, &visit.visible_npcs, origin, dir, length, radius);
    drop(registry);
    let opponent = duels::opponent_in_path(visit, (origin, dir), (length, radius));
    npc.into_iter()
        .chain(opponent)
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
}
