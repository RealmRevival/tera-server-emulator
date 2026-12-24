// SPDX-License-Identifier: AGPL-3.0-only
//! What scrolls, food and other boosts add to experience, gold, points and loot.

use super::*;
use tera_assets::effects::{AbnormalityEffectType, PassivityEffectType};

/// What the abnormalities `ids` make of `effect`: their shares add up, and each counts once
/// whatever its stacks.
fn factor(
    catalog: &RuntimeCatalog,
    ids: impl Iterator<Item = u32>,
    effect: AbnormalityEffectType,
) -> f64 {
    let shares = ids.filter_map(|id| catalog.abnormality_effect_value(id, effect));
    (1.0 + shares.map(|value| f64::from(value) - 1.0).sum::<f64>()).max(0.0)
}

/// How likely loot is for one player: only the strongest boost counts, and none lowers it.
fn loot_chance(catalog: &RuntimeCatalog, ids: impl Iterator<Item = u32>) -> f64 {
    let effect = AbnormalityEffectType::LootChance;
    let values = ids.filter_map(|id| catalog.abnormality_effect_value(id, effect));
    values.map(f64::from).fold(1.0, f64::max)
}

/// The IDs of what still runs.
fn running(active: &HashMap<u32, Instant>) -> impl Iterator<Item = u32> {
    let now = Instant::now();
    let left = active.iter().filter(move |&(_, &until)| until > now);
    left.map(|(&id, _)| id)
}

impl Visit {
    /// Multiplier that running abnormalities give `effect`. Cards raise the polishing
    /// experience too, and their shares join the same sum.
    pub(crate) fn boost(&self, effect: AbnormalityEffectType) -> f64 {
        let own = factor(&self.catalog, running(&self.abnormalities.active), effect);
        match effect {
            AbnormalityEffectType::PolishingExp => {
                own + self.passive_share(PassivityEffectType::PolishingExpGain) - 1.0
            }
            _ => own,
        }
    }

    /// Multiplier of the healing by the character's skills (164); several multiply.
    pub(crate) fn healing_given(&self) -> f64 {
        let effect = AbnormalityEffectType::HealingGiven;
        let ids = running(&self.abnormalities.active);
        ids.filter_map(|id| self.catalog.abnormality_effect_value(id, effect))
            .map(f64::from)
            .product()
    }

    /// `amount` with the boosts for `effect`.
    pub(crate) fn boosted(&self, amount: i64, effect: AbnormalityEffectType) -> i64 {
        // The client data holds single precision shares: 1.3 must not make 129 of 100.
        (amount as f64 * self.boost(effect) + 1e-3) as i64
    }

    /// How much more likely loot is when this player kills something: the average of the living
    /// party in the same space.
    pub(super) fn party_loot_chance(&self, owners: &[super::kills::Owner]) -> f64 {
        let own = loot_chance(&self.catalog, running(&self.abnormalities.active));
        let online = self.online.lock();
        let me = self.character().Id;
        let alive = owners.iter().filter(|one| one.alive && one.id != me);
        let players = alive.filter_map(|member| online.players.get(&member.id));
        let (mut sum, mut count) = (own, 1.0);
        for player in players {
            sum += loot_chance(&self.catalog, running(&player.abnormalities));
            count += 1.0;
        }
        sum / count
    }
}
