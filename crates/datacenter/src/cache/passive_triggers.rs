// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities that put an abnormality on their holder or its target.

use tera_assets::effects::PassivityEffectType as Effect;

use super::*;

/// A passivity that brings an abnormality when something happens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PassiveTrigger {
    pub passivity: i32,
    /// What starts it: `156` and `157` a landed hit (on the target, on the holder), `201` a
    /// reaction of the holder, `207` the start of combat, `208` a reaction the holder causes,
    /// `209` a cast, `210` a block, `224` and `225` a critical hit (on the holder, on the target).
    pub event: Effect,
    pub abnormality: u32,
    pub chance: f32,
    pub condition: i32,
    pub condition_value: f32,
    /// The creatures on the other side it is limited to.
    pub other: Option<crate::PassiveTarget>,
    /// Judged once per target and skill use; only `156` and `157` heed it.
    pub once: bool,
}

impl PassiveTrigger {
    /// Whether it works against a creature of `size`, `None` for a player.
    pub fn meets(&self, size: Option<crate::NpcSize>) -> bool {
        self.other.is_none_or(|wanted| wanted.includes(size))
    }
}

impl RuntimeCatalog {
    /// The passivities that bring their holder an abnormality with a hit of a skill with
    /// `categories` (157, 184): always, or while it holds an abnormality (condition 37) or one
    /// of a kind (38).
    pub fn passive_on_hit_abnormalities(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<PassiveTrigger> {
        let events = [Effect::ApplyAbnormalityOnHit, Effect::OwnAbnormalityOnHit];
        let mut triggers = self.passive_triggers(passivities, categories, &events);
        triggers.retain(|trigger| matches!(trigger.condition, 25 | 37 | 38));
        triggers
    }

    /// The triggers among `passivities` that work for a skill with `categories` and answer one
    /// of `events`.
    pub fn passive_triggers(
        &self,
        passivities: &[i32],
        categories: &[i32],
        events: &[Effect],
    ) -> Vec<PassiveTrigger> {
        self.matching(passivities, categories)
            .filter_map(|effect| {
                let event =
                    Effect::from_id(effect.r#type).filter(|event| events.contains(event))?;
                // Method 1 strengthens the counterattack of a perfect block instead.
                if event == Effect::AbnormalityOnPerfectBlock && effect.method != 4 {
                    return None;
                }
                let abnormality = effect.value.round_ties_even();
                (abnormality > 0.0).then_some(PassiveTrigger {
                    passivity: effect.id,
                    event,
                    abnormality: abnormality as u32,
                    chance: effect.prob,
                    condition: effect.condition,
                    condition_value: effect.condition_value,
                    other: effect.mob_size,
                    once: effect.once,
                })
            })
            .collect()
    }
}
