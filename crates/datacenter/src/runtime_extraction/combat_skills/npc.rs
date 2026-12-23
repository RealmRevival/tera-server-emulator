// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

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
    )?;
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
    let (_, target_abnormalities) = skill_abnormalities(
        doc,
        skill,
        attrs,
        rate,
        &|id| tera_assets::npc_abnormality_landing(zone, template_id, skill_id, id),
        tera_assets::npc_skill_has_conditions(key),
    )?;
    Ok(Some(NpcAttackSkill {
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
        type_factors: type_factors(attrs),
        impacts,
        root_motion_distance: stages.root_motion(),
        stage_durations_ms: stages.durations_ms.clone(),
        stage_anim_seqs: stages.animations,
        ignore_defence: attrs.authored_flag("ignoreDefence"),
        breaks_immunity: attrs.authored_flag("breakInvincible"),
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
        own_side,
    }))
}
