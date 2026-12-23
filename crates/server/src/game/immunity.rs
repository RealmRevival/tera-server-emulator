// SPDX-License-Identifier: AGPL-3.0-only
//! What the immunity effects of abnormalities (type 245) protect their holder from.
//!
//! The effect's `method` is a bit mask, and the masks of all running abnormalities work
//! together. "Retaliate" (16) still takes damage; "Stone Skin" (9 = 1 + 8) ignores attacks and
//! debuffs.

use tera_datacenter::RuntimeCatalog;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Immunity(u32);

impl Immunity {
    const ATTACKS: u32 = 1;
    /// Damage of hits, periodic effects and ending abnormalities.
    const DAMAGE: u32 = 2;
    const ABNORMALITIES: u32 = 4;
    const DEBUFFS: u32 = 8;
    const CONTROL: u32 = 16;
    const HIT_DAMAGE: u32 = 64;

    /// The immunities of all `running` abnormalities.
    pub fn of(catalog: &RuntimeCatalog, running: impl IntoIterator<Item = u32>) -> Self {
        running
            .into_iter()
            .map(|id| Self(catalog.abnormality_immunity(id)))
            .collect()
    }

    /// An immunity against the HP loss of hits.
    #[cfg(test)]
    pub fn unharmed() -> Self {
        Self(Self::HIT_DAMAGE)
    }

    fn has(self, bits: u32) -> bool {
        self.0 & bits != 0
    }

    /// An attack passes as if it had missed: no damage, reaction or abnormality.
    pub fn ignores_attacks(self) -> bool {
        self.has(Self::ATTACKS)
    }

    /// A hit lands and drains shields, but takes no HP.
    pub fn blocks_hit_damage(self) -> bool {
        self.has(Self::DAMAGE | Self::HIT_DAMAGE)
    }

    /// Periodic effects and ending abnormalities drain shields, but take no HP.
    pub fn blocks_periodic_damage(self) -> bool {
        self.has(Self::DAMAGE)
    }

    /// Hits do not push, stagger, knock down or launch the holder.
    pub fn blocks_reactions(self) -> bool {
        self.has(Self::CONTROL)
    }

    /// Whether the holder refuses an abnormality of a skill without anybody being told: all of
    /// them, or those that take control of it.
    pub fn refuses_silently(self, takes_control: bool) -> bool {
        self.has(Self::ABNORMALITIES) || (takes_control && self.has(Self::CONTROL))
    }

    pub fn refuses_debuffs(self) -> bool {
        self.has(Self::DEBUFFS)
    }

    /// Whether the holder refuses abnormality `id` of an enemy's skill.
    pub fn refuses(self, catalog: &RuntimeCatalog, id: u32) -> bool {
        self.has(Self::ABNORMALITIES)
            || (self.has(Self::DEBUFFS) && !catalog.abnormality_is_buff(id))
            || (self.has(Self::CONTROL) && catalog.abnormality_takes_control(id))
    }
}

impl FromIterator<Immunity> for Immunity {
    fn from_iter<T: IntoIterator<Item = Immunity>>(all: T) -> Self {
        Self(all.into_iter().fold(0, |mask, each| mask | each.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_bit_protects_from_its_own_threat() {
        let what = |mask| {
            let immunity = Immunity(mask);
            [
                immunity.ignores_attacks(),
                immunity.blocks_hit_damage(),
                immunity.blocks_periodic_damage(),
                immunity.blocks_reactions(),
            ]
        };
        assert_eq!(what(0), [false; 4]);
        assert_eq!(what(9), [true, false, false, false]);
        assert_eq!(what(10), [false, true, true, false]);
        assert_eq!(what(16), [false, false, false, true]);
        assert_eq!(what(64), [false, true, false, false]);
    }

    #[test]
    fn stuns_debuffs_and_everything_are_refused_by_different_bits() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(
            temp.path().join("abnormalities.json"),
            r#"[
                {"Id":1,"DurationMs":1000,"TooltipValues":[{"EffectType":211,"Value":0}]},
                {"Id":2,"DurationMs":1000,"StatEffects":[{"Type":5,"Method":3,"Value":0.5}]},
                {"Id":3,"DurationMs":1000,"IsBuff":true}
            ]"#,
        )
        .unwrap();
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let refused = |mask| [1, 2, 3].map(|id| Immunity(mask).refuses(&catalog, id));
        assert_eq!(refused(3), [false, false, false]);
        assert_eq!(refused(16), [true, false, false]);
        assert_eq!(refused(8), [true, true, false]);
        assert_eq!(refused(4), [true, true, true]);
    }
}
