// SPDX-License-Identifier: AGPL-3.0-only
//! What classes deal to monsters and take from them once the damage formula is done.

use crate::table::rows;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The number of players a monster is made for. It picks the class ratios.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum EnemyTier {
    #[default]
    Solo,
    LightParty,
    Elite,
}

impl EnemyTier {
    fn parse(text: &str) -> Self {
        match text {
            "solo" => Self::Solo,
            "light_party" => Self::LightParty,
            "elite" => Self::Elite,
            _ => panic!("invalid enemy tier {text}"),
        }
    }
}

/// The tier of an NPC template. Monsters that are not `elite` are for one player; some elite
/// ones are for one player or a light party (`combat/npc/elite_tiers.tsv`).
pub fn enemy_tier(hunting_zone_id: u16, template_id: u32, elite: bool) -> EnemyTier {
    static TABLE: OnceLock<HashMap<(u16, u32), EnemyTier>> = OnceLock::new();
    if !elite {
        return EnemyTier::Solo;
    }
    TABLE
        .get_or_init(|| {
            rows(crate::tables::NPC_ELITE_TIERS)
                .flat_map(|row| {
                    let tier = EnemyTier::parse(row.text(0));
                    super::landing::npcs(&row, 1)
                        .into_iter()
                        .map(move |npc| (npc, tier))
                })
                .collect()
        })
        .get(&(hunting_zone_id, template_id))
        .copied()
        .unwrap_or(EnemyTier::Elite)
}

/// Multipliers of the damage a class deals to monsters and takes from them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageRatio {
    pub dealt: f64,
    pub taken: f64,
}

const NEUTRAL: DamageRatio = DamageRatio {
    dealt: 1.0,
    taken: 1.0,
};

/// Ratios of `class` against monsters of `tier` (`combat/classes/damage_ratios.tsv`).
pub fn damage_ratio(class: i32, tier: EnemyTier) -> DamageRatio {
    static TABLE: OnceLock<HashMap<(i32, EnemyTier), DamageRatio>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::CLASS_DAMAGE_RATIOS)
                .map(|row| {
                    let ratio = DamageRatio {
                        dealt: row.get(2),
                        taken: row.get(3),
                    };
                    ((row.get(0), EnemyTier::parse(row.text(1))), ratio)
                })
                .collect()
        })
        .get(&(class, tier))
        .copied()
        .unwrap_or(NEUTRAL)
}

/// Ratios of `class` at `level` against every monster (`combat/classes/level_balance.tsv`); 1
/// where the table has no row, as from level 61 on.
pub fn level_balance(class: i32, level: i32) -> DamageRatio {
    static TABLE: OnceLock<Vec<(i32, std::ops::RangeInclusive<i32>, DamageRatio)>> =
        OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::CLASS_LEVEL_BALANCE)
                .map(|row| {
                    let ratio = DamageRatio {
                        dealt: row.get(3),
                        taken: row.get(4),
                    };
                    (row.get(0), row.get(1)..=row.get(2), ratio)
                })
                .collect()
        })
        .iter()
        .find(|(of, levels, _)| *of == class && levels.contains(&level))
        .map_or(NEUTRAL, |&(.., ratio)| ratio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_need_the_elite_flag() {
        // Bahaar, a light party monster and a solo one, each with and without the flag.
        assert_eq!(enemy_tier(444, 2000, true), EnemyTier::Elite);
        assert_eq!(enemy_tier(3, 10, true), EnemyTier::LightParty);
        assert_eq!(enemy_tier(7, 1000, true), EnemyTier::Solo);
        for (zone, template) in [(444, 2000), (3, 10), (7, 1000)] {
            assert_eq!(enemy_tier(zone, template, false), EnemyTier::Solo);
        }
    }

    #[test]
    fn every_class_has_ratios() {
        for class in 0..13 {
            for tier in [EnemyTier::Solo, EnemyTier::LightParty, EnemyTier::Elite] {
                assert!(damage_ratio(class, tier).taken > 1.0);
            }
        }
        let of = |class, tier| {
            let ratio = damage_ratio(class, tier);
            (ratio.dealt, ratio.taken)
        };
        assert_eq!(of(0, EnemyTier::Elite), (1.0, 1.34));
        assert_eq!(of(1, EnemyTier::Elite), (1.5, 1.23));
        assert_eq!(of(6, EnemyTier::Solo), (4.5, 1.07));
        assert_eq!(of(7, EnemyTier::LightParty), (6.0, 1.19));
    }

    #[test]
    fn low_levels_are_balanced_by_class() {
        assert_eq!(level_balance(0, 22).dealt, 1.44);
        assert_eq!(level_balance(0, 23).dealt, 1.32);
        assert_eq!(level_balance(3, 5).taken, 1.0);
        assert_eq!(level_balance(3, 6).taken, 1.3);
        assert_eq!(level_balance(0, 60).dealt, 1.03);
        assert_eq!(level_balance(0, 61), NEUTRAL);
        assert_eq!(level_balance(9, 20), NEUTRAL);
    }
}
