// SPDX-License-Identifier: AGPL-3.0-only
//! The weak point that Find Weakness opens on a monster (effects 352 and 357).
//!
//! The Archer gets a buff (357) while the debuff of the skill (352) is on the monster, and with
//! it one side of that monster is weak: an arc around it, in the world, so that it does not turn
//! with the monster. A strike of the skills the buff names that comes out of this arc counts as
//! one from behind, passivities may strengthen it (condition 40), and it ends the buff. Only the
//! Archer sees the arc.
//!
//! Debuff, buff and arc end together: when the monster loses the debuff, dies or goes, the player
//! loses the buff too. A new weak side takes the place of the one before.

use super::*;
use crate::passive_conditions::Attack;
use tera_datacenter::RuntimeCatalog;

/// The middle of the arc lies this far to either side of where the Archer stands, at most, and
/// anywhere between with the same chance. Confirmed.
const SPREAD_DEGREES: f64 = 45.0;
/// How often it is looked whether the monster still has the debuff. An emulator choice.
const LOOKS_EVERY: Duration = Duration::from_millis(250);

const UNITS_PER_DEGREE: f32 = 65_536.0 / 360.0;

/// The weak side of a monster, for one player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WeakDirection {
    target: u64,
    /// The debuff on the monster, and the buff of the player. All three last equally long.
    debuff: u32,
    buff: u32,
    /// Skills of this category make use of it.
    category: i32,
    /// The middle of the arc as seen from the monster.
    middle: i16,
    /// How wide it is, in degrees.
    width: f32,
    looks_at: tokio::time::Instant,
}

/// The direction from `target` to `from`; `None` for somebody right above it or inside, who is on
/// no side of it.
fn seen_from(target: [f32; 3], from: [f32; 3]) -> Option<i16> {
    let [x, y] = [0, 1].map(|axis| from[axis] - target[axis]);
    let angle = y.atan2(x) * (32_768.0 / std::f32::consts::PI);
    (x.hypot(y) >= 1.0).then_some(angle as i32 as i16)
}

/// Makes a strike one from behind for both sides, as the weak side of its target does (`weak`)
/// and some buffs.
pub(super) fn turn_to_back(
    attack: Option<&mut Attack>,
    defender: Option<&mut (crate::damage::Defender, crate::damage::Direction)>,
    weak: bool,
) {
    let back = crate::damage::Direction::Back;
    if let Some(attack) = attack {
        attack.direction = back;
        attack.weak_side = weak;
    }
    if let Some((_, direction)) = defender {
        *direction = back;
    }
}

impl WeakDirection {
    /// Opens it on `target`, at `at`, near the side on which the player stands. `chance` is a
    /// random number from 0 to 1. Whoever stands on no side gets it on any.
    fn open(
        (target, at): (u64, [f32; 3]),
        (debuff, buff): (u32, u32),
        (category, width): (i32, f32),
        player: [f32; 3],
        chance: f64,
    ) -> Self {
        let side = seen_from(at, player);
        let spread = if side.is_some() {
            SPREAD_DEGREES
        } else {
            180.0
        };
        let aside = (chance * 2.0 - 1.0) * spread;
        let aside = (aside as f32 * UNITS_PER_DEGREE) as i32 as i16;
        Self {
            target,
            debuff,
            buff,
            category,
            middle: side.unwrap_or_default().wrapping_add(aside),
            width,
            looks_at: tokio::time::Instant::now() + LOOKS_EVERY,
        }
    }

    fn shown(&self) -> S_DIRECTION_WEAKNESS_BEGIN {
        S_DIRECTION_WEAKNESS_BEGIN {
            Target: self.target,
            Abnormality: self.buff,
            Direction: self.middle,
            HalfWidth: (self.width / 2.0 * UNITS_PER_DEGREE) as i16,
            Fixed: true,
            ..Default::default()
        }
    }

    fn gone(&self) -> S_DIRECTION_WEAKNESS_END {
        S_DIRECTION_WEAKNESS_END {
            Target: self.target,
            Abnormality: self.buff,
        }
    }

    pub(super) fn deadline(&self) -> tokio::time::Instant {
        self.looks_at
    }

    /// Whether a strike of a skill with `categories` from `from` on `target`, who stands at
    /// `at`, comes out of the arc.
    fn is_struck(&self, (target, at): (u64, [f32; 3]), categories: &[i32], from: [f32; 3]) -> bool {
        let off = seen_from(at, from).map(|side| side.wrapping_sub(self.middle));
        self.target == target
            && categories.contains(&self.category)
            && off.is_some_and(|off| f32::from(off).abs() <= self.width / 2.0 * UNITS_PER_DEGREE)
    }
}

impl Visit {
    fn stands_at(&self) -> Option<[f32; 3]> {
        let online = self.online().lock();
        let player = online.players.get(&self.character().Id)?;
        Some(player.place(tokio::time::Instant::now()))
    }

    /// Whether a strike of a skill with `categories` finds the weak side of `target`; the buff
    /// that shows it, if so. What counts is where the player stands when it lands, also for what
    /// it shot from elsewhere.
    pub(super) fn finds_weakness(
        &self,
        target: (u64, [f32; 3]),
        categories: &[i32],
    ) -> Option<u32> {
        let weak = self.combat.weak_direction?;
        weak.is_struck(target, categories, self.stands_at()?)
            .then_some(weak.buff)
    }

    /// Gives the player what its debuffs `begun` on `target` have for it (352), and with a buff
    /// that asks for one (357) opens a weak side.
    pub(super) fn receive_from_debuffs(
        &mut self,
        catalog: &RuntimeCatalog,
        begun: &[u32],
        target: (u64, [f32; 3]),
        roll: &mut impl crate::damage::Roll,
    ) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        for (debuff, buff) in begun
            .iter()
            .filter_map(|&id| Some((id, catalog.abnormality_for_caster(id)?)))
        {
            let Some(duration) = catalog.abnormality_duration(buff) else {
                continue;
            };
            frames.extend(self.apply_abnormality(buff, duration)?);
            let Some(effect) = catalog.abnormality_weak_direction(buff) else {
                continue;
            };
            if !self.has_abnormality(buff) {
                continue;
            }
            let Some(player) = self.stands_at() else {
                continue;
            };
            let weak = WeakDirection::open(target, (debuff, buff), effect, player, roll.unit());
            if let Some(old) = self.combat.weak_direction.replace(weak) {
                frames.push(old.gone().encode()?);
            }
            frames.push(weak.shown().encode()?);
        }
        Ok(frames)
    }

    /// Ends the buff of a weak side once its monster has lost the debuff, died or gone.
    pub(super) fn watch_weak_side(
        &mut self,
        npcs: &WorldNpcs,
        now: tokio::time::Instant,
    ) -> io::Result<Vec<Vec<u8>>> {
        let Some(weak) = self.combat.weak_direction.as_mut() else {
            return Ok(Vec::new());
        };
        if weak.looks_at > now {
            return Ok(Vec::new());
        }
        weak.looks_at = now + LOOKS_EVERY;
        let weak = *weak;
        let space = self.world_space();
        if npcs.lock().carries(space, weak.target, weak.debuff) {
            return Ok(Vec::new());
        }
        self.end_abnormalities(|id| id == weak.buff)
    }

    /// Shows the weak side of one of the monsters `seen`, which have just come into view, again:
    /// the client has forgotten it with the monster (Inferred).
    pub(crate) fn weak_side_seen(&self, seen: &HashSet<u64>) -> io::Result<Option<Vec<u8>>> {
        let weak = self.combat.weak_direction.as_ref();
        weak.filter(|weak| seen.contains(&weak.target))
            .map(|weak| weak.shown().encode())
            .transpose()
    }

    /// The weak side goes with its buff `id`.
    pub(crate) fn weak_direction_closed(&mut self, id: u32) -> io::Result<Option<Vec<u8>>> {
        let Some(weak) = self.combat.weak_direction.take_if(|weak| weak.buff == id) else {
            return Ok(None);
        };
        weak.gone().encode().map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: [f32; 3] = [100.0, 100.0, 0.0];

    /// The point 300 units from the monster at this angle.
    fn at(degrees: f32) -> [f32; 3] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [AT[0] + cos * 300.0, AT[1] + sin * 300.0, 0.0]
    }

    fn open(player: [f32; 3], chance: f64) -> WeakDirection {
        WeakDirection::open((7, AT), (601_610, 601_611), (335, 30.0), player, chance)
    }

    #[test]
    fn the_weak_side_lies_near_the_archer_and_is_thirty_degrees_wide() {
        for stands in [0.0, 90.0, 175.0, -170.0] {
            for (chance, aside) in [(0.0, -45.0), (0.5, 0.0), (1.0, 45.0)] {
                let weak = open(at(stands), chance);
                let finds = |degrees| weak.is_struck((7, AT), &[9, 335], at(degrees));
                let middle = stands + aside;
                assert!(finds(middle) && finds(middle - 14.5) && finds(middle + 14.5));
                assert!(!finds(middle - 15.5) && !finds(middle + 15.5));
                assert!(!finds(middle + 180.0));
                // Another monster, another skill.
                assert!(!weak.is_struck((8, AT), &[335], at(middle)));
                assert!(!weak.is_struck((7, AT), &[9], at(middle)));
            }
        }
    }

    #[test]
    fn who_stands_in_the_middle_of_a_monster_is_on_no_side_of_it() {
        let above = [AT[0], AT[1], 200.0];
        // It would lie on the side of heading 0.
        let weak = open(at(0.0), 0.5);
        assert!(weak.is_struck((7, AT), &[335], at(0.0)));
        assert!(!weak.is_struck((7, AT), &[335], above));
        // From there it opens on any side.
        for (chance, middle) in [(0.5, 0.0), (0.75, 90.0), (0.25, -90.0)] {
            assert!(open(above, chance).is_struck((7, AT), &[335], at(middle)));
        }
    }

    #[test]
    fn a_strike_from_behind_is_one_for_both_sides() {
        use crate::damage::{Defender, Direction};
        let mut attack = Attack::of(&[335]);
        let npc = Defender::npc(9, 92, 65, 100.0, tera_datacenter::NpcSize::Medium, false);
        let mut defender = (npc, Direction::Front);
        turn_to_back(Some(&mut attack), Some(&mut defender), true);
        assert!(attack.weak_side);
        assert_eq!([attack.direction, defender.1], [Direction::Back; 2]);
        turn_to_back(Some(&mut attack), None, false);
        assert!(!attack.weak_side);
    }
}
