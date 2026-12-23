// SPDX-License-Identifier: AGPL-3.0-only
use super::execution::Aim;
use super::*;

/// Room for a player's body and movement around a projectile's own radius.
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
        && let Some((xyz, _, body)) = registry.npc_body(space, target)
    {
        let flight = (dist_sq(origin, xyz).sqrt() - body).max(0.0);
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
    let width = projectile.radius;
    let npc = registry.projectile_target(space, &visit.visible_npcs, origin, dir, length, width);
    drop(registry);
    let opponent = duels::opponent_in_path(visit, (origin, dir), (length, radius));
    npc.into_iter()
        .chain(opponent)
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
}

/// How far beside an arrow's way a body may stand that the client named: it has moved since (an
/// emulator choice).
const CROSSHAIR_ALLOWANCE: f32 = 50.0;
/// How far apart the arrows of one shot may fly, as the cosine of 30 degrees (an emulator
/// choice).
const ARROWS_APART: f32 = 0.866;

/// The directions of a shot's arrows: to the crosshair, or ahead when it names no place.
fn arrow_ways(crosshair: &Crosshair, xyz: [f32; 3], heading: i16) -> Vec<[f32; 2]> {
    let mut ways: Vec<[f32; 2]> = crosshair
        .ends
        .iter()
        .filter_map(|end| {
            let (x, y) = (end[0] - xyz[0], end[1] - xyz[1]);
            let length = x.hypot(y);
            (length > 1.0).then(|| [x / length, y / length])
        })
        .collect();
    if let Some(&[x, y]) = ways.first() {
        ways.retain(|way| way[0] * x + way[1] * y >= ARROWS_APART);
    } else {
        let facing = crate::game::hit_area::facing(heading);
        ways.push([facing.cos(), facing.sin()]);
    }
    ways
}

/// Whom a shot with this `area` strikes: the targets the client's crosshair found, as many as
/// the area allows, if they stand on the way there and no wall hides them. A shot nobody aimed
/// strikes the first on its way (an emulator choice).
pub(super) fn shot_targets(
    npcs: &WorldNpcs,
    visit: &Visit,
    area: &tera_datacenter::SkillArea,
    aim: Aim,
    cast: &SkillCast,
) -> Vec<u64> {
    let space = visit.world_space();
    let most = area.max_targets.max(1) as usize;
    let Aim { xyz, heading, dest } = aim;
    let opponent = duels::opponent_body(visit);
    let mut targets = match &cast.shot_at {
        Some(crosshair) => {
            let ways = arrow_ways(crosshair, xyz, heading);
            let registry = npcs.lock();
            let on_its_way = |&target: &u64| {
                ways.iter().any(|&way| match opponent {
                    Some((id, body)) if id == target => {
                        crate::game::hit_area::on_way(body, (xyz, way), CROSSHAIR_ALLOWANCE)
                    }
                    _ => registry.stands_on_way(space, target, (xyz, way), CROSSHAIR_ALLOWANCE),
                })
            };
            let targets = crosshair.targets.iter().copied();
            targets.filter(on_its_way).collect()
        }
        None if cast.target != 0 => vec![cast.target],
        None => {
            let (dx, dy) = (dest[0] - xyz[0], dest[1] - xyz[1]);
            let facing = if dx.hypot(dy) > 1.0 {
                dy.atan2(dx)
            } else {
                crate::game::hit_area::facing(heading)
            };
            let from = (xyz, [facing.cos(), facing.sin()]);
            let mut met = npcs.lock().projectile_targets(
                space,
                &visit.visible_npcs,
                from,
                (area.radius, 0.0),
                most,
            );
            let path = (area.radius, PROJECTILE_BODY_ALLOWANCE);
            met.extend(duels::opponent_in_path(visit, from, path));
            met.sort_by(|(_, a), (_, b)| a.total_cmp(b));
            met.into_iter().map(|(target, _)| target).collect()
        }
    };
    let registry = npcs.lock();
    targets.retain(|&target| {
        registry
            .hit_body(space, target)
            .or(opponent
                .filter(|&(id, _)| id == target)
                .map(|(_, body)| body))
            .is_none_or(|body| crate::game::hit_area::in_sight(space.zone_id(), area, xyz, body))
    });
    // The nearest first: an arrow goes through as many as it can.
    let away = |target: &u64| {
        let body = match opponent {
            Some((id, body)) if id == *target => Some(body),
            _ => registry.hit_body(space, *target),
        };
        body.map_or(0.0, |body| dist_sq(xyz, body.center).sqrt() - body.radius)
    };
    targets.sort_by(|a, b| away(a).total_cmp(&away(b)));
    targets.truncate(most);
    targets
}
