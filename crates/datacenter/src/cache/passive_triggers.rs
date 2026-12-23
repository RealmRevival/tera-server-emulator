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
    pub condition_value: f64,
    /// The creatures on the other side it is limited to.
    pub other: Option<crate::PassiveTarget>,
    /// The categories a skill has to have for it, all of them.
    pub skill: [Option<i32>; 2],
    /// Judged once per target and skill use; only `156` and `157` heed it.
    pub once: bool,
}

impl PassiveTrigger {
    /// Whether a skill with `categories` is one it works with.
    pub fn for_skill(&self, categories: &[i32]) -> bool {
        let mut named = self.skill.iter().flatten();
        named.all(|category| *category == 9999 || categories.contains(category))
    }

    /// The own hits it answers.
    pub fn when(&self) -> HitCondition {
        HitCondition {
            condition: self.condition,
            value: self.condition_value,
            target: self.other,
            kill: self.event == Effect::AbnormalityOnKill,
        }
    }

    /// Whether it works against a creature of `size`, `None` for a player.
    pub fn meets(&self, size: Option<crate::NpcSize>) -> bool {
        self.other.is_none_or(|wanted| wanted.includes(size))
    }
}

impl RuntimeCatalog {
    /// The passivities that bring their holder an abnormality with a hit of a skill with
    /// `categories` (157, 184), or with one that kills (262).
    pub fn passive_on_hit_abnormalities(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<PassiveTrigger> {
        let events = [
            Effect::ApplyAbnormalityOnHit,
            Effect::OwnAbnormalityOnHit,
            Effect::AbnormalityOnKill,
        ];
        let mut triggers = self.passive_triggers(passivities, categories, &events);
        triggers.retain(|trigger| (21..=38).contains(&trigger.condition));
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
        self.triggers(self.matching(passivities, categories), events)
    }

    /// What a hit on the holder of `passivities` may start: unlike for own skills, a category
    /// is that of the attacker's skill.
    pub fn passive_answers(&self, passivities: &[i32], events: &[Effect]) -> Vec<PassiveTrigger> {
        let held = passivities.iter().filter_map(|id| self.passivities.get(id));
        self.triggers(held, events)
    }

    /// Every abnormality that `passivities` may put on their holder, whatever it takes.
    pub fn passive_own_abnormalities(&self, passivities: &[i32]) -> Vec<u32> {
        let events = [
            Effect::AbnormalityForParty,
            Effect::AbnormalityWhenHit,
            Effect::ApplyAbnormalityOnHit,
            Effect::OwnAbnormalityOnHit,
            Effect::AbnormalityOnReaction,
            Effect::AbnormalityOnRevival,
            Effect::AbnormalityOnCombat,
            Effect::AbnormalityOnReactionCaused,
            Effect::SkillAbnormalityTrigger,
            Effect::BlockTrigger,
            Effect::AbnormalityOnCrit,
            Effect::AbnormalityOnPerfectBlock,
            Effect::AbnormalityOnSkill,
            Effect::AbnormalityWhileCharging,
            Effect::AbnormalityOnKill,
        ];
        let brought = self.passive_answers(passivities, &events);
        brought.iter().map(|it| it.abnormality).collect()
    }

    /// The abnormalities a cast of a skill with `categories` brings (209, 236): on its caster,
    /// each under its condition.
    pub fn passive_skill_abnormality_triggers(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<PassiveTrigger> {
        let events = [Effect::SkillAbnormalityTrigger, Effect::AbnormalityOnSkill];
        self.of_skills(passivities, categories, &events)
    }

    /// Those it brings on the party nearby (80).
    pub fn passive_party_abnormalities(
        &self,
        passivities: &[i32],
        categories: &[i32],
    ) -> Vec<PassiveTrigger> {
        self.of_skills(passivities, categories, &[Effect::AbnormalityForParty])
    }

    /// Triggers that name the skills they work with.
    fn of_skills(
        &self,
        passivities: &[i32],
        categories: &[i32],
        events: &[Effect],
    ) -> Vec<PassiveTrigger> {
        let mut triggers = self.passive_triggers(passivities, categories, events);
        triggers.retain(|trigger| trigger.skill[0].is_some());
        triggers
    }

    fn triggers<'a>(
        &self,
        passivities: impl Iterator<Item = &'a Passivity>,
        events: &[Effect],
    ) -> Vec<PassiveTrigger> {
        passivities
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
                    skill: [effect.skill_category, effect.also_category],
                    once: effect.once,
                })
            })
            .collect()
    }
}
