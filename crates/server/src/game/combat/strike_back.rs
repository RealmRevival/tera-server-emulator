// SPDX-License-Identifier: AGPL-3.0-only
//! What a perfect block does to the attacker (`super_armor_reflect` targetings).

use super::*;
use crate::online::StrikeBack;

/// Farther than anybody may stand who is struck back: that was judged when the attack was
/// stopped.
const ANYWHERE: f32 = 1_000.0;

/// Queues the strikes with which the skill of a perfect block answers its attacker, if it has
/// any. They strike nobody else, whatever their areas say, and walls do not matter. The second
/// hits of the skill follow them like its other strikes (One-Inch Punch), around the attacker.
pub(crate) fn strike_back(catalog: &RuntimeCatalog, visit: &mut Visit, back: StrikeBack) {
    let skill = skill_template(back.blocking);
    let Some(skill) = catalog.combat.player_skill(visit.template_id(), skill) else {
        return;
    };
    let now = tokio::time::Instant::now();
    // Some passivities strengthen them.
    let share = visit.strike_back_share() as f32;
    for (place, impact) in skill.impacts.iter().enumerate() {
        if !impact.super_armor_reflect || impact.power <= 0.0 {
            continue;
        }
        let index = impact.targeting_index.map_or(place, |index| index as usize);
        let power = impact.power * f64::from(share);
        let mut spec = HitSpec::new(Some(skill), power, impact.damage_multiplier * share, 0)
            .with_targeting(index);
        spec.targeting_id = impact.targeting_id;
        spec.reaction = impact.areas.iter().find_map(|area| area.reaction);
        // Debuffs belong to the strikes of the skill itself.
        spec.targeting_ms = u32::MAX;
        spec.strikes_back = true;
        visit.combat.pending_hits.push(PendingHit {
            due_at: now,
            action_id: back.action_id,
            skill_id: back.blocking,
            reach: Reach {
                explicit_only: true,
                ..Reach::area(ANYWHERE, 360.0, 1)
            },
            spec,
            target: back.attacker,
            origin: None,
            heading: None,
            // It comes even if the block has ended meanwhile.
            launched_at: Some(now),
            projectile: None,
        });
    }
}
