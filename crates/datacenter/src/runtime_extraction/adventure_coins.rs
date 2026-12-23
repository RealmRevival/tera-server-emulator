// SPDX-License-Identifier: AGPL-3.0-only
//! Adventure coins from `ActPoint` and `DungeonConstraint`.

use std::io;

use crate::{AdventureCoins, CoinLevel, Document};

use super::{fields, sheets};

pub(crate) fn adventure_coins(doc: &Document) -> io::Result<AdventureCoins> {
    let mut coins = AdventureCoins::default();
    for sheet in sheets(doc, "ActPoint")? {
        for system in doc.children(sheet)? {
            for row in doc.children(system)? {
                let row = fields(doc, Some(row))?;
                coins.levels.push(CoinLevel {
                    level: row.integer("level", 0),
                    most: row.integer("maxActPoint", 0),
                    growth: row.integer("pointRecoveryRate", 0),
                });
            }
        }
    }
    coins.levels.sort_by_key(|row| row.level);
    for sheet in sheets(doc, "DungeonConstraint")? {
        for list in doc.children(sheet)? {
            for entry in doc.children(list)? {
                let entry = fields(doc, Some(entry))?;
                let price = entry.integer("requiredActPoint", 0);
                if price > 0 {
                    let continent = entry.integer("continentId", 0);
                    coins.prices.insert(continent, price);
                }
            }
        }
    }
    Ok(coins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Value::Integer,
        runtime_extraction::vanguard::tests::{Row, document},
    };

    #[test]
    fn coins_by_level_and_the_price_of_runs() {
        let level = |level, most, growth| {
            let attrs = vec![
                ("level", Integer(level)),
                ("maxActPoint", Integer(most)),
                ("pointRecoveryRate", Integer(growth)),
                ("maxActPointForAccountTrait", Integer(2_400)),
            ];
            Row("ActPointData", attrs, vec![])
        };
        let entry = |continent, coins| {
            let attrs = vec![
                ("continentId", Integer(continent)),
                ("requiredActPoint", Integer(coins)),
            ];
            Row("Constraint", attrs, vec![])
        };
        let system = Row(
            "ActPointSystem",
            vec![("id", Integer(1))],
            vec![level(2, 1_400, 4), level(1, 1_400, 3)],
        );
        let entries = Row(
            "ConstraintList",
            vec![],
            vec![entry(9087, 40), entry(9069, 0)],
        );
        let doc = document(Row(
            "",
            vec![],
            vec![
                Row("ActPoint", vec![], vec![system]),
                Row("DungeonConstraint", vec![], vec![entries]),
            ],
        ));
        let coins = adventure_coins(&doc).unwrap();
        let levels: Vec<_> = coins
            .levels
            .iter()
            .map(|row| (row.level, row.growth))
            .collect();
        assert_eq!(levels, [(1, 3), (2, 4)]);
        assert_eq!(coins.level(1).most, 1_400);
        assert_eq!(coins.prices.into_iter().collect::<Vec<_>>(), [(9087, 40)]);
    }
}
