// SPDX-License-Identifier: AGPL-3.0-only
//! When passivities bring an abnormality (`Passive@condition` of the types 201, 208, 224 and
//! 225).
//!
//! | Type | Happens when | Condition 1 |
//! |---|---|---|
//! | 201 | a hit staggers the holder or throws it down | the reaction (1 stagger, 2 knockdown) |
//! | 208 | a hit of the holder does so to its target | the reaction |
//! | 224 | a hit of the holder is critical | the side (1 not from behind, 2 from behind) |
//! | 225 | the same, for an abnormality on the target | the reaction the target is in |
//!
//! 106 answers a hit on the holder, with the conditions of [`crate::passive_conditions`], and 8
//! and 16 for a block; 252 answers a perfect block.
//!
//! Condition 9 of type 201 asks for the attacker: 4 enraged, 5 not, 9 enraged and the holder is
//! down. Nothing works on a target the hit kills. What a trigger brings strikes nobody, so no
//! trigger starts another one.

use tera_assets::effects::PassivityEffectType as Effect;
use tera_datacenter::{NpcSize, PassiveTrigger, RuntimeCatalog};

use crate::{
    damage::Direction,
    game::reactions::{Causer, ReactionKind},
    online::{Player, WorkEvent},
    passive_conditions::{Defence, Held, struck_holds},
};

/// The types that answer an own hit.
pub const AFTER_HIT: [Effect; 3] = [
    Effect::AbnormalityOnReactionCaused,
    Effect::AbnormalityOnCrit,
    Effect::TargetAbnormalityOnCrit,
];

/// An own hit that landed and left its target alive.
#[derive(Clone, Copy, Debug)]
pub struct Landed {
    pub critical: bool,
    /// Side of the target the attacker stands on.
    pub direction: Direction,
    /// The hit staggered the target or threw it down.
    pub reacted: bool,
    /// What the target is in now.
    pub reaction: Option<ReactionKind>,
    /// `None` for a player.
    pub target: Option<NpcSize>,
}

/// Condition 1 with a reaction, or no condition.
fn reaction_holds(trigger: &PassiveTrigger, reaction: Option<ReactionKind>) -> bool {
    match trigger.condition {
        0 => true,
        1 => reaction.is_some_and(|kind| kind as i32 == trigger.condition_value as i32),
        _ => false,
    }
}

/// Whether `trigger` answers this hit.
pub fn answers_hit(trigger: &PassiveTrigger, hit: &Landed) -> bool {
    trigger.meets(hit.target)
        && match trigger.event {
            Effect::AbnormalityOnReactionCaused => {
                hit.reacted && reaction_holds(trigger, hit.reaction)
            }
            Effect::TargetAbnormalityOnCrit => {
                hit.critical && reaction_holds(trigger, hit.reaction)
            }
            Effect::AbnormalityOnCrit => {
                let behind = hit.direction == Direction::Back;
                hit.critical
                    && match (trigger.condition, trigger.condition_value as i32) {
                        (0, _) => true,
                        (1, 1) => !behind,
                        (1, 2) => behind,
                        _ => false,
                    }
            }
            _ => false,
        }
}

/// The types that answer a hit on their holder.
pub const WHEN_HIT: [Effect; 3] = [
    Effect::AbnormalityWhenHit,
    Effect::CooldownCutWhenHit,
    Effect::AbnormalityOnPerfectBlock,
];

/// A hit on the holder of a trigger.
#[derive(Clone, Copy, Debug)]
pub struct Struck<'a> {
    /// Categories of the skill that struck it, if a player's.
    pub categories: &'a [i32],
    pub defence: Defence,
    /// It did damage, though a shield may have taken it.
    pub hurt: bool,
    /// Whether a block that stopped it was perfect.
    pub block: Option<bool>,
    /// Who struck, unless a perfect block cannot strike back at it.
    pub attacker: Option<u64>,
    /// The monster that struck.
    pub npc: Option<tera_datacenter::QuestNpc>,
}

/// Whether `trigger` answers a hit on its holder.
pub fn answers_blow(trigger: &PassiveTrigger, blow: &Struck, held: &Held) -> bool {
    let any = trigger.condition_value == 0.0;
    let holds = |condition| {
        held.meets(condition, trigger.condition_value)
            .unwrap_or_else(|| struck_holds(condition, trigger.condition_value, &blow.defence))
    };
    trigger.meets(blow.defence.attacker_size)
        && trigger.for_skill(blow.categories)
        && match (trigger.event, trigger.condition) {
            (Effect::AbnormalityOnPerfectBlock, 0) => blow.block == Some(true),
            (Effect::AbnormalityWhenHit, 0) => true,
            (Effect::AbnormalityWhenHit, 8) => blow.block == Some(true),
            (Effect::AbnormalityWhenHit, 15) => any || blow.hurt,
            (Effect::AbnormalityWhenHit, 16) => blow.block.is_some_and(|perfect| any || perfect),
            (Effect::AbnormalityWhenHit, condition) => holds(condition),
            (Effect::CooldownCutWhenHit, condition) => blow.hurt && holds(condition),
            _ => false,
        }
}

/// What a hit on the living `player` starts, for its session.
pub fn answers_of(
    catalog: Option<&RuntimeCatalog>,
    player: &Player,
    blow: &Struck,
) -> Option<WorkEvent> {
    let answers = &player.incoming_stats.answers;
    let own = player.held_abnormalities();
    let held = Held {
        catalog,
        target: &own,
        attacker: &[],
    };
    let triggers: Vec<_> = answers
        .iter()
        .filter(|trigger| answers_blow(trigger, blow, &held))
        .copied()
        .collect();
    // Each blocked hit counts, also several of one attack.
    let stance = player.block.filter(|_| blow.block == Some(true));
    let perfect = stance
        .map(|stance| stance.perfect_gift)
        .filter(|&id| id != 0);
    let blocking = player.action.as_ref().map(|action| action.skill_id);
    let strike_back =
        stance
            .zip(blocking)
            .zip(blow.attacker)
            .map(|((stance, blocking), attacker)| crate::online::StrikeBack {
                blocking,
                action_id: stance.action_id,
                attacker,
            });
    let gifts = match (blow.block, catalog) {
        (Some(_), Some(catalog)) => gifts_for_block(catalog, &own, blow.categories),
        _ => Vec::new(),
    };
    let answered =
        !triggers.is_empty() || perfect.is_some() || strike_back.is_some() || !gifts.is_empty();
    answered.then_some(WorkEvent::Answers {
        triggers,
        perfect,
        strike_back,
        from: blow.npc,
        gifts,
    })
}

/// The abnormalities among `held` that have waited for a blocked hit of a skill with
/// `categories`, each with what it gives (effect 182).
fn gifts_for_block(catalog: &RuntimeCatalog, held: &[u32], categories: &[i32]) -> Vec<(u32, u32)> {
    let effect = tera_assets::effects::AbnormalityEffectType::OnBlock.id() as u32;
    let mut gifts = Vec::new();
    for &id in held {
        let asked = catalog.abnormality_categories(id);
        if !asked.is_empty() && !asked.iter().any(|it| categories.contains(it)) {
            continue;
        }
        let values = catalog.abnormality_tooltip_values(id).iter();
        let given = values.filter(|value| value.effect_type == effect);
        gifts.extend(given.map(|value| (id, value.value as u32)));
    }
    gifts
}

/// Whether `trigger` answers the reaction its holder has fallen into.
pub fn answers_reaction(trigger: &PassiveTrigger, reaction: ReactionKind, by: Causer) -> bool {
    trigger.event == Effect::AbnormalityOnReaction
        && trigger.meets(by.size)
        && match (trigger.condition, trigger.condition_value as i32) {
            (9, 4) => by.enraged,
            (9, 5) => !by.enraged,
            (9, 9) => by.enraged && reaction == ReactionKind::Knockdown,
            _ => reaction_holds(trigger, Some(reaction)),
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_datacenter::PassiveTarget;

    fn trigger(event: Effect, condition: i32, condition_value: f64) -> PassiveTrigger {
        PassiveTrigger {
            passivity: 1,
            event,
            abnormality: 10_300,
            chance: 1.0,
            condition,
            condition_value,
            other: None,
            skill: [None; 2],
            once: false,
        }
    }

    const HIT: Landed = Landed {
        critical: true,
        direction: Direction::Back,
        reacted: false,
        reaction: None,
        target: Some(NpcSize::Medium),
    };

    #[test]
    fn crits_bring_abnormalities_by_side_and_reaction() {
        // "Crits increase Power when attacking from behind."
        let behind = trigger(Effect::AbnormalityOnCrit, 1, 2.0);
        assert!(answers_hit(&behind, &HIT));
        for direction in [Direction::Side, Direction::Front] {
            assert!(!answers_hit(&behind, &Landed { direction, ..HIT }));
            let front = trigger(Effect::AbnormalityOnCrit, 1, 1.0);
            assert!(answers_hit(&front, &Landed { direction, ..HIT }));
        }
        let ordinary = Landed {
            critical: false,
            ..HIT
        };
        assert!(!answers_hit(&behind, &ordinary));
        // "Crits to knocked-down opponents apply ..."
        let down = trigger(Effect::TargetAbnormalityOnCrit, 1, 2.0);
        assert!(!answers_hit(&down, &HIT));
        for (reaction, wanted) in [
            (ReactionKind::Stagger, false),
            (ReactionKind::Knockdown, true),
        ] {
            let reaction = Some(reaction);
            assert_eq!(answers_hit(&down, &Landed { reaction, ..HIT }), wanted);
        }
        // Conditions without a known meaning never hold.
        assert!(!answers_hit(
            &trigger(Effect::AbnormalityOnCrit, 37, 1.0),
            &HIT
        ));
        let mut players = trigger(Effect::AbnormalityOnCrit, 0, 0.0);
        players.other = Some(PassiveTarget::Player);
        assert!(!answers_hit(&players, &HIT));
    }

    #[test]
    fn only_the_hit_that_throws_a_target_down_counts_as_its_cause() {
        // "After knocking down an opponent."
        let caused = trigger(Effect::AbnormalityOnReactionCaused, 1, 2.0);
        let down = Landed {
            critical: false,
            reaction: Some(ReactionKind::Knockdown),
            ..HIT
        };
        assert!(!answers_hit(&caused, &down), "it lay there already");
        let thrown = Landed {
            reacted: true,
            ..down
        };
        assert!(answers_hit(&caused, &thrown));
        let staggered = Landed {
            reaction: Some(ReactionKind::Stagger),
            ..thrown
        };
        assert!(!answers_hit(&caused, &staggered));
    }

    #[test]
    fn a_knocked_down_player_asks_who_did_it() {
        use ReactionKind::{Knockdown, Stagger};
        // "Applies Replenishment I when knocked down."
        let down = trigger(Effect::AbnormalityOnReaction, 1, 2.0);
        let calm = Causer {
            size: Some(NpcSize::Large),
            enraged: false,
        };
        let angry = Causer {
            enraged: true,
            ..calm
        };
        assert!(answers_reaction(&down, Knockdown, calm));
        assert!(!answers_reaction(&down, Stagger, calm));
        let by_enraged = trigger(Effect::AbnormalityOnReaction, 9, 9.0);
        assert!(answers_reaction(&by_enraged, Knockdown, angry));
        assert!(!answers_reaction(&by_enraged, Stagger, angry));
        assert!(!answers_reaction(&by_enraged, Knockdown, calm));
        let mut medium = down;
        medium.other = Some(PassiveTarget::Medium);
        assert!(!answers_reaction(&medium, Knockdown, calm));
    }
}
