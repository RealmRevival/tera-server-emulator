// SPDX-License-Identifier: AGPL-3.0-only
//! What changes the options of gear: what pays for the lines a player chooses
//! (`UnidentifiedItemData`), and the tokens that draw new ones (`RandomOptionChangeData`).

use super::*;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct OptionChanges {
    /// Materials a changed line costs (`UnidentifyMaterial@defaultMaterialCount`).
    pub materials_per_line: u32,
    /// Items that count as such a material. The data lists the tokens among them too, but the
    /// client does not count those, so they are left out.
    pub materials: Vec<u32>,
    pub tokens: Vec<OptionToken>,
}

impl OptionChanges {
    pub fn token(&self, item: u32) -> Option<&OptionToken> {
        self.tokens.iter().find(|token| token.item == item)
    }
}

/// An item that draws new options (`Token`).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct OptionToken {
    pub item: u32,
    pub kind: TokenKind,
    /// Copies one use takes.
    pub amount: u32,
    /// Only for gear bound to its owner (`conditionEquip`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bound_only: bool,
    /// What each line that shall stay costs: item and amount.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock: Option<(u32, u32)>,
    pub groups: Vec<TokenGroup>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum TokenKind {
    /// Draws the item it becomes, then all of its options.
    All,
    /// Draws all options again.
    Options,
    /// Draws all options again but the locked ones.
    Unlocked,
    /// Leads to the item with one more option, which keeps the options it had. Unknown: the one
    /// token of this kind that names several results with chances, none to three options.
    Lines,
}

impl TokenKind {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "changeAll" => Self::All,
            "changeOption" => Self::Options,
            "changeOptionLock" => Self::Unlocked,
            "changeLine" => Self::Lines,
            // `increaseLine` is for the gear of `RandomEquipmentTemplate`, which has no options.
            _ => return None,
        })
    }
}

impl OptionToken {
    /// The group that lists `item`.
    pub fn group(&self, item: u32) -> Option<&TokenGroup> {
        self.groups.iter().find(|group| group.items.contains(&item))
    }
}

/// Gear a token works on, and what it becomes with which chance. Without results it stays what
/// it is.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct TokenGroup {
    pub items: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<(u32, f64)>,
}

impl TokenGroup {
    /// What `item` becomes for a `roll` from 0 up to 1.
    pub fn result(&self, item: u32, roll: f64) -> u32 {
        let mut reached = 0.0;
        for &(result, chance) in &self.results {
            reached += chance;
            if roll < reached {
                return result;
            }
        }
        // The chances add up to 1 but for rounding.
        self.results.last().map_or(item, |&(result, _)| result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_follows_the_chances_in_their_order() {
        // Kaia's Soul: no, one, two or three options.
        let group = TokenGroup {
            items: vec![1, 2, 3, 4],
            results: vec![(1, 0.39), (2, 0.38), (3, 0.21), (4, 0.02)],
        };
        for (roll, result) in [
            (0.0, 1),
            (0.3899, 1),
            (0.3901, 2),
            (0.7699, 2),
            (0.7701, 3),
            (0.9799, 3),
            (0.9801, 4),
            (0.999_999, 4),
            (1.0, 4),
        ] {
            assert_eq!(group.result(2, roll), result, "{roll}");
        }
        let same = TokenGroup {
            items: vec![1],
            results: Vec::new(),
        };
        assert_eq!(same.result(1, 0.5), 1);
    }
}
