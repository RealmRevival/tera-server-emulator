// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities that answer a landed hit with an abnormality, on the attacker or on what it
//! struck.

use super::*;
use crate::{
    damage::Roll,
    game::passive_triggers::{Landed, answers_hit},
    npcs::{SkillAbnormality, WorldSpace},
    stat_sheet::StatSheet,
};
use tera_assets::effects::PassivityEffectType as Effect;
use tera_datacenter::PassiveTrigger;

/// An NPC that passivities put abnormalities on, and the attacker's side of it.
pub(super) struct Prey<'a> {
    pub(super) npcs: &'a WorldNpcs,
    pub(super) space: WorldSpace,
    pub(super) id: u64,
    pub(super) strength: [f64; 4],
    pub(super) caster_stats: &'a StatSheet,
}

impl Prey<'_> {
    /// Puts abnormality `id` of a passivity on the NPC. It lands by the ordinary rate and runs
    /// its own time; what changes the abnormalities of the skill does not count.
    pub(super) fn afflict(
        &self,
        visit: &Visit,
        id: u32,
        roll: &mut impl Roll,
        frames: &mut Vec<Vec<u8>>,
    ) -> bool {
        let landed = self.npcs.lock().apply_skill_abnormality(
            self.space,
            self.id,
            &SkillAbnormality {
                id,
                landing: Some((Default::default(), 1.0)),
                strength: self.strength,
                shift: Default::default(),
                source: visit.game_id(),
                caster_stats: Some(self.caster_stats),
                duration_scale: 1.0,
                strength_scale: 1.0,
            },
            roll,
        );
        let began = !landed.frames.is_empty();
        for frame in landed.frames {
            visit.broadcast_npc_viewers(self.id, &frame);
            frames.push(frame);
        }
        frames.extend(landed.notice);
        began
    }

    /// Lets `triggers` answer `hit`; returns the abnormalities the NPC got.
    pub(super) fn answer(
        &self,
        visit: &mut Visit,
        triggers: &[PassiveTrigger],
        hit: &Landed,
        roll: &mut impl Roll,
        frames: &mut Vec<Vec<u8>>,
    ) -> io::Result<Vec<u32>> {
        let mut began = Vec::new();
        for trigger in triggers.iter().filter(|trigger| answers_hit(trigger, hit)) {
            if trigger.event != Effect::TargetAbnormalityOnCrit {
                frames.extend(visit.fire_triggers([*trigger], roll)?);
            } else if visit.combat.trigger_fires(trigger, roll)
                && self.afflict(visit, trigger.abnormality, roll, frames)
            {
                began.push(trigger.abnormality);
            }
        }
        Ok(began)
    }
}
