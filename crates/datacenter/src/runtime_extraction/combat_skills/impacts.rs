// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// What the targetings of a skill reach.
#[derive(Default)]
pub(super) struct Impacts {
    /// Strikes against enemies, in time order; `second_hit` follow-ups come last.
    pub(super) strikes: Vec<SkillImpact>,
    /// Every authored area as `(radius, angle, offset)`, those for allies too.
    pub(super) areas: Vec<(f32, f32, f32)>,
    /// Areas of NPC skills that change the HP of the caster's own side.
    pub(super) own_side: Vec<crate::combat::OwnSideChange>,
}

pub(super) fn read_impacts(
    doc: &Document,
    skill: Element<'_>,
    rate: f32,
    total_atk: f64,
    motions: &dyn Fn((u32, u32)) -> Option<tera_assets::AreaReactions>,
    npc: Option<(u16, u32, u32)>,
    keep_places: bool,
) -> io::Result<Impacts> {
    let mut result = Impacts::default();
    let keep_places = keep_places
        || npc.is_some_and(|skill| {
            tera_assets::npc_skill_has_conditions(skill) || tera_assets::npc_skill_removes(skill)
        });
    // Walls shelter from a projectile, unless its rule says otherwise.
    let sheltered = npc
        .filter(|_| fields(doc, Some(skill)).is_ok_and(|attrs| is_projectile(&attrs)))
        .is_some_and(|npc| !tera_assets::npc_projectile_rule(npc).sees_through);
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(result);
    };
    let kind = fields(doc, Some(skill))?;
    let npc_shot = npc.is_some() && is_npc_shot(&kind);
    let kind = kind.text("type");
    let shot = npc.is_none() && is_shot(kind);
    // What a projectile strikes by meeting it has an area without a size.
    let collides = npc.is_none() && kind == "userslug";
    // Areas are grouped by time and repetition; each keeps its place in the list, its
    // `Targeting@id` and whether it is a super-armor reflection.
    let mut timings = BTreeMap::<(i32, i32, i32), Vec<(u32, i32, bool, SkillArea)>>::new();
    let mut follow_ups = BTreeMap::<(i32, i32), (u32, Vec<SkillArea>)>::new();
    let mut listed = 0;
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let index = listed;
        listed += 1;
        if npc.is_some() && only_launches(doc, targeting)? {
            continue;
        }
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        let timing = fields(doc, Some(targeting))?;
        let time = timing.integer("time", 0);
        let delay = round_ms(time as f32 / rate).clamp(0, 30_000);
        let (interval, until) = repetition(&timing, rate);
        let reflect = timing.text("type") == "super_armor_reflect";
        let follow_up = timing.text("type") == "second_hit";
        let id = match timing.integer("id", 0) {
            id if id > 0 => id,
            _ => -1,
        };
        let mut place = 0;
        for area in doc.children(areas)? {
            if doc.name(area)? != "Area" {
                continue;
            }
            let here = (index, place);
            place += 1;
            // Only the first area of the first targeting tells what the shot of an NPC does.
            if npc_shot && here != (0, 0) {
                continue;
            }
            let attrs = fields(doc, Some(area))?;
            let radius = attrs.float("maxRadius", 0.0);
            if !valid_radius(radius) && !(collides && radius == 0.0) {
                continue;
            }
            let angle = finite(attrs.float("rangeAngle", 360.0), 360.0).abs();
            let offset = area_offset(&attrs);
            result.areas.push((radius, angle.min(360.0), offset));
            // Areas for the caster, allies and parties heal and buff; they strike nobody.
            let kind = attrs.text("type");
            let strikes = kind.is_empty() || strikes_enemies(kind);
            let own_side = crate::combat::OwnSide::parse(kind).filter(|_| !strikes);
            if !strikes && (own_side.is_none() || npc.is_none()) {
                continue;
            }
            let effects = first_child(doc, Some(area), "Effect")?;
            // The sign only tells which way a sweep turns. A zero angle is no area to stand in:
            // its radius is how far a shot flies, or how far off the target may be that a cast
            // names or a lock-on collected. Without power it only picks a target.
            let aimed = angle == 0.0;
            if aimed
                && !npc_shot
                && (npc.is_some()
                    || !(shot
                        || collides
                        || timing.text("method") == "useCollected"
                        || fields(doc, effects)?.float("atk", 0.0) > 0.0))
            {
                continue;
            }
            let rule = npc.map_or_else(Default::default, |skill| {
                tera_assets::npc_hp_rule(skill, here)
            });
            let hp_change = match npc {
                Some(_) => hp_change(doc, effects, index, rule)?,
                None => None,
            };
            let (interval, until) = if rule.once { (0, 0) } else { (interval, until) };
            let effect = fields(doc, effects)?;
            let reactions = first_child(doc, Some(area), "Reaction")?;
            let pushes = fields(doc, reactions)?;
            let rate = |name| finite(pushes.float_or_text(name), 0.0).max(0.0);
            let rates = (
                rate("basicRate"),
                rate("miniRate"),
                pushes.authored_flag("ignoreSkill"),
            );
            let motions = motions(here);
            let way = motions.and_then(|motions| motions.push);
            let mut reaction =
                motions.and_then(|motions| crate::combat::AreaReaction::authored(rates, motions));
            if let Some(reaction) = &mut reaction {
                reaction.push = push(doc, reactions, way, &attrs)?;
            }
            let wide = npc.map_or_else(Default::default, |skill| {
                tera_assets::npc_wide_area(skill, here)
            });
            let area = SkillArea {
                atk: finite(effect.float("atk", 0.0), 0.0).max(0.0),
                players_only: kind == "pvp",
                exact: attrs.authored_flag("ignoreAdjustment"),
                ignore_defence: attrs.authored_flag("subIgnoreDefence"),
                needs_sight: wide.needs_sight || (sheltered && radius <= WIDE),
                on_ground: wide.on_ground,
                place: keep_places.then_some(here),
                hp_change,
                reaction,
                ..shape(&attrs, radius)
            };
            // An arrow goes through `pierceDepth` targets.
            let area = SkillArea {
                max_targets: if aimed {
                    let pierced = attrs.integer("pierceDepth", 1).max(1);
                    area.max_targets.saturating_mul(pierced).min(MOST_TARGETS)
                } else {
                    area.max_targets
                },
                ..area
            };
            if let Some(side) = own_side {
                if hp_change.is_some() {
                    result.own_side.push(crate::combat::OwnSideChange {
                        delay_ms: delay,
                        interval_ms: interval,
                        until_ms: until,
                        side,
                        area,
                    });
                }
                continue;
            }
            // An area for everybody also strikes the caster's own side. Here it matters where
            // a condition names the NPCs it is meant for.
            let names_npcs = npc
                .and_then(|skill| tera_assets::npc_target_condition(skill, here))
                .is_some_and(|condition| !condition.targets.is_empty());
            if let Some(side) = crate::combat::OwnSide::among_all(kind)
                && names_npcs
                && hp_change.is_some()
            {
                result.own_side.push(crate::combat::OwnSideChange {
                    delay_ms: delay,
                    interval_ms: interval,
                    until_ms: until,
                    side,
                    area,
                });
            }
            if follow_up {
                follow_ups
                    .entry((id, delay))
                    .or_insert_with(|| (index, Vec::new()))
                    .1
                    .push(area);
                continue;
            }
            let areas = timings.entry((delay, interval, until)).or_default();
            if !areas
                .iter()
                .any(|(_, _, known_reflect, known)| *known == area && *known_reflect == reflect)
            {
                areas.push((index, id, reflect, area));
            }
        }
    }
    let power = |areas: &[SkillArea]| {
        areas
            .iter()
            .map(|area| hit_power(total_atk, area.atk))
            .fold(0.0, f64::max)
    };
    result.strikes = timings
        .into_iter()
        .map(|((delay_ms, interval_ms, until_ms), mut areas)| {
            // A reflection sharing its time with real hits is dropped; alone it stays as a
            // flagged impact.
            let super_armor_reflect = areas.iter().all(|(_, _, reflect, _)| *reflect);
            if !super_armor_reflect {
                areas.retain(|(_, _, reflect, _)| !reflect);
            }
            // The first of the strongest areas names the hit.
            let (targeting_index, targeting_id) = areas
                .iter()
                .rev()
                .max_by(|a, b| {
                    hit_power(total_atk, a.3.atk).total_cmp(&hit_power(total_atk, b.3.atk))
                })
                .map_or((None, -1), |&(index, id, _, _)| (Some(index), id));
            let areas: Vec<_> = areas.into_iter().map(|(_, _, _, area)| area).collect();
            SkillImpact {
                delay_ms,
                power: power(&areas),
                areas: areas.into(),
                damage_multiplier: 1.0,
                targeting_id,
                super_armor_reflect,
                targeting_index,
                second_hit: false,
                interval_ms,
                until_ms,
            }
        })
        .collect();
    result.strikes.extend(follow_ups.into_iter().map(
        |((targeting_id, delay_ms), (index, areas))| SkillImpact {
            delay_ms,
            damage_multiplier: 1.0,
            power: power(&areas),
            areas: areas.into(),
            targeting_id,
            super_armor_reflect: false,
            targeting_index: Some(index),
            second_hit: true,
            interval_ms: 0,
            until_ms: 0,
        },
    ));
    Ok(result)
}

/// Whether a skill of type `kind` is a shot: it strikes whom the crosshair of the client found.
pub(super) fn is_shot(kind: &str) -> bool {
    matches!(kind, "instance" | "combo_instance")
}

/// Whether an NPC's `targeting` launches projectiles: its own areas strike nobody then.
pub(super) fn only_launches(doc: &Document, targeting: Element<'_>) -> io::Result<bool> {
    Ok(
        match first_child(doc, Some(targeting), "ProjectileSkillList")? {
            Some(list) => doc.children(list)?.next().is_some(),
            None => false,
        },
    )
}

/// Where an area of `radius` lies, and how many it reaches.
pub(super) fn shape(attrs: &Attributes, radius: f32) -> SkillArea {
    SkillArea {
        radius,
        min_radius: finite(attrs.float("minRadius", 0.0), 0.0).clamp(0.0, radius),
        angle: finite(attrs.float("rangeAngle", 360.0), 360.0)
            .abs()
            .min(360.0),
        offset: area_offset(attrs),
        offset_angle: finite(attrs.float("offsetAngle", 0.0), 0.0),
        rotate_angle: finite(attrs.float("rotateAngle", 0.0), 0.0),
        max_targets: attrs.integer("maxCount", 0).clamp(0, MOST_TARGETS),
        height: (attrs.value("minHeight").is_some() || attrs.value("maxHeight").is_some()).then(
            || {
                (
                    finite(attrs.float("minHeight", 0.0), 0.0),
                    finite(attrs.float("maxHeight", 0.0), 0.0),
                )
            },
        ),
        ..Default::default()
    }
}

/// Target kinds (`Area@type`) that include the caster's enemies: those of friends, parties and
/// the caster itself strike nobody. The client data varies the case of some names.
pub(super) fn strikes_enemies(kind: &str) -> bool {
    [
        "enemy",
        "enemyOrPvp",
        "pvp",
        "all",
        "exceptAll",
        "allExceptMe",
        "allPcExceptMe",
        "allPcIgnoreSpirit",
        "ignoreSpirit",
    ]
    .iter()
    .any(|known| known.eq_ignore_ascii_case(kind))
}

/// The targetings of a skill. A `userslug` projectile keeps its own under `Projectile`.
pub(super) fn targeting_list<'a>(
    doc: &'a Document,
    skill: Element<'a>,
) -> io::Result<Option<Element<'a>>> {
    let list = first_child(doc, Some(skill), "TargetingList")?;
    if fields(doc, Some(skill))?.text("type") != "userslug" {
        return Ok(list);
    }
    let projectile = first_child(doc, Some(skill), "Projectile")?;
    Ok(first_child(doc, projectile, "TargetingList")?.or(list))
}

/// `Targeting@interval` and `until` at the skill's rate; zeros for a single strike. A
/// projectile may repeat without an end of its own (`until="0"`).
pub(super) fn repetition(timing: &Attributes, rate: f32) -> (i32, i32) {
    let interval = round_ms(timing.integer("interval", 0) as f32 / rate).clamp(0, 30_000);
    if interval == 0 {
        return (0, 0);
    }
    let until = round_ms(timing.integer("until", 0).max(0) as f32 / rate).clamp(0, 60_000);
    (interval, until)
}

/// The client's speeds of a push (`DynamicReaction`) with its curated `way`.
fn push(
    doc: &Document,
    reaction: Option<Element<'_>>,
    way: Option<tera_assets::AreaPush>,
    area: &Attributes,
) -> io::Result<Option<crate::combat::Push>> {
    let Some((way, node)) = way.zip(first_child(doc, reaction, "DynamicReaction")?) else {
        return Ok(None);
    };
    let speeds = fields(doc, Some(node))?;
    let number = |name, fallback| finite(speeds.float_or_text(name), fallback);
    Ok(Some(crate::combat::Push {
        pull: way.pull,
        relative: way.relative,
        value: way.value,
        facing: way.facing,
        angle: way.angle,
        ahead: area_offset(area).max(0.0),
        ahead_angle: finite(area.float("rotateAngle", 0.0), 0.0),
        cuts: way.cuts,
        speed: number("reactionSpeed", 0.0).clamp(0.0, 10_000.0),
        end_speed: number("reactionEndSpeed", 0.0).clamp(0.0, 10_000.0),
        acceleration: number("reactionAccel", 0.0).clamp(-10_000.0, 10_000.0),
    }))
}
