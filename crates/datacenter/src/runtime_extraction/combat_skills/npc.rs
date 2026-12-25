// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::AreasAt;

pub(super) fn npc(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    (zone, template_id, skill_id): (u16, u32, u32),
    animations: &AnimationDistances,
) -> io::Result<Option<NpcAttackSkill>> {
    if !is_npc_attack(attrs) {
        return Ok(None);
    }
    let action = first_child(doc, Some(skill), "Action")?;
    let rate = time_rate(attrs, 0.1);
    let stages = read_stages(doc, action, rate, Some(animations))?;
    if stages.durations_ms.is_empty() {
        return Ok(None);
    }
    attack(doc, skill, attrs, (zone, template_id, skill_id), stages).map(Some)
}

/// A skill of type `projectile`, unless nothing tells how it behaves.
pub(super) fn npc_projectile(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    key: (u16, u32, u32),
) -> io::Result<Option<NpcProjectile>> {
    let rule = tera_assets::npc_projectile_rule(key);
    if !is_projectile(attrs) || rule.unknown {
        return Ok(None);
    }
    let own = fields(doc, first_child(doc, Some(skill), "Projectile")?)?;
    Ok(Some(NpcProjectile {
        skill: attack(doc, skill, attrs, key, Stages::default())?,
        life_ms: own.integer("lifeTime", 0).max(0),
        rate: time_rate(attrs, 0.1),
        vanishes: rule.vanishes,
    }))
}

/// The projectiles an NPC skill launches, in list order.
fn launches(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    (zone, template_id, skill_id): (u16, u32, u32),
    rate: f32,
) -> io::Result<Vec<NpcLaunch>> {
    let mut found = Vec::new();
    let Some(targetings) = targeting_list(doc, skill)? else {
        return Ok(found);
    };
    let key = (zone, template_id, skill_id);
    let everyone_within = if tera_assets::npc_skill_aims_at_everyone(key) {
        let farthest = finite(attrs.float_or_text("attackRangeMax"), 0.0);
        if farthest > 0.0 {
            farthest
        } else {
            finite(attrs.float_or_text("attackRange"), 0.0).max(0.0)
        }
    } else {
        0.0
    };
    let mut listed = 0;
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let place = (listed, 0);
        listed += 1;
        let timing = fields(doc, Some(targeting))?;
        // What follows a hit is no launch of the skill itself.
        if timing.text("type") == "second_hit" {
            continue;
        }
        let Some(list) = first_child(doc, Some(targeting), "ProjectileSkillList")? else {
            continue;
        };
        let (interval_ms, until_ms) = repetition(&timing, rate);
        for node in doc.children(list)? {
            let node = fields(doc, Some(node))?;
            let number = |name, most: f32| finite(node.float_or_text(name), 0.0).clamp(-most, most);
            let id = node.number("id");
            let rule = tera_assets::npc_projectile_rule((zone, template_id, id));
            let speed = if rule.stays {
                0.0
            } else {
                number("flyingSpeed", 100_000.0).max(0.0)
            };
            found.push(NpcLaunch {
                skill_id: id,
                delay_ms: round_ms(timing.integer("time", 0) as f32 / rate).clamp(0, 30_000),
                interval_ms,
                until_ms,
                distance: number("detachDistance", WORLD_SPAN),
                angle: number("detachAngle", 360.0),
                height: number("detachHeight", WORLD_SPAN),
                speed,
                range: if speed > 0.0 {
                    number("flyingDistance", WORLD_SPAN).max(0.0)
                } else {
                    0.0
                },
                turn: number("shootAngle", 360.0),
                homing: rule.homing,
                through_walls: node.authored_flag("ignoreGeo"),
                everyone_within,
                place: (everyone_within > 0.0
                    && tera_assets::npc_target_condition(key, place).is_some())
                .then_some(place),
            });
        }
    }
    Ok(found)
}

fn attack(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    (zone, template_id, skill_id): (u16, u32, u32),
    stages: Stages,
) -> io::Result<NpcAttackSkill> {
    let rate = time_rate(attrs, 0.1);
    let duration = stages.durations_ms.iter().sum::<i32>().clamp(700, 10_000);
    let total_atk = total_atk(attrs);
    // NPC attacks run their own impact pipeline; a super-armor reflection is no hit there.
    let key = (zone, template_id, skill_id);
    let Impacts {
        strikes: mut impacts,
        own_side,
        ..
    } = read_impacts(
        doc,
        skill,
        rate,
        total_atk,
        &|place| {
            Some(tera_assets::npc_area_reactions(
                zone,
                template_id,
                skill_id,
                place,
            ))
        },
        Some(key),
        false,
    )?;
    impacts.retain(|impact| !impact.super_armor_reflect && !impact.second_hit);
    let bullet = fields(doc, first_child(doc, Some(skill), "Bullet")?)?;
    let arrow_ms = is_npc_shot(attrs).then(|| {
        let leaves = finite(bullet.float("detachTime", 0.0), 0.0) / rate;
        round_ms(leaves).clamp(0, 30_000) as u32
    });
    // What the few shots do that name projectiles as well is not known.
    let launches = match arrow_ms {
        Some(_) => Vec::new(),
        None => launches(doc, skill, attrs, key, rate)?,
    };
    let first = impacts.iter().map(|impact| impact.delay_ms);
    let hit = first
        .chain(launches.iter().map(|launch| launch.delay_ms))
        .min()
        .unwrap_or(0);
    let hit_delay_ms = if hit > 0 {
        hit.clamp(250, 300.max(duration - 100))
    } else {
        (duration * 55 / 100).clamp(350, 400.max(duration - 150))
    };
    let authored_range = finite(attrs.float_or_text("attackRange"), 0.0);
    let area_range = impact_reach(&impacts);
    let range = if authored_range > 0.0 {
        authored_range
    } else if area_range > 0.0 {
        area_range
    } else {
        130.0
    };
    // Without one, or with an empty text, it is the reach itself. Some say 0.
    let farthest = attrs.text("attackRangeMax").trim().parse().ok();
    let farthest = farthest.unwrap_or_else(|| attrs.float("attackRangeMax", f32::NAN));
    let farthest = (farthest.is_finite() && farthest != authored_range).then_some(farthest);
    let targetings = fields(doc, targeting_list(doc, skill)?)?;
    let areas_at = match targetings.text("adjustTargetingPos") {
        "toTarget" => AreasAt::Target,
        "toTargetWithGeo" => AreasAt::TowardTarget,
        _ => AreasAt::Caster,
    };
    let duration = impacts
        .last()
        .map_or(duration, |impact| duration.max(impact.delay_ms + 80));
    let gifts = gifts::npc_gifts(doc, skill, rate, key)?;
    let duration = gifts
        .iter()
        .fold(duration, |last, gift| last.max(gift.delay_ms as i32 + 80));
    let (_, target_abnormalities) = skill_abnormalities(
        doc,
        skill,
        attrs,
        rate,
        &|id| tera_assets::npc_abnormality_landing(zone, template_id, skill_id, id),
        Some(key),
        false,
    )?;
    Ok(NpcAttackSkill {
        skill_id,
        categories: attrs
            .text("category")
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect(),
        duration_ms: duration as u64,
        hit_delay_ms: hit_delay_ms as u64,
        attack_range: range.clamp(1.0, 10_000.0),
        attack_range_min: tera_assets::npc_nearest_reach(zone, template_id, skill_id),
        attack_range_max: farthest,
        areas_at,
        damage_multiplier: 1.0,
        total_atk,
        type_factors: type_factors(attrs),
        impacts: impacts.into(),
        root_motion_distance: stages.root_motion(),
        stage_durations_ms: stages.durations_ms.clone().into(),
        stage_anim_seqs: stages.animations.into_iter().map(Into::into).collect(),
        ignore_defence: attrs.authored_flag("ignoreDefence"),
        breaks_immunity: attrs.authored_flag("breakInvincible"),
        fallbacks: NpcAttackFallbacks {
            hit_delay: hit <= 0,
            range: authored_range <= 0.0 && area_range <= 0.0,
        },
        motion_only: attrs.text("type") == "chaseEffect"
            || attrs
                .text("totalAtk")
                .trim()
                .parse::<f32>()
                .is_ok_and(|attack| attack <= 0.0),
        target_abnormalities,
        own_side,
        launches,
        projectiles: Vec::new(),
        gifts,
        arrow_ms,
    })
}
