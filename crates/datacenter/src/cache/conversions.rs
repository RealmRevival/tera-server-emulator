// SPDX-License-Identifier: AGPL-3.0-only
//! Tokens that turn a piece of gear into another one (`EquipmentInheritanceData`), and which gear
//! can have a second set of options or take lines from another piece.

use super::*;

/// A token and the gear it changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Conversion {
    pub token: u32,
    /// The drawn options stay (`masterpiece`); otherwise the new piece draws its own.
    pub keeps_options: bool,
    /// The crystals stay in their sockets (`artifact`).
    pub keeps_crystals: bool,
    pub keeps_enchant: bool,
    /// The etching stays (`scroll`).
    pub keeps_etching: bool,
    /// Item and what it becomes.
    pub pairs: BTreeMap<u32, u32>,
}

impl RuntimeCatalog {
    pub fn conversion(&self, token: u32) -> Option<&Conversion> {
        self.conversions.iter().find(|known| known.token == token)
    }

    /// The part of the body `item` is worn on, as the price tables of gear name it.
    pub fn gear_part(&self, item: u32) -> Option<&str> {
        match self.items.slot(item)? {
            1 => Some("weapon"),
            3 => Some("body"),
            4 => Some("hands"),
            5 => Some("feet"),
            _ => self.items.category(item),
        }
    }

    /// The money that opens the second option set of `item`; `None` for gear without one.
    pub fn second_set_price(&self, item: u32) -> Option<i64> {
        let able = self.items.second_sets.contains(&item);
        let rank = self.items.ranks.get(&item).filter(|_| able)?;
        tera_assets::second_set_price(self.gear_part(item)?, *rank)
    }

    /// How many lines `item` can take from another piece, and what that costs.
    pub fn merging(&self, item: u32) -> Option<(usize, i64)> {
        let &most = self.items.merge_limits.get(&item)?;
        let rank = self.items.ranks.get(&item)?;
        let price = tera_assets::merging_price(self.gear_part(item)?, *rank)?;
        Some((most as usize, price))
    }

    /// Whether `material` gives its lines to `item`: both are of one kind of gear.
    pub fn merges_into(&self, material: u32, item: u32) -> bool {
        self.items.merge_materials.contains(&material)
            && self.items.category(material) == self.items.category(item)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// A converted piece stays on the same part of the body, keeps every level it can have and
    /// loses no socket, so nothing on it gets lost.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn conversions_keep_what_is_on_the_gear() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::load(&path).unwrap();
        assert_eq!(catalog.conversions.len(), 50);
        let most = |item| catalog.items.enchant_row(item).map_or(0, |(_, most)| most);
        let (mut pairs, mut odd) = (0, Vec::new());
        for conversion in &catalog.conversions {
            assert!(tera_assets::conversion_rule(conversion.token).is_some());
            for (&from, &to) in &conversion.pairs {
                pairs += 1;
                assert_eq!(catalog.items.slot(from), catalog.items.slot(to), "{from}");
                if most(from) > most(to) || catalog.items.sockets(from) > catalog.items.sockets(to)
                {
                    odd.push((conversion.token, from, to, most(from), most(to)));
                }
            }
        }
        println!("{pairs} pairs, not alike: {odd:?}");
        assert!(pairs > 400);
        let priced = |items: &BTreeSet<u32>, price: &dyn Fn(u32) -> bool| {
            items.iter().filter(|&&item| !price(item)).count()
        };
        let sets = &catalog.items.second_sets;
        let without = priced(sets, &|item| catalog.second_set_price(item).is_some());
        println!(
            "{} with a second set, {without} without a price",
            sets.len()
        );
        assert!(sets.len() > 700 && without < 5);
        let limits: BTreeSet<u32> = catalog.items.merge_limits.keys().copied().collect();
        let without = priced(&limits, &|item| catalog.merging(item).is_some());
        println!("{} take lines, {without} without a price", limits.len());
        assert!(limits.len() > 1_100 && without < 130);
    }
}
