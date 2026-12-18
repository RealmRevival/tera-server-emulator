// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

pub(super) fn to_wire_anim_seq(
    stages: &[Vec<SkillAnimSeq>],
    stage_index: usize,
) -> Vec<ActionStageAnimSeq> {
    let Some(seqs) = stages.get(stage_index) else {
        return Vec::new();
    };
    if !seqs.iter().any(|s| s.distance.abs() > 0.01) {
        return Vec::new();
    }
    seqs.iter()
        .map(|s| ActionStageAnimSeq {
            Duration: s.duration_ms,
            XyRate: s.xy_rate,
            ZRate: s.z_rate,
            Distance: s.distance,
        })
        .collect()
}

/// Length of one action stage. `MoveInvincible` is a collision window (Leaping Strike and
/// Rising Fury author 5,000 ms), not part of the action, so it never extends a stage.
pub(super) fn stage_delay_ms(stage_durations: &[i32], stage_index: usize) -> u64 {
    let raw = stage_durations.get(stage_index).copied().unwrap_or(700);
    raw.clamp(150, 10_000) as u64
}

pub(super) fn encode_action_skill_id(skill_id: u32) -> u64 {
    (1u64 << 28) | u64::from(skill_id & SKILL_TEMPLATE_MASK as u32)
}

pub(super) fn compute_hp_level(hp: i64, max_hp: i64) -> i32 {
    if max_hp <= 0 || hp <= 0 {
        return 0;
    }
    ((hp * 5 + max_hp - 1) / max_hp).clamp(1, 5) as i32
}

pub(super) fn is_valid_coord(xyz: [f32; 3]) -> bool {
    xyz.iter().all(|v| v.is_finite() && v.abs() <= 1_000_000.0)
        && !(xyz[0].abs() < 1.0 && xyz[1].abs() < 1.0)
}

pub(super) fn dist_sq(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz
}
