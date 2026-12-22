// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Reads the first authored reaction motion ID (`basicMotionId` when `basicRate > 0`,
/// otherwise `miniMotionId` when `miniRate > 0`) from an NPC skill's targeting areas.
fn npc_reaction_motion_id(doc: &Document, skill: Element<'_>) -> io::Result<Option<u32>> {
    let Some(targetings) = first_child(doc, Some(skill), "TargetingList")? else {
        return Ok(None);
    };
    for targeting in doc.children(targetings)? {
        if doc.name(targeting)? != "Targeting" {
            continue;
        }
        let Some(areas) = first_child(doc, Some(targeting), "AreaList")? else {
            continue;
        };
        for area in doc.children(areas)? {
            if doc.name(area)? != "Area" {
                continue;
            }
            let Some(reaction) = first_child(doc, Some(area), "Reaction")? else {
                continue;
            };
            let attrs = fields(doc, Some(reaction))?;
            let basic_rate = finite(attrs.float_or_text("basicRate"), 0.0);
            let basic_motion = attrs.integer("basicMotionId", 0);
            if basic_rate > 0.0 && basic_motion > 0 {
                return Ok(Some(basic_motion as u32));
            }
            let mini_rate = finite(attrs.float_or_text("miniRate"), 0.0);
            let mini_motion = attrs.integer("miniMotionId", 0);
            if mini_rate > 0.0 && mini_motion > 0 {
                return Ok(Some(mini_motion as u32));
            }
        }
    }
    Ok(None)
}

pub(super) fn npc(
    doc: &Document,
    skill: Element<'_>,
    attrs: &Attributes,
    skill_id: u32,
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
    let duration = stages.durations_ms.iter().sum::<i32>().clamp(700, 10_000);
    let total_atk = total_atk(attrs);
    // NPC attacks run their own impact pipeline; a super-armor reflection is no hit there.
    let mut impacts = read_impacts(doc, skill, rate, total_atk)?.strikes;
    impacts.retain(|impact| !impact.super_armor_reflect && !impact.second_hit);
    let hit = impacts.first().map_or(0, |impact| impact.delay_ms);
    let hit_delay_ms = if hit > 0 {
        hit.clamp(250, 300.max(duration - 100))
    } else {
        (duration * 55 / 100).clamp(350, 400.max(duration - 150))
    };
    let authored_range = finite(attrs.float_or_text("attackRange"), 0.0);
    let area_range = impact_reach(&impacts);
    let range = match (authored_range > 0.0, area_range > 0.0) {
        (true, true) => authored_range.min(area_range),
        (true, false) => authored_range,
        (false, true) => area_range,
        (false, false) => 130.0,
    };
    let duration = impacts
        .last()
        .map_or(duration, |impact| duration.max(impact.delay_ms + 80));
    let reaction_skill_id = npc_reaction_motion_id(doc, skill)?;
    let (_, target_abns) = skill_abnormalities(doc, skill, attrs, rate)?;
    let mut target_abnormalities: Vec<u32> = Vec::new();
    for entry in target_abns {
        if !target_abnormalities.contains(&entry.abnormality_id) {
            target_abnormalities.push(entry.abnormality_id);
        }
    }
    Ok(Some(NpcAttackSkill {
        reaction_skill_id,
        skill_id,
        categories: attrs
            .text("category")
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect(),
        duration_ms: duration as u64,
        hit_delay_ms: hit_delay_ms as u64,
        attack_range: range.clamp(1.0, 10_000.0),
        damage_multiplier: 1.0,
        total_atk,
        impacts,
        root_motion_distance: stages.root_motion(),
        stage_durations_ms: stages.durations_ms.clone(),
        stage_anim_seqs: stages.animations,
        ignore_defence: attrs.authored_flag("ignoreDefence"),
        fallbacks: NpcAttackFallbacks {
            hit_delay: hit <= 0,
            range: authored_range <= 0.0 && area_range <= 0.0,
        },
        motion_only: attrs
            .text("totalAtk")
            .trim()
            .parse::<f32>()
            .is_ok_and(|attack| attack <= 0.0),
        target_abnormalities,
    }))
}
