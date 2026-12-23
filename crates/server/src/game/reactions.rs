// SPDX-License-Identifier: AGPL-3.0-only
//! Knockdowns and staggers: whether a hit causes one, and which way the struck creature goes.
//!
//! ```text
//! push   = rate / resistance × strength × 0.8 / (20 + balance)
//! chance = (push × level + size + grade) × direction
//! chance = (chance + flat) × (1 + share), worn down on monsters, × effect 103
//! ```
//!
//! A knockdown comes first, then the abnormalities of the hit, then a stagger if nothing else
//! holds the target. There is no immunity time after a knockdown: only the reaction itself
//! protects some bodies for a moment.

use std::time::{Duration, Instant};

use tera_assets::ReactionDirection;
use tera_datacenter::{AreaReaction, BodyReaction, NpcSize, RuntimeCatalog};
use tera_protocol::packets::S_EACH_SKILL_RESULT;

use crate::{
    damage::{Direction, Roll},
    game::landing::Shift,
};

/// Everything the chance of a reaction depends on.
#[derive(Clone, Copy, Debug)]
pub struct Odds {
    pub rate: f64,
    /// Divisor of the rate; 100 is ordinary.
    pub resistance: f64,
    pub strength: f64,
    pub balance: f64,
    /// Levels of the attacker and the target.
    pub levels: (i32, i32),
    /// Size of the attacker, `None` for a player.
    pub size: Option<NpcSize>,
    pub grade: f64,
    pub direction: f64,
    pub shift: Shift,
    /// How worn a monster is by reactions so far.
    pub worn: f64,
    /// Product of the target's abnormality effects 103.
    pub taken: f64,
}

impl Odds {
    /// The chance; at 1 and more the reaction is certain.
    pub fn chance(&self) -> f64 {
        const STRENGTH_SCALE: f64 = 0.8;
        const BALANCE_BASE: f64 = 20.0;
        const LEVEL_SCALE: f64 = 0.02;
        if self.resistance <= 0.0 {
            return 0.0;
        }
        let push = self.rate / self.resistance * self.strength * STRENGTH_SCALE
            / (BALANCE_BASE + self.balance);
        let level = tera_assets::impact_by_level(self.levels.0)
            / tera_assets::impact_by_level(self.levels.1)
            * LEVEL_SCALE
            + 1.0;
        let extra = if push > 0.0 {
            self.grade
                + match self.size {
                    Some(NpcSize::Large) => 0.1,
                    Some(NpcSize::Medium) => 0.02,
                    Some(NpcSize::Small) => 0.015,
                    None => 0.0,
                }
        } else {
            0.0
        };
        let chance =
            ((push * level + extra) * self.direction + self.shift.flat) * (1.0 + self.shift.share);
        worn_down(chance, self.worn) * self.taken
    }

    pub fn happens(&self, roll: &mut impl Roll) -> bool {
        self.chance() > roll.unit()
    }
}

/// Points one reaction wears a monster by, and those it recovers each second.
pub const WEAR: f64 = 1_000.0;
const WEAR_RECOVERY: f64 = 80.0;

/// The `chance` against a monster `worn` by earlier reactions.
fn worn_down(chance: f64, worn: f64) -> f64 {
    if worn <= 0.0 {
        return chance;
    }
    let share = if worn > 2.0 * WEAR {
        2.0 * WEAR / (worn * 1.3)
    } else {
        1.0
    };
    (share * chance - worn / WEAR * 0.02).max(0.0)
}

/// How worn a monster still is `since` it was worn to `worn`.
pub fn recovered(worn: f64, since: Duration) -> f64 {
    (worn - WEAR_RECOVERY * since.as_secs() as f64).max(0.0)
}

/// Which side of a factor per direction a hit from `from` meets.
pub fn by_side(factors: [f64; 3], target: ([f32; 3], i16), from: [f32; 3]) -> f64 {
    factors[match Direction::from_positions(target.0, target.1, from) {
        Direction::Front => 0,
        Direction::Side => 1,
        Direction::Back => 2,
    }]
}

/// The motion of a knockdown by `area`.
pub fn basic_motion(area: &AreaReaction, roll: &mut impl Roll) -> u8 {
    if area.second_motion > 0 && roll.unit() < f64::from(area.second_chance) {
        area.second_motion
    } else {
        area.basic_motion
    }
}

/// `S_ACTION_END` type of an action that a reaction cut short.
pub const CUT_BY_REACTION: u32 = 9;
/// The same for one a monster drops because another player became its target, or for a work that
/// takes the place of everything (Inferred from the numbers of the other reasons).
pub const CUT_BY_CHOICE: u32 = 15;

/// Reaction skill ID on the wire.
fn packed(reaction: u32) -> u64 {
    (1u64 << 32) | (2u64 << 28) | u64::from(reaction)
}

/// Reactions by the numbers the conditions of passivities use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReactionKind {
    Stagger = 1,
    Knockdown = 2,
}

/// Who caused a reaction.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Causer {
    /// `None` for a player.
    pub size: Option<NpcSize>,
    pub enraged: bool,
}

/// A stagger or knockdown under way.
#[derive(Clone, Copy, Debug)]
pub struct Reaction {
    /// The reaction as a skill, which the client's position reports name.
    pub skill_id: u64,
    /// Its action ID.
    pub id: u32,
    /// It threw the creature down, which a stagger does not.
    pub knockdown: bool,
    pub by: Causer,
    pub heading: i16,
    pub ends: Instant,
    /// In between no further reaction works.
    protects_from: Instant,
    protects_until: Instant,
    /// From here a knocked down player may get up.
    pub up_at: Instant,
    start: [f32; 3],
    /// Direction and length of the way it goes.
    axis: [f32; 2],
    distance: f32,
    /// How far along the way the last accepted report was, and where.
    progress: f32,
    last: [f32; 3],
    reported: bool,
    sequence: Option<u32>,
    began: Instant,
}

/// Where a reaction begins and who caused it.
#[derive(Clone, Copy, Debug)]
pub struct Cause {
    pub id: u32,
    pub knockdown: bool,
    pub at: [f32; 3],
    pub heading: i16,
    pub from: [f32; 3],
    pub attacker_heading: i16,
    pub direction: u8,
    pub by: Causer,
}

/// Heading from `at` to `to`; `None` when they stand on one spot.
fn toward(at: [f32; 3], to: [f32; 3]) -> Option<i16> {
    let (dx, dy) = (to[0] - at[0], to[1] - at[1]);
    (dx.hypot(dy) > 0.01)
        .then(|| (dy.atan2(dx) * (32_768.0 / std::f32::consts::PI)).round() as i32 as i16)
}

impl Reaction {
    /// Time a client's last position reports may take after the reaction.
    const REPORT_DELAY: Duration = Duration::from_millis(500);
    /// How far the client may begin from where the server saw the creature: about what it runs
    /// or jumps while the packets are on their way (emulator choice).
    const START_GAP: f32 = 50.0;
    /// How far off its line the way may lead, past walls and other bodies (emulator choice).
    const SIDE_GAP: f32 = 25.0;
    /// How exact reports are along the way, which never leads back.
    const JITTER: f32 = 1.0;
    /// How much the ground may rise at once, besides as much as the way is long.
    const RISE: f32 = 8.0;

    pub fn new(body: &BodyReaction, cause: &Cause, now: Instant) -> Self {
        let traits = tera_assets::reaction_traits(body.npc, body.reaction_id);
        let after = |ms: u32| now + Duration::from_millis(u64::from(ms));
        let facing = toward(cause.at, cause.from).unwrap_or(cause.heading);
        let direction = ReactionDirection::from_code(cause.direction);
        let heading = match direction {
            // A stagger never turns.
            _ if !cause.knockdown => cause.heading,
            ReactionDirection::Default if traits.faces_attacker => facing,
            ReactionDirection::Default | ReactionDirection::Keep => cause.heading,
            ReactionDirection::ToAttacker => facing,
            ReactionDirection::AwayFromAttacker => facing.wrapping_add(i16::MIN),
            ReactionDirection::AsAttacker => cause.attacker_heading,
            ReactionDirection::AgainstAttacker => cause.attacker_heading.wrapping_add(i16::MIN),
        };
        let way = crate::game::hit_area::facing(heading);
        let sign = body.distance.signum();
        Self {
            skill_id: packed(body.reaction_id),
            id: cause.id,
            knockdown: cause.knockdown,
            by: cause.by,
            heading,
            ends: after(body.duration_ms),
            protects_from: after(traits.no_reaction.start),
            protects_until: after(traits.no_reaction.end),
            up_at: after(
                body.front_ms
                    .saturating_add(tera_assets::constant("reaction_cancel_ms") as u32),
            ),
            start: cause.at,
            axis: [way.cos() * sign, way.sin() * sign],
            distance: body.distance.abs(),
            progress: 0.0,
            last: cause.at,
            reported: false,
            sequence: None,
            began: now,
        }
    }

    /// Puts the reaction into the result of the hit, from which the client starts it `at` the
    /// place of the struck creature.
    pub fn show(&self, result: &mut S_EACH_SKILL_RESULT, at: [f32; 3]) {
        result.ReactionEnable = true;
        result.ReactionId = self.id;
        result.ReactionSkillId = self.skill_id;
        result.ReactionHeading = self.heading;
        [result.ReactionX, result.ReactionY, result.ReactionZ] = at;
    }

    pub fn kind(&self) -> ReactionKind {
        if self.knockdown {
            ReactionKind::Knockdown
        } else {
            ReactionKind::Stagger
        }
    }

    pub fn is_running(&self, now: Instant) -> bool {
        now < self.ends
    }

    /// Whether it protects from another reaction.
    pub fn protects(&self, now: Instant) -> bool {
        self.is_running(now) && self.protects_from < now && now < self.protects_until
    }

    /// Where it carries the creature.
    pub fn destination(&self) -> [f32; 3] {
        [
            self.start[0] + self.axis[0] * self.distance,
            self.start[1] + self.axis[1] * self.distance,
            self.start[2],
        ]
    }

    /// Takes a position the client reports at `now`, if it lies on the way of the reaction. The
    /// first one that is plausible sets where the way begins. A creature thrown over an edge
    /// falls, no faster than anything does. `free` tells whether the way from the last position
    /// to this one is open.
    pub fn accept(
        &mut self,
        skill_id: u64,
        sequence: Option<u32>,
        xyz: [f32; 3],
        now: Instant,
        free: impl FnOnce([f32; 3], [f32; 3]) -> bool,
    ) -> bool {
        if skill_id != self.skill_id
            || now >= self.ends + Self::REPORT_DELAY
            || xyz.iter().any(|v| !v.is_finite() || v.abs() > 1_000_000.0)
            || sequence
                .zip(self.sequence)
                .is_some_and(|(next, last)| next <= last)
        {
            return false;
        }
        let [x, y] = self.axis;
        let (dx, dy) = (xyz[0] - self.start[0], xyz[1] - self.start[1]);
        let (mut progress, side) = (dx * x + dy * y, dx * y - dy * x);
        let mut start = self.start;
        if self.reported {
            if side.abs() > Self::SIDE_GAP {
                return false;
            }
        } else {
            // What lies outside the way is the distance between the two beginnings.
            let along = progress - progress.clamp(0.0, self.distance);
            if side.hypot(along) > Self::START_GAP {
                return false;
            }
            start[0] += along * x + side * y;
            start[1] += along * y - side * x;
            start[2] = xyz[2].clamp(start[2], start[2] + Self::START_GAP);
            progress -= along;
        }
        let climb = xyz[2] - start[2];
        let elapsed = now.saturating_duration_since(self.began).as_secs_f32();
        if progress < self.progress - Self::JITTER
            || progress > self.distance + Self::JITTER
            || climb > Self::RISE + progress
            || -climb > Self::RISE + progress + crate::world::FALL_SPEED * elapsed
            || !free(self.last, xyz)
        {
            return false;
        }
        self.start = start;
        self.reported = true;
        self.progress = self.progress.max(progress);
        self.last = xyz;
        self.sequence = sequence.or(self.sequence);
        true
    }
}

/// Abnormality effect that multiplies the chance of reactions on its holder.
const REACTION_TAKEN: u32 = 103;

/// Product of the effects 103 of the `running` abnormalities, with their stacks, for a skill
/// with `categories`.
pub fn reactions_taken(
    catalog: &RuntimeCatalog,
    running: impl IntoIterator<Item = (u32, u32)>,
    categories: &[i32],
) -> f64 {
    running
        .into_iter()
        .filter(|&(id, _)| {
            catalog
                .abnormality_categories(id)
                .iter()
                .all(|category| *category == 9999 || categories.contains(category))
        })
        .flat_map(|(id, stacks)| {
            catalog
                .abnormality_tooltip_values(id)
                .iter()
                .filter(|value| value.effect_type == REACTION_TAKEN)
                .map(move |value| 1.0 + (f64::from(value.value) - 1.0) * f64::from(stacks))
        })
        .product::<f64>()
        .max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A medium monster (strength 40) with rate 20 against a standing Warrior.
    fn odds() -> Odds {
        Odds {
            rate: 20.0,
            resistance: 100.0,
            strength: 40.0,
            balance: 60.0,
            levels: (65, 65),
            size: Some(NpcSize::Medium),
            grade: 0.0,
            direction: 0.62,
            shift: Shift::default(),
            worn: 0.0,
            taken: 1.0,
        }
    }

    fn close(odds: Odds, wanted: f64) {
        let chance = odds.chance();
        assert!((chance - wanted).abs() < 5e-5, "{chance} for {odds:?}");
    }

    #[test]
    fn players_fall_by_the_monsters_strength_size_and_side() {
        close(odds(), 0.0630);
        let side = |from| {
            let factors = tera_assets::class_reactions(0).pve_direction;
            by_side(factors, ([0.0; 3], 0), from)
        };
        assert_eq!(side([100.0, 0.0, 0.0]), 0.62);
        assert_eq!(side([0.0, 100.0, 0.0]), 0.83);
        close(
            Odds {
                direction: side([-100.0, 0.0, 0.0]),
                ..odds()
            },
            0.1090,
        );
        close(
            Odds {
                taken: 0.07,
                ..odds()
            },
            0.0044,
        );
        let shift = Shift {
            flat: 0.0,
            share: -0.35,
        };
        close(Odds { shift, ..odds() }, 0.0409);
        // A large one against a Lancer.
        close(
            Odds {
                rate: 50.0,
                balance: 70.0,
                size: Some(NpcSize::Large),
                direction: 0.78,
                ..odds()
            },
            0.2194,
        );
    }

    #[test]
    fn monsters_fall_less_easily_each_time_and_bosses_never() {
        let slayer = Odds {
            rate: 50.0,
            strength: 80.0,
            balance: 150.0,
            size: None,
            direction: 1.0,
            ..odds()
        };
        close(slayer, 0.1920);
        let strong = Odds {
            rate: 200.0,
            ..slayer
        };
        for (falls, wanted) in [(0.0, 0.7680), (1.0, 0.7480), (2.0, 0.7280), (3.0, 0.3338)] {
            close(
                Odds {
                    worn: falls * WEAR,
                    ..strong
                },
                wanted,
            );
        }
        let boss = Odds {
            balance: 74_999_248.0,
            resistance: 9_999_900.0,
            ..strong
        };
        assert!(boss.chance() < 1e-10);
        // A glyph that always knocks down needs no rate of the skill.
        let glyph = Odds {
            rate: 0.0,
            shift: Shift {
                flat: 1.0,
                share: 0.0,
            },
            ..slayer
        };
        close(glyph, 1.0);
        assert_eq!(recovered(1_000.0, Duration::from_secs(12)), 40.0);
        assert_eq!(recovered(1_000.0, Duration::from_secs(13)), 0.0);
    }

    #[test]
    fn players_knock_each_other_down_by_their_own_rates() {
        let lancer = Odds {
            rate: 300.0,
            strength: 60.0,
            balance: 90.0,
            size: None,
            direction: 1.0,
            ..odds()
        };
        close(lancer, 1.3353);
        close(
            Odds {
                rate: 1.5,
                direction: 1.4,
                ..lancer
            },
            0.0093,
        );
    }

    /// A knockdown at the origin that carries 100 units along x within three seconds.
    fn thrown(now: Instant) -> Reaction {
        let body = BodyReaction {
            npc: false,
            body: 10101,
            motion: 2,
            reaction_id: 1_010_102,
            duration_ms: 3_000,
            front_ms: 1_800,
            distance: 100.0,
        };
        let cause = Cause {
            id: 7,
            knockdown: true,
            at: [0.0; 3],
            heading: 0,
            from: [0.0; 3],
            attacker_heading: 0,
            by: Causer::default(),
            direction: 0,
        };
        Reaction::new(&body, &cause, now)
    }

    #[test]
    fn the_first_report_sets_the_start_and_later_ones_may_stray_a_little() {
        let now = Instant::now();
        let begin = |first| {
            let mut down = thrown(now);
            let taken = down.accept(down.skill_id, None, first, now, |_, _| true);
            (down, taken)
        };
        // The client stood five units beside, then further along and behind.
        for (first, end) in [
            ([0.0, 5.0, 0.0], [100.0, 5.0, 0.0]),
            ([20.0, -40.0, 3.0], [100.0, -60.0, 0.0]),
            ([-30.0, 10.0, 0.0], [70.0, 10.0, 0.0]),
        ] {
            let (mut down, taken) = begin(first);
            assert!(taken, "{first:?}");
            let skill = down.skill_id;
            let mut report = |xyz| down.accept(skill, None, xyz, now, |_, _| true);
            assert!(!report([end[0], end[1] + 80.0, 0.0]), "far off the way");
            assert!(!report([end[0] + 30.0, end[1], 0.0]), "past the end");
            assert!(report(end), "{first:?}");
        }
        for far in [[0.0, 51.0, 0.0], [-51.0, 0.0, 0.0], [160.0, 0.0, 0.0]] {
            assert!(!begin(far).1, "{far:?}");
        }
        // A refused first report leaves the start to the next one.
        let (mut down, _) = begin([0.0, 300.0, 0.0]);
        assert!(down.accept(down.skill_id, None, [10.0, 5.0, 0.0], now, |_, _| true));
    }

    #[test]
    fn it_falls_over_an_edge_in_time_and_stops_at_walls() {
        let now = Instant::now();
        let mut down = thrown(now);
        let skill = down.skill_id;
        let at = |ms| now + Duration::from_millis(ms);
        assert!(down.accept(skill, None, [40.0, 0.0, 0.0], at(200), |_, _| true));
        let ledge = [60.0, 0.0, -150.0];
        assert!(
            !down.accept(skill, None, ledge, at(50), |_, _| true),
            "too fast"
        );
        assert!(down.accept(skill, None, ledge, at(500), |_, _| true));
        // It drops straight down, give or take a hair.
        let below = [59.9, 0.0, -150.0];
        assert!(down.accept(skill, None, below, at(550), |_, _| true));
        assert!(down.accept(skill, None, ledge, at(550), |_, _| true));
        // Reports go on below the edge, but not back up, and not through what is solid.
        assert!(!down.accept(skill, None, [70.0, 0.0, 200.0], at(600), |_, _| true));
        let wall = |from: [f32; 3], to: [f32; 3]| {
            assert_eq!(from, ledge, "the way begins at the last place");
            to[0] < 80.0
        };
        assert!(!down.accept(skill, None, [90.0, 0.0, -150.0], at(600), wall));
        assert!(down.accept(skill, None, [75.0, 0.0, -160.0], at(600), wall));
    }

    #[test]
    fn a_knockdown_protects_turns_and_carries_away() {
        let body = BodyReaction {
            npc: false,
            body: 10101,
            motion: 2,
            reaction_id: 1_010_102,
            duration_ms: 3_192,
            front_ms: 1_804,
            distance: -100.0,
        };
        let now = Instant::now();
        let cause = Cause {
            id: 7,
            knockdown: true,
            at: [100.0, 0.0, 0.0],
            heading: 0,
            from: [0.0; 3],
            attacker_heading: 0,
            by: Causer::default(),
            direction: 0,
        };
        let mut down = Reaction::new(&body, &cause, now);
        // It turns to the attacker and flies backward.
        assert_eq!(down.heading, i16::MIN);
        let end = down.destination();
        assert!((end[0] - 200.0).abs() < 0.01 && end[1].abs() < 0.01);
        let at = |ms| now + Duration::from_millis(ms);
        assert!(down.protects(at(600)) && !down.protects(at(701)));
        assert!(down.is_running(at(3_191)) && !down.is_running(at(3_192)));
        assert_eq!(down.up_at, at(2_304));
        let skill = down.skill_id;
        let mut report = |skill, xyz| down.accept(skill, Some(1), xyz, now, |_, _| true);
        assert!(report(skill, [150.0, 0.0, 0.0]));
        assert!(!report(skill, [160.0, 0.0, 0.0]), "an old sequence");
        let mut report = |skill, xyz| down.accept(skill, Some(2), xyz, now, |_, _| true);
        assert!(!report(skill, [140.0, 0.0, 0.0]), "backward");
        assert!(!report(skill, [250.0, 0.0, 0.0]), "too far");
        assert!(!report(7, [160.0, 0.0, 0.0]), "another one");
        // A stagger keeps the facing and the place.
        let stagger = Reaction::new(
            &BodyReaction {
                reaction_id: 1_010_101,
                distance: 0.0,
                ..body
            },
            &Cause {
                knockdown: false,
                ..cause
            },
            now,
        );
        assert_eq!((stagger.heading, stagger.destination()), (0, cause.at));
        assert!(!stagger.protects(at(1)));
    }
}
