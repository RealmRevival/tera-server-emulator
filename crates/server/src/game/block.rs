// SPDX-License-Identifier: AGPL-3.0-only
//! What a held block does to a hit, for monster and player attackers alike.
//!
//! The block value comes from the weapon (`DamageReduction` passivities) and is scaled by
//! abnormalities. A block costs stamina for each hit. A hit it cannot pay for breaks through and
//! takes all stamina, but ends neither the block nor its skill: a held block then ends when it
//! cannot pay for its next interval.
//! Allies struck by the same attack inside the zone of the block share its protection.

use std::collections::BTreeMap;
use tokio::time::Instant;

use tera_datacenter::SkillArea;

use crate::{
    game::hit_area::{self, Body},
    online::{BlockEnd, BlockStance, Online, PerfectStance, Player, WorkEvent},
};

/// `S_ACTION_END` type of a Shield Wall ended by an attack that ignores blocks.
const SHIELD_WALL_BROKEN: u32 = 55;

/// A hit on a blocking player, with the damage it would do without the block.
#[derive(Clone, Copy, Debug)]
pub struct Hit<'a> {
    pub damage: i64,
    pub from_player: bool,
    /// Categories of the attacking skill.
    pub categories: &'a [i32],
    /// The attack ignores blocks; only a Shield Wall stops it.
    pub ignores_blocks: bool,
}

/// What is left of a hit after the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub damage: i64,
    /// Stamina that `S_DEFEND_SUCCESS` reports. `None` sends no such packet: the guard broke, or
    /// the hit had no damage to block.
    pub reported: Option<u32>,
    /// The block began just before the hit.
    pub perfect: bool,
}

/// The stamina side of a block.
#[derive(Clone, Copy, Debug)]
struct Guard {
    /// Damage the block absorbs.
    value: f64,
    /// Share of the maximum that a hit as large as `value` costs.
    rate: f64,
    stamina: f64,
    max: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Outcome {
    damage: i64,
    cost: f64,
    broken: bool,
}

impl Guard {
    /// The cost grows with the damage per block value; without a block value it is the damage
    /// itself. A block that can pay lets through what exceeds its value, or nothing at all when
    /// the attacker's rate costs stamina. One that cannot pay breaks, and the damage is the
    /// smaller of that excess and the unpaid part of the maximum.
    fn take(self, damage: i64) -> Outcome {
        let full = damage as f64;
        let excess = (full - self.value).max(0.0);
        let cost = if self.value > 0.0 {
            self.max * (full / self.value) * self.rate
        } else {
            full
        };
        let unpaid = cost - self.stamina;
        let damage = if unpaid > 0.0 && self.max > 0.0 {
            excess.min(unpaid / self.max * full)
        } else if unpaid <= 0.0 && self.rate != 0.0 {
            0.0
        } else {
            excess
        };
        Outcome {
            damage: damage as i64,
            cost,
            broken: unpaid > 0.0,
        }
    }
}

impl Player {
    /// Runs a hit that the block stops. The session of the player books the stamina and ends a
    /// broken Shield Wall (`combat::settle_block`); later hits already see both.
    pub fn block_hit(&mut self, hit: Hit) -> Blocked {
        let Some(stance) = self.block.as_mut() else {
            return Blocked {
                damage: hit.damage,
                reported: None,
                perfect: false,
            };
        };
        stance.succeeded = true;
        // A hit without damage opens what follows a block, and brings nothing else.
        if hit.damage <= 0 {
            return Blocked {
                damage: 0,
                reported: None,
                perfect: false,
            };
        }
        let blocking = self.action.as_ref().map(|action| action.skill_id);
        self.block_toll.blocked_by.extend(blocking);
        let _ = self.work_mailbox.try_send(WorkEvent::BlockedHit);
        let perfect = match stance.perfect {
            PerfectStance::Never => false,
            PerfectStance::Until(end) => Instant::now() <= end,
            PerfectStance::Always => true,
        };
        let rate = tera_assets::block_cost_rate(self.class, hit.from_player);
        let outcome = Guard {
            value: self.incoming_stats.block_value(hit.categories),
            rate,
            stamina: f64::from(stance.stamina),
            max: f64::from(stance.max_stamina),
        }
        .take(hit.damage);
        // The pool holds whole points: a started point is spent.
        let spent = outcome.cost.ceil().min(f64::from(stance.stamina)) as i32;
        stance.stamina -= spent;
        self.block_toll.stamina += spent;
        let is_wall = stance.wall.is_some();
        let ended = stance
            .wall
            .filter(|_| hit.ignores_blocks)
            .map(|abnormality| BlockEnd {
                action_id: stance.action_id,
                end_type: SHIELD_WALL_BROKEN,
                abnormality: Some(abnormality),
            });
        if ended.is_some() {
            self.block_toll.ended = ended;
            self.block = None;
        }
        Blocked {
            damage: if is_wall { 0 } else { outcome.damage },
            reported: (is_wall || !outcome.broken).then_some(if outcome.broken || rate == 0.0 {
                0
            } else {
                outcome.cost as u32
            }),
            perfect,
        }
    }
}

/// Whether a perfect block at `at` strikes back at an attacker at `attacker`, for which a
/// monster may allow some more units.
pub fn strikes_back(at: [f32; 3], attacker: [f32; 3], more: f32) -> bool {
    let range = tera_assets::constant("perfect_block_strike_range") as f32 + more;
    crate::npcs::dist_sq_3d(at, attacker) <= range * range
}

/// How another player's block shelters an ally from the same attack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shelter {
    /// The ally takes a share of its own damage.
    Share,
    /// A Shield Wall keeps the hit off.
    Wall,
}

/// Damage an ally in [`Shelter::Share`] takes from a hit of `damage`.
pub fn sheltered_share(damage: i64) -> i64 {
    (damage as f64 * tera_assets::constant("block_ally_damage_share")) as i64
}

/// Whether `stance`, held at `xyz` facing `heading`, shelters an ally whose center is at `ally`.
fn shelters(stance: &BlockStance, xyz: [f32; 3], heading: i16, ally: [f32; 3]) -> bool {
    let center = Body {
        center: ally,
        radius: 0.0,
        height: 0.0,
    };
    let zone: Option<SkillArea> = stance.zone;
    zone.is_some_and(|zone| hit_area::touches(&zone, hit_area::facing(heading), xyz, center))
}

/// Allies among the `struck` players whom another one shelters. `blocks` tells whether a struck
/// player stops this attack with its block. Every player is an ally but the opponent of a duel.
pub fn sheltered(
    online: &Online,
    struck: &[i32],
    blocks: impl Fn(&Player) -> bool,
) -> BTreeMap<i32, Shelter> {
    let mut found = BTreeMap::new();
    if struck.len() < 2 {
        return found;
    }
    for blocker in struck.iter().filter_map(|id| online.players.get(id)) {
        let Some(stance) = blocker.block.filter(|_| blocks(blocker)) else {
            continue;
        };
        let shelter = if stance.wall.is_some() {
            Shelter::Wall
        } else {
            Shelter::Share
        };
        let opponent = online.duel_opponent(blocker.id).map(|player| player.id);
        for ally in struck.iter().filter_map(|id| online.players.get(id)) {
            if ally.id != blocker.id
                && Some(ally.id) != opponent
                && shelters(
                    &stance,
                    [blocker.x, blocker.y, blocker.z],
                    blocker.heading,
                    [ally.x, ally.y, ally.z],
                )
            {
                found
                    .entry(ally.id)
                    .and_modify(|known: &mut Shelter| *known = (*known).max(shelter))
                    .or_insert(shelter);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANCER: Guard = Guard {
        value: 97_630.0,
        rate: 0.0,
        stamina: 1500.0,
        max: 1500.0,
    };
    const WARRIOR: Guard = Guard {
        value: 84_776.0,
        ..LANCER
    };

    fn held(damage: i64, cost: f64) -> Outcome {
        Outcome {
            damage,
            cost,
            broken: false,
        }
    }

    #[test]
    fn a_monster_only_gets_the_excess_over_the_block_value_through() {
        assert_eq!(LANCER.take(100_000), held(2_370, 0.0));
        assert_eq!(LANCER.take(80_000), held(0, 0.0));
        let scaled = Guard {
            value: 84_776.0 * 1.6,
            ..WARRIOR
        };
        assert_eq!(scaled.take(200_000), held(64_358, 0.0));
    }

    #[test]
    fn a_player_costs_stamina_instead_of_health() {
        let guard = Guard {
            rate: tera_assets::block_cost_rate(1, true),
            ..LANCER
        };
        let outcome = guard.take(50_000);
        assert_eq!((outcome.damage, outcome.broken), (0, false));
        assert!((outcome.cost - 76.82).abs() < 0.01, "{}", outcome.cost);
    }

    #[test]
    fn a_hit_the_stamina_cannot_pay_breaks_the_guard() {
        let guard = Guard {
            rate: tera_assets::block_cost_rate(0, true),
            stamina: 100.0,
            ..WARRIOR
        };
        let outcome = guard.take(100_000);
        assert_eq!((outcome.damage, outcome.broken), (15_224, true));
        assert!((outcome.cost - 619.28).abs() < 0.01, "{}", outcome.cost);
        // With little left to pay, the unpaid part limits the damage.
        let nearly = Guard {
            stamina: 600.0,
            ..guard
        };
        assert_eq!(nearly.take(100_000).damage, 1_285);
    }

    #[test]
    fn without_a_block_value_the_whole_hit_goes_through_and_costs_its_damage() {
        let bare = Guard {
            value: 0.0,
            ..LANCER
        };
        assert_eq!(bare.take(1_000), held(1_000, 1_000.0));
        let broken = bare.take(3_000);
        assert_eq!((broken.damage, broken.broken), (3_000, true));
        // A class without stamina has nothing to pay with.
        let berserker = Guard {
            stamina: 0.0,
            max: 0.0,
            ..bare
        };
        assert_eq!(berserker.take(1_000).damage, 1_000);
    }

    fn stance(zone: &str) -> BlockStance {
        BlockStance {
            action_id: 1,
            all_direction: false,
            succeeded: false,
            zone: Some(serde_json::from_str(zone).unwrap()),
            wall: None,
            stamina: 0,
            max_stamina: 0,
            perfect: Default::default(),
            perfect_gift: 0,
            lent_by: None,
            monsters_only: false,
        }
    }

    #[test]
    fn each_blocked_hit_counts_and_none_ends_the_block() {
        let (mut player, _, _) = crate::party::testing::player(1);
        player.block = Some(BlockStance {
            stamina: 100,
            max_stamina: 1_000,
            perfect: PerfectStance::Always,
            ..stance(r#"{"Radius":1.0}"#)
        });
        player.action = Some(crate::online::PlayerAction {
            skill_id: 77,
            action_id: 1,
            started: Instant::now(),
            speed: 1.0,
            gets_up: false,
            damage_rate: 1.0,
            motion: Default::default(),
        });
        let mut hit = |damage| {
            player.block_hit(Hit {
                damage,
                from_player: false,
                categories: &[],
                ignores_blocks: false,
            })
        };
        // It does nothing, so nobody is struck back for it.
        let nothing = hit(0);
        assert!(!nothing.perfect && nothing.reported.is_none());
        // Three of one attack, without a block value: the first is paid for, the others are not.
        let hits = [60, 60, 60].map(|damage| {
            let blocked = hit(damage);
            (blocked.perfect, blocked.reported)
        });
        assert_eq!(hits, [(true, Some(0)), (true, None), (true, None)]);
        let stance = player.block.expect("the block goes on");
        assert_eq!((stance.stamina, stance.succeeded), (0, true));
        assert_eq!(player.block_toll.stamina, 100);
        // Should the skill end before the session books them, it still counts.
        assert_eq!(player.block_toll.blocked_by, [77; 3]);
        assert!(player.block_toll.ended.is_none());
    }

    #[test]
    fn a_perfect_block_strikes_back_at_whoever_is_near_enough() {
        let near = |x, more| strikes_back([0.0; 3], [x, 0.0, 0.0], more);
        assert!(near(200.0, 0.0) && !near(201.0, 0.0));
        let more = tera_assets::strike_back_allowance(3026, 1000);
        assert!(near(600.0, more) && !near(601.0, more));
    }

    #[test]
    fn a_block_shelters_a_circle_and_a_shield_wall_a_strip() {
        let block = stance(r#"{"Radius":125.0,"Angle":360.0,"RotateAngle":180.0,"Exact":true}"#);
        let covers = |stance: &BlockStance, x: f32, y: f32| {
            shelters(stance, [10.0, 20.0, 0.0], 0, [10.0 + x, 20.0 + y, 90.0])
        };
        assert!(covers(&block, -124.0, 0.0) && covers(&block, 124.0, 0.0));
        assert!(!covers(&block, 0.0, 126.0));

        let wall = stance(
            r#"{"Radius":1550.0,"MinRadius":1200.0,"Angle":9.0,"Offset":-1450.0,"Exact":true}"#,
        );
        assert!(covers(&wall, -249.0, 0.0) && covers(&wall, 99.0, 0.0));
        assert!(!covers(&wall, -251.0, 0.0) && !covers(&wall, 101.0, 0.0));
        assert!(covers(&wall, 0.0, 100.0) && !covers(&wall, 0.0, 130.0));
    }
}
