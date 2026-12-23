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
//! Condition 9 of type 201 asks for the attacker: 4 enraged, 5 not, 9 enraged and the holder is
//! down. Nothing works on a target the hit kills. What a trigger brings strikes nobody, so no
//! trigger starts another one.

use tera_assets::effects::PassivityEffectType as Effect;
use tera_datacenter::{NpcSize, PassiveTrigger};

use crate::{
    damage::Direction,
    game::reactions::{Causer, ReactionKind},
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

    fn trigger(event: Effect, condition: i32, condition_value: f32) -> PassiveTrigger {
        PassiveTrigger {
            passivity: 1,
            event,
            abnormality: 10_300,
            chance: 1.0,
            condition,
            condition_value,
            other: None,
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
