// SPDX-License-Identifier: AGPL-3.0-only
//! The elements of the Sorcerer: landed hits charge fire, ice and arcane, and two charged
//! elements open the Fusion skill of their pair.
//!
//! A third element drives out the older one of the two, unless Mana Boost II holds all three
//! together for Elemental Fusion. Fusion skills spend everything
//! (`combat/skills/elements.tsv`, `combat/skills/fusions.tsv`).

use super::*;
use tera_assets::{Fusion, constant, effects::AbnormalityEffectType, fusions};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Elements {
    charged: [bool; 3],
    /// The one of the pair that goes when the third comes.
    older: Option<usize>,
}

impl Elements {
    /// The gauge of the client: fire, ice and arcane. One hit fills an element.
    pub fn gauge(&self) -> [u32; 3] {
        let full = constant("element_full") as u32;
        self.charged.map(|charged| if charged { full } else { 0 })
    }

    /// The Fusion that belongs to the charged elements.
    fn opens(&self) -> Option<Fusion> {
        let mut missing = (0..3).filter(|&element| !self.charged[element]);
        let lacks = missing.next();
        if missing.next().is_some() {
            return None;
        }
        fusions().iter().find(|it| it.lacks == lacks).copied()
    }

    /// Charges the element at `new` and tells which Fusion that opens or keeps open. `three`
    /// lets all of them stay, but then a pair opens nothing.
    fn charge(&mut self, new: usize, three: bool) -> Option<Fusion> {
        self.charged[new] = true;
        let full = self.charged == [true; 3];
        if three {
            return full.then(|| self.opens())?;
        }
        if full {
            self.charged[self.older.filter(|&older| older != new)?] = false;
        }
        self.older = (0..3).find(|&element| element != new && self.charged[element]);
        self.opens()
    }
}

fn is_pair(id: u32) -> bool {
    let mut pairs = fusions().iter().filter(|fusion| fusion.lacks.is_some());
    pairs.any(|fusion| fusion.abnormality == id)
}

impl Visit {
    /// Charges the element of a skill that hit.
    pub(super) fn charge_element(
        &mut self,
        catalog: &RuntimeCatalog,
        skill_id: u32,
    ) -> io::Result<Vec<Vec<u8>>> {
        let Some(element) = tera_assets::skill_element(self.template_id(), skill_id) else {
            return Ok(Vec::new());
        };
        let passivity = constant("element_passivity") as i32;
        if !self.active_passivity_ids().contains(&passivity) {
            return Ok(Vec::new());
        }
        let three = self.carries(AbnormalityEffectType::ThreeElements);
        let before = self.combat.elements;
        let opened = self.combat.elements.charge(element, three);
        let mut frames = Vec::new();
        if let Some(fusion) = opened {
            // The third element took the place of the older one: the pair before is closed.
            frames.extend(self.end_abnormalities(|id| is_pair(id) && id != fusion.abnormality)?);
        }
        if before != self.combat.elements {
            frames.push(self.build_stat_update().encode()?);
        }
        if let Some(Fusion { abnormality, .. }) = opened
            && let Some(duration) = catalog.abnormality_duration(abnormality)
        {
            frames.extend(self.apply_abnormality(abnormality, duration)?);
        }
        Ok(frames)
    }

    /// The Fusion that `skill_id` is for the class of the character.
    fn fusion(&self, skill_id: u32) -> Option<&'static Fusion> {
        let class = self.character().Class;
        let mut fusions = fusions().iter();
        fusions.find(|it| it.class == class && it.skill == skill_id)
    }

    /// Whether `skill_id` is no Fusion, or one that is open.
    pub(super) fn may_fuse(&self, skill_id: u32) -> bool {
        self.fusion(skill_id)
            .is_none_or(|it| self.can_inspect_abnormality(self.game_id(), it.abnormality))
    }

    /// Starting a Fusion skill spends the elements.
    pub(super) fn spend_elements(&mut self, skill_id: u32) -> io::Result<Vec<Vec<u8>>> {
        if self.fusion(skill_id).is_some() {
            self.clear_elements()
        } else {
            Ok(Vec::new())
        }
    }

    /// Mana Boost II came or went: the elements start anew, and no pair stays. An open Elemental
    /// Fusion does.
    pub(crate) fn restart_elements(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = self.end_abnormalities(is_pair)?;
        frames.extend(self.clear_elements()?);
        Ok(frames)
    }

    /// The Fusion of `abnormality` closed. The elements that opened it go with it, but not those
    /// charged since.
    pub(crate) fn fusion_closed(&mut self, abnormality: u32) -> io::Result<Vec<Vec<u8>>> {
        let opens = self.combat.elements.opens();
        if opens.is_some_and(|fusion| fusion.abnormality == abnormality) {
            self.clear_elements()
        } else {
            Ok(Vec::new())
        }
    }

    fn clear_elements(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let before = std::mem::take(&mut self.combat.elements);
        if before.gauge() == [0; 3] {
            return Ok(Vec::new());
        }
        Ok(vec![self.build_stat_update().encode()?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRE: usize = 0;
    const ICE: usize = 1;
    const ARCANE: usize = 2;

    fn charge(elements: &mut Elements, new: usize, three: bool) -> u32 {
        let opened = elements.charge(new, three);
        opened.map_or(0, |fusion| fusion.abnormality)
    }

    #[test]
    fn two_elements_open_their_fusion_whichever_comes_first() {
        for (first, second, abnormality, skill) in [
            (FIRE, ICE, 502_020, 360_200),
            (ICE, FIRE, 502_020, 360_200),
            (FIRE, ARCANE, 502_030, 360_300),
            (ARCANE, FIRE, 502_030, 360_300),
            (ICE, ARCANE, 502_040, 360_400),
            (ARCANE, ICE, 502_040, 360_400),
        ] {
            let mut elements = Elements::default();
            assert_eq!(elements.charge(first, false), None);
            assert_eq!(elements.charge(first, false), None);
            let opened = elements.charge(second, false).unwrap();
            assert_eq!((opened.abnormality, opened.skill), (abnormality, skill));
            // The same pair again renews it.
            assert_eq!(elements.charge(second, false), Some(opened));
        }
    }

    #[test]
    fn the_third_element_drives_out_the_older_one() {
        let mut elements = Elements::default();
        charge(&mut elements, FIRE, false);
        charge(&mut elements, ICE, false);
        assert_eq!(charge(&mut elements, ARCANE, false), 502_040);
        assert_eq!(elements.gauge(), [0, 4, 4]);
        // Ice hits again, so arcane is the older one now.
        assert_eq!(charge(&mut elements, ICE, false), 502_040);
        assert_eq!(charge(&mut elements, FIRE, false), 502_020);
        assert_eq!(elements.gauge(), [4, 4, 0]);
    }

    #[test]
    fn mana_boost_holds_all_three_and_opens_no_pair() {
        let mut elements = Elements::default();
        assert_eq!(charge(&mut elements, FIRE, true), 0);
        assert_eq!(charge(&mut elements, ARCANE, true), 0);
        assert_eq!(charge(&mut elements, ICE, true), 502_050);
        assert_eq!(charge(&mut elements, ICE, true), 502_050);
        assert_eq!(elements.gauge(), [4, 4, 4]);
        // Without it two of them belong to a pair again.
        assert_eq!(elements.opens().unwrap().skill, 360_600);
    }
}
