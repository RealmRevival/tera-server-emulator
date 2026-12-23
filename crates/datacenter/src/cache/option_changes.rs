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
    /// Draws the item it becomes, which keeps the options it had and draws the rest.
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

/// Gear a token works on, and what it becomes with which chance. Without results it stays what
/// it is.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct TokenGroup {
    pub items: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<(u32, f64)>,
}
