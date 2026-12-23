// SPDX-License-Identifier: AGPL-3.0-only
//! Adventure coins: how many a character holds, how they grow, and what entries cost.

use super::*;

/// What a character of a level holds and gains (`ActPoint/ActPointData`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct CoinLevel {
    pub level: i32,
    pub most: i32,
    /// Coins every `adventure_coin_growth_sec` seconds; the data does not name the time.
    pub growth: i32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct AdventureCoins {
    /// By level, in order.
    pub levels: Vec<CoinLevel>,
    /// The price of a run by the continent of the dungeon
    /// (`DungeonConstraint@requiredActPoint`); dungeons without one are left out.
    pub prices: BTreeMap<i32, i32>,
}

impl AdventureCoins {
    /// The row of `level`, or of the last level before it.
    pub fn level(&self, level: i32) -> CoinLevel {
        let known = self.levels.iter().take_while(|row| row.level <= level);
        known.last().copied().unwrap_or_default()
    }

    pub fn price(&self, continent: i32) -> i32 {
        self.prices.get(&continent).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_without_a_row_goes_by_the_one_before() {
        let row = |level, most| CoinLevel {
            level,
            most,
            growth: 3,
        };
        let coins = AdventureCoins {
            levels: vec![row(1, 1_000), row(60, 1_400)],
            prices: BTreeMap::from([(9087, 40)]),
        };
        let most = |level| coins.level(level).most;
        assert_eq!(
            [0, 1, 59, 60, 70].map(most),
            [0, 1_000, 1_000, 1_400, 1_400]
        );
        assert_eq!((coins.price(9087), coins.price(9069)), (40, 0));
    }
}
