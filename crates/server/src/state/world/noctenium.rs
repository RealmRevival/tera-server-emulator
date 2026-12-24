// SPDX-License-Identifier: AGPL-3.0-only
//! Noctenium: what an infusion or an elixir adds to single skills.
//!
//! A cast decides and pays when it starts. Whatever comes of it later, a shot in flight or a
//! debuff that follows, has the bonus of its cast, also when the last infusion is gone by then.

use std::collections::VecDeque;

use tera_assets::{InfusionItem, NocteniumEffect, effects::AbnormalityEffectType};

use super::*;

/// So many casts are remembered: a shot outlives no more later ones.
const CASTS: usize = 16;

/// Multipliers of one cast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Infused {
    pub(crate) speed: f64,
    pub(crate) damage: f64,
    pub(crate) healing: f64,
    pub(crate) aggro: f64,
    pub(crate) duration: f64,
}

impl Default for Infused {
    fn default() -> Self {
        Self {
            speed: 1.0,
            damage: 1.0,
            healing: 1.0,
            aggro: 1.0,
            duration: 1.0,
        }
    }
}

#[derive(Default)]
pub(crate) struct Noctenium {
    /// What the last cast has.
    now: Infused,
    casts: VecDeque<(u32, Infused)>,
    /// The variation and the infusion the client was told of.
    told: Option<(u32, Option<InfusionItem>)>,
}

/// Where noctenium comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Source {
    /// Every use takes some of the item.
    Infusion(InfusionItem),
    /// An elixir takes nothing.
    Elixir,
}

impl Infused {
    /// The bonus for `skill` of the character `template`, and how many infusions it takes.
    pub(crate) fn of(template: u32, skill: u32, variation: u32) -> (Self, u32) {
        let (mut infused, mut cost) = (Self::default(), 0);
        for bonus in tera_assets::noctenium(template, skill) {
            let more = tera_assets::noctenium_variation(variation, bonus.effect);
            let share = 1.0 + bonus.rate * more;
            match bonus.effect {
                NocteniumEffect::Speed => infused.speed *= 1.0 + (bonus.rate - 1.0) * more,
                NocteniumEffect::Damage => infused.damage *= share,
                NocteniumEffect::Healing => infused.healing *= share,
                NocteniumEffect::Aggro => infused.aggro *= share,
                NocteniumEffect::Duration => infused.duration *= share,
                // Nobody pays for what does nothing.
                NocteniumEffect::Overcharge => continue,
            }
            cost += bonus.cost;
        }
        (infused, cost)
    }
}

impl Visit {
    /// The first value a running abnormality has for `effect`.
    fn noctenium_value(&self, effect: AbnormalityEffectType) -> Option<(u32, f32)> {
        let mut running = self.active_abnormalities().into_iter();
        running.find_map(|(id, _)| Some((id, self.catalog.abnormality_effect_value(id, effect)?)))
    }

    pub(crate) fn noctenium_source(&self) -> Option<Source> {
        if self
            .noctenium_value(AbnormalityEffectType::FreeNoctenium)
            .is_some()
        {
            return Some(Source::Elixir);
        }
        let (id, _) = self.noctenium_value(AbnormalityEffectType::Noctenium)?;
        tera_assets::infusion_of_abnormality(id).map(Source::Infusion)
    }

    pub(crate) fn noctenium_variation(&self) -> u32 {
        self.noctenium_value(AbnormalityEffectType::NocteniumVariation)
            .map_or(0, |(_, variation)| variation as u32)
    }

    /// The cast `action`, which starts now, has this bonus.
    pub(crate) fn infuse_cast(&mut self, action: u32, infused: Infused) {
        self.noctenium.now = infused;
        if infused == Infused::default() {
            return;
        }
        if self.noctenium.casts.len() == CASTS {
            self.noctenium.casts.pop_front();
        }
        self.noctenium.casts.push_back((action, infused));
    }

    /// What noctenium gives the last cast.
    pub(crate) fn infused_now(&self) -> Infused {
        self.noctenium.now
    }

    /// What noctenium gives the cast `action`.
    pub(crate) fn infused(&self, action: Option<u32>) -> Infused {
        let mut casts = self.noctenium.casts.iter().rev();
        casts
            .find(|&&(id, _)| Some(id) == action)
            .map_or_else(Infused::default, |&(_, infused)| infused)
    }

    /// What the client has not heard yet: its variation, and an infusion that is new to it.
    pub(crate) fn noctenium_news(&mut self) -> io::Result<(Vec<Vec<u8>>, Option<InfusionItem>)> {
        let item = match self.noctenium_source() {
            Some(Source::Infusion(item)) => Some(item),
            _ => None,
        };
        let now = (self.noctenium_variation(), item);
        let (variation, known) = self.noctenium.told.replace(now).unwrap_or_default();
        let mut frames = Vec::new();
        if now.0 != variation {
            let info = S_NOCTAN_VARIATION_INFO {
                Active: now.0 != 0,
                Variation: now.0 as i32,
            };
            frames.push(info.encode()?);
        }
        Ok((frames, item.filter(|_| item != known)))
    }

    /// The client starts on a new map without what it knew.
    pub(super) fn forget_noctenium_news(&mut self) {
        self.noctenium.told = None;
    }
}
