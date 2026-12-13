// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn read_impacts(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
    total_atk: f64,
) -> io::Result<Vec<SkillImpact>> {
    let Some(targetings) = first_child(doc, Some(skill), "TargetingList")? else {
        return Ok(Vec::new());
    };
    // Areas are grouped by time, as the targeting index of later impacts depends on it; each
    // keeps its `Targeting@id` and whether it is a super-armor reflection.
    let mut timings = BTreeMap::<_, Vec<(i32, bool, _)>>::new();
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        let timing = fields(doc, Some(targeting))?;
        let time = timing.integer("time", 0);
        let delay = round_ms(time as f32 / rate).clamp(0, 30_000);
        let reflect = timing.text("type") == "super_armor_reflect";
        let id = match timing.integer("id", 0) {
            id if id > 0 => id,
            _ => -1,
        };
        for area in doc.children(areas)? {
            if doc.name(area)? != "Area" {
                continue;
            }
            let attrs = fields(doc, Some(area))?;
            let radius = attrs.float("maxRadius", 0.0);
            if !valid_radius(radius) {
                continue;
            }
            let angle = attrs.float("rangeAngle", 360.0);
            let effect = fields(doc, first_child(doc, Some(area), "Effect")?)?;
            let area = SkillArea {
                radius,
                min_radius: finite(attrs.float("minRadius", 0.0), 0.0).clamp(0.0, radius),
                angle: if angle > 0.0 && angle <= 360.0 {
                    angle
                } else {
                    360.0
                },
                offset: finite(attrs.float("offsetDistance", 0.0), 0.0).clamp(-10_000.0, 10_000.0),
                offset_angle: finite(attrs.float("offsetAngle", 0.0), 0.0),
                rotate_angle: finite(attrs.float("rotateAngle", 0.0), 0.0),
                max_targets: attrs.integer("maxCount", 0).clamp(0, 64),
                atk: finite(effect.float("atk", 0.0), 0.0).max(0.0),
                ignore_defence: attrs.authored_flag("subIgnoreDefence"),
            };
            let areas = timings.entry(delay).or_default();
            if !areas
                .iter()
                .any(|(_, known_reflect, known)| *known == area && *known_reflect == reflect)
            {
                areas.push((id, reflect, area));
            }
        }
    }
    Ok(timings
        .into_iter()
        .map(|(delay_ms, mut areas)| {
            // A reflection sharing its time with real hits is dropped; alone it stays as a
            // flagged impact so the following targeting indices do not shift.
            let super_armor_reflect = areas.iter().all(|(_, reflect, _)| *reflect);
            if !super_armor_reflect {
                areas.retain(|(_, reflect, _)| !reflect);
            }
            let strongest = areas
                .iter()
                .max_by(|a, b| {
                    hit_power(total_atk, a.2.atk).total_cmp(&hit_power(total_atk, b.2.atk))
                })
                .map_or(-1, |(id, _, _)| *id);
            SkillImpact {
                delay_ms,
                power: areas
                    .iter()
                    .map(|(_, _, area)| hit_power(total_atk, area.atk))
                    .fold(0.0, f64::max),
                areas: areas.into_iter().map(|(_, _, area)| area).collect(),
                damage_multiplier: 1.0,
                targeting_id: strongest,
                super_armor_reflect,
            }
        })
        .collect())
}
