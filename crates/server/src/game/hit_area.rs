// SPDX-License-Identifier: AGPL-3.0-only
//! Geometry of an authored hit area (`Targeting/AreaList/Area`), shared by players and NPCs.

use std::f32::consts::PI;

use tera_datacenter::SkillArea;

/// How much a target may miss the ring of an area by, unless the area is `exact`.
pub const RADIUS_TOLERANCE: f32 = 25.0;

/// An upright hit cylinder: the center of its base, its radius and its height.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub center: [f32; 3],
    pub radius: f32,
    pub height: f32,
}

/// `heading` in radians, from 16-bit turn units.
pub fn facing(heading: i16) -> f32 {
    f32::from(heading) * (PI / 32_768.0)
}

/// Whether `area`, laid out from `origin` along `facing` (radians), touches `body`.
///
/// The ring between `min_radius` and `radius` lies around a point `offset` away from the
/// origin. A sector opens around the facing turned by both area angles; its apex moves back
/// so that a body touching an edge counts, not only one whose center is inside.
pub fn touches(area: &SkillArea, facing: f32, origin: [f32; 3], body: Body) -> bool {
    let aim = facing + area.offset_angle.to_radians();
    let center = [
        origin[0] + aim.cos() * area.offset,
        origin[1] + aim.sin() * area.offset,
    ];
    if let Some((lowest, highest)) = area.height
        && (body.center[2] + body.height < origin[2] + lowest
            || body.center[2] > origin[2] + highest)
    {
        return false;
    }
    let tolerance = if area.exact { 0.0 } else { RADIUS_TOLERANCE };
    let distance = (body.center[0] - center[0]).hypot(body.center[1] - center[1]);
    if distance < area.min_radius - body.radius - tolerance
        || distance > area.radius + body.radius + tolerance
    {
        return false;
    }
    if area.angle >= 360.0 {
        return true;
    }
    let half = area.angle.to_radians() * 0.5;
    if half <= 0.0 {
        return false;
    }
    let shift = body.radius / half;
    let axis = aim + area.rotate_angle.to_radians();
    let from_apex = [
        body.center[0] - (center[0] - axis.cos() * shift),
        body.center[1] - (center[1] - axis.sin() * shift),
    ];
    let distance = from_apex[0].hypot(from_apex[1]);
    if distance < area.min_radius + shift - body.radius
        || distance > area.radius + shift + body.radius
    {
        return false;
    }
    let off_axis = (from_apex[1].atan2(from_apex[0]) - axis + PI).rem_euclid(2.0 * PI) - PI;
    off_axis.abs() <= half
}

/// Farthest the ground under a target may lie above or below the center of an area that follows
/// it.
const GROUND_SPAN: f32 = 1_000.0;
/// Farthest a sight test looks: a thousand steps of 15 units.
const SIGHT_LIMIT: f32 = 15_000.0;
/// How far above the middle of the area, and above the feet of the target, the sight line runs.
const SIGHT_RAISE: f32 = 25.0;

/// Whether `target` stands within the height of `area` over the `ground` under it.
pub fn follows_ground(area: &SkillArea, origin: [f32; 3], ground: f32, target: Body) -> bool {
    let feet = target.center[2];
    (ground - origin[2]).abs() <= GROUND_SPAN
        && area.height.is_none_or(|(lowest, highest)| {
            feet + target.height >= ground + lowest && feet <= ground + highest
        })
}

/// Whether nothing stands between the caster at `origin` and `target`; a target right beside it
/// needs no sight, but one on another storey does.
pub fn in_sight(zone: i32, area: &SkillArea, origin: [f32; 3], target: Body) -> bool {
    let [x, y, z] = target.center;
    let across = (x - origin[0]).hypot(y - origin[1]);
    if across <= target.radius + RADIUS_TOLERANCE && (z - origin[2]).abs() < target.height {
        return true;
    }
    let middle = area.height.map_or(0.0, |(low, high)| (low + high) * 0.5);
    let from = [origin[0], origin[1], origin[2] + middle + SIGHT_RAISE];
    let to = [x, y, z + SIGHT_RAISE];
    across.hypot(to[2] - from[2]) <= SIGHT_LIMIT && crate::game::terrain::sees(zone, from, to)
}

/// Whether `body` stands within `width` of the way from `origin` along the unit horizontal
/// direction `dir`, ahead of `origin` or around it.
pub fn on_way(body: Body, (origin, dir): ([f32; 3], [f32; 2]), width: f32) -> bool {
    let (x, y) = (body.center[0] - origin[0], body.center[1] - origin[1]);
    let along = x * dir[0] + y * dir[1];
    let side = x * dir[1] - y * dir[0];
    along >= -body.radius && side.abs() <= body.radius + width
}

/// `area` enlarged by `scale` in every direction.
pub fn scaled(mut area: SkillArea, scale: f32) -> SkillArea {
    area.radius *= scale;
    area.min_radius *= scale;
    area.offset *= scale;
    area.height = area.height.map(|(low, high)| (low * scale, high * scale));
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(json: &str) -> SkillArea {
        serde_json::from_str(json).unwrap()
    }

    fn at(x: f32, y: f32, z: f32) -> Body {
        Body {
            center: [x, y, z],
            radius: 20.0,
            height: 50.0,
        }
    }

    fn hits(area: &SkillArea, body: Body) -> bool {
        touches(area, 0.0, [0.0; 3], body)
    }

    #[test]
    fn a_body_stands_on_the_way_ahead_only() {
        let from_here = |body| on_way(body, ([0.0; 3], [0.0, 1.0]), 50.0);
        assert!(from_here(at(69.0, 400.0, 0.0)) && !from_here(at(71.0, 400.0, 0.0)));
        // Around the archer, but not behind.
        assert!(from_here(at(0.0, -19.0, 0.0)) && !from_here(at(0.0, -21.0, 0.0)));
    }

    #[test]
    fn a_thrust_reaches_only_a_narrow_strip_ahead() {
        // Traverse Cut: a 10 degree ring sector whose center lies behind the caster.
        let thrust = area(
            r#"{"Radius":250.0,"MinRadius":125.0,"Angle":10.0,"Offset":-140.0,"Height":[-15.0,65.0]}"#,
        );
        assert!(hits(&thrust, at(60.0, 0.0, 0.0)));
        assert!(hits(&thrust, at(60.0, 25.0, 0.0)));
        assert!(!hits(&thrust, at(60.0, 60.0, 0.0)));
        assert!(!hits(&thrust, at(-60.0, 0.0, 0.0)));
        assert!(!hits(&thrust, at(258.0, 0.0, 0.0)));
        assert!(!hits(&thrust, at(60.0, 0.0, 70.0)));
        assert!(!hits(&thrust, at(60.0, 0.0, -70.0)));
    }

    #[test]
    fn a_wide_sweep_leaves_a_gap_behind_its_axis() {
        let sweep = area(r#"{"Radius":45.0,"Angle":280.0,"RotateAngle":-40.0}"#);
        assert!(hits(&sweep, at(50.0, 0.0, 0.0)));
        // The axis points 40 degrees to one side, so the gap opens on the other.
        let (y, x) = 140.0_f32.to_radians().sin_cos();
        assert!(!hits(&sweep, at(x * 60.0, y * 60.0, 0.0)));
    }

    #[test]
    fn the_tolerance_is_left_out_of_exact_areas() {
        let mut ring = area(r#"{"Radius":25.0}"#);
        assert!(hits(&ring, at(69.0, 0.0, 0.0)));
        assert!(!hits(&ring, at(71.0, 0.0, 0.0)));
        ring.exact = true;
        assert!(!hits(&ring, at(46.0, 0.0, 0.0)));
        assert!(hits(&scaled(ring, 2.0), at(69.0, 0.0, 0.0)));
    }
}
