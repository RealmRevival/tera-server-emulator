// SPDX-License-Identifier: AGPL-3.0-only
//! The weak point that Find Weakness opens on a monster (effects 352 and 357).
//!
//! The Archer gets a buff (357) while the debuff of the skill (352) is on the monster, and with
//! it one side of that monster is weak: an arc around it, in the world, so that it does not turn
//! with the monster. A strike of the skills the buff names that comes out of this arc counts as
//! one from behind, passivities may strengthen it (condition 40), and it ends the buff. Only the
//! Archer sees the arc.

use super::*;
use tera_datacenter::RuntimeCatalog;

/// The width of the arc. The client has its picture for this one only
/// (`DirectionalWeakPointEffectData@range`).
const ARC_DEGREES: f32 = 30.0;
/// The middle of the arc lies this far to either side of where the Archer stands, at most.
const SPREAD_DEGREES: f64 = 45.0;

const UNITS_PER_DEGREE: f32 = 65_536.0 / 360.0;

/// The weak side of a monster, for one player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WeakDirection {
    target: u64,
    /// The buff that lasts as long as it does.
    buff: u32,
    /// Skills of this category make use of it.
    category: i32,
    /// The middle of the arc as seen from the monster.
    middle: i16,
}

/// The direction from `target` to `from`.
fn seen_from(target: [f32; 3], from: [f32; 3]) -> i16 {
    let angle = (from[1] - target[1]).atan2(from[0] - target[0]);
    (angle * (32_768.0 / std::f32::consts::PI)) as i32 as i16
}

impl WeakDirection {
    /// Opens it on `target`, at `at`, near the side on which the player stands. `chance` is a
    /// random number from 0 to 1.
    fn open(
        (target, at): (u64, [f32; 3]),
        (buff, category): (u32, i32),
        player: [f32; 3],
        chance: f64,
    ) -> Self {
        let aside = (chance * 2.0 - 1.0) * SPREAD_DEGREES;
        let aside = (aside as f32 * UNITS_PER_DEGREE) as i16;
        Self {
            target,
            buff,
            category,
            middle: seen_from(at, player).wrapping_add(aside),
        }
    }

    /// Whether a strike of a skill with `categories` from `from` on `target`, who stands at
    /// `at`, comes out of the arc.
    fn is_struck(&self, (target, at): (u64, [f32; 3]), categories: &[i32], from: [f32; 3]) -> bool {
        let off = seen_from(at, from).wrapping_sub(self.middle);
        self.target == target
            && categories.contains(&self.category)
            && f32::from(off).abs() <= ARC_DEGREES / 2.0 * UNITS_PER_DEGREE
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
        for buff in begun
            .iter()
            .filter_map(|&id| catalog.abnormality_for_caster(id))
        {
            let Some(duration) = catalog.abnormality_duration(buff) else {
                continue;
            };
            frames.extend(self.apply_abnormality(buff, duration)?);
            let Some(category) = catalog.abnormality_weak_direction(buff) else {
                continue;
            };
            if !self.has_abnormality(buff) {
                continue;
            }
            let Some(player) = self.stands_at() else {
                continue;
            };
            let weak = WeakDirection::open(target, (buff, category), player, roll.unit());
            self.combat.weak_direction = Some(weak);
            let shown = S_DIRECTION_WEAKNESS_BEGIN {
                Target: weak.target,
                Abnormality: weak.buff,
                Direction: weak.middle,
                HalfWidth: (ARC_DEGREES / 2.0 * UNITS_PER_DEGREE) as i16,
                Fixed: true,
                ..Default::default()
            };
            frames.push(shown.encode()?);
        }
        Ok(frames)
    }

    /// The weak side goes with its buff `id`.
    pub(crate) fn weak_direction_closed(&mut self, id: u32) -> io::Result<Option<Vec<u8>>> {
        let Some(weak) = self.combat.weak_direction.take_if(|weak| weak.buff == id) else {
            return Ok(None);
        };
        let gone = S_DIRECTION_WEAKNESS_END {
            Target: weak.target,
            Abnormality: weak.buff,
        };
        gone.encode().map(Some)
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

    #[test]
    fn the_weak_side_lies_near_the_archer_and_is_thirty_degrees_wide() {
        for stands in [0.0, 90.0, 175.0, -170.0] {
            for (chance, aside) in [(0.0, -45.0), (0.5, 0.0), (1.0, 45.0)] {
                let weak = WeakDirection::open((7, AT), (601_611, 335), at(stands), chance);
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
}
