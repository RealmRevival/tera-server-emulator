// SPDX-License-Identifier: AGPL-3.0-only
//! Items that change how a character or its clothes look.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// What a voucher changes (`ItemData@combatItemType`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum LookVoucher {
    Name,
    Appearance,
    Race,
    Gender,
}

impl LookVoucher {
    pub(crate) fn parse(kind: &str) -> Option<Self> {
        Some(match kind {
            "CHANGE_NAME" => Self::Name,
            "CHANGE_LOOKS" => Self::Appearance,
            "CHANGE_RACE" => Self::Race,
            "CHANGE_GENDER" => Self::Gender,
            _ => return None,
        })
    }
}

/// Who chooses the colour of a dye (`ChangeColorListData@selectOption`).
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum DyeChoice {
    /// The player, from the list.
    #[default]
    Select,
    /// The player, from all colours.
    Free,
    Random,
}

impl DyeChoice {
    pub(crate) fn parse(option: &str) -> Option<Self> {
        Some(match option {
            "select" => Self::Select,
            "free" => Self::Free,
            "random" => Self::Random,
            _ => return None,
        })
    }
}

/// What a dye does (`ChangeColorListData`).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct DyeList {
    pub choice: DyeChoice,
    /// The colours of the list as packets have them.
    pub colours: Vec<u32>,
    /// How long the colour stays; for good without a number.
    #[serde(default)]
    pub hours: Option<u32>,
}

impl DyeList {
    /// The colour that a request for `wanted` gets, if any: it may name one that is not listed.
    pub fn nearest(&self, wanted: u32) -> Option<u32> {
        if self.choice != DyeChoice::Select {
            return (wanted != 0).then_some(wanted);
        }
        let distance = |colour: &u32| -> u32 {
            let parts = colour.to_le_bytes().into_iter().zip(wanted.to_le_bytes());
            parts
                .map(|(one, other)| u32::from(one.abs_diff(other)))
                .sum()
        };
        self.colours.iter().copied().min_by_key(distance)
    }
}

/// The brightness of dyed clothes (`ChangeColorData`).
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Brightness {
    pub(crate) most: f32,
    /// Of a colour that is drawn.
    pub(crate) drawn: f32,
    /// The least of each part of such a colour, of 255.
    pub(crate) least_part: u8,
}

impl Default for Brightness {
    fn default() -> Self {
        Self {
            most: 10.0,
            drawn: 2.5,
            least_part: 25,
        }
    }
}

impl Brightness {
    /// A colour as packets have it: blue, green and red, scaled to the brightest of them, and that
    /// one's share of the most there is.
    pub(crate) fn pack(self, parts: [f32; 3]) -> u32 {
        let [red, green, blue] = parts;
        let bright = red.max(green).max(blue).max(1.0).min(self.most);
        let scale = 1.0 / bright;
        let part = |value: f32| (scale * value * 255.0) as u8;
        let share = (bright / self.most * 255.0) as u8;
        u32::from_le_bytes([part(blue), part(green), part(red), share])
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct Looks {
    #[serde(default)]
    pub(crate) vouchers: BTreeMap<u32, LookVoucher>,
    /// The list of each dye (`ItemData@linkChangeColorListId`).
    #[serde(default)]
    pub(crate) dyes: BTreeMap<u32, u32>,
    #[serde(default)]
    pub(crate) dye_lists: BTreeMap<u32, DyeList>,
    #[serde(default)]
    pub(crate) brightness: Brightness,
    /// What takes a dye (`ItemData@changeColorEnable`).
    #[serde(default)]
    pub(crate) dyeable: BTreeSet<u32>,
}

impl Looks {
    pub fn voucher(&self, item: u32) -> Option<LookVoucher> {
        self.vouchers.get(&item).copied()
    }

    /// What the dye `item` does.
    pub fn dye(&self, item: u32) -> Option<&DyeList> {
        self.dye_lists.get(self.dyes.get(&item)?)
    }

    pub fn is_dyeable(&self, item: u32) -> bool {
        self.dyeable.contains(&item)
    }

    /// A colour drawn with `roll`, in the steps of the client.
    pub fn drawn(&self, roll: u32) -> u32 {
        let least = self.brightness.least_part;
        let [blue, green, red, bright] = roll.to_le_bytes().map(|part| (part % 25 * 10).max(least));
        let share = self.brightness.drawn.min(self.brightness.most) / self.brightness.most;
        u32::from_le_bytes([blue, green, red, (f32::from(bright) * share) as u8])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_packed_as_the_client_does_it() {
        let brightness = Brightness::default();
        // Dim colours keep their parts, bright ones move into the first byte.
        assert_eq!(brightness.pack([0.69, 0.1, 0.25]), 0x19_AF_19_3F);
        assert_eq!(brightness.pack([3.0, 1.0, 1.27]), 0x4C_FF_55_6B);
        assert_eq!(brightness.pack([20.0, 0.0, 0.0]) >> 24, 0xFF);
    }

    #[test]
    fn a_request_gets_a_colour_of_the_list_and_a_drawn_one_is_never_dark() {
        let mut list = DyeList {
            choice: DyeChoice::Select,
            colours: vec![0x19AF_193F, 0x4CFF_556B],
            hours: Some(1),
        };
        assert_eq!(list.nearest(0x4CFF_556A), Some(0x4CFF_556B));
        assert_eq!(list.nearest(0), Some(0x19AF_193F));
        list.choice = DyeChoice::Free;
        assert_eq!((list.nearest(7), list.nearest(0)), (Some(7), None));
        let looks = Looks::default();
        assert_eq!(looks.drawn(0), 0x0619_1919);
        assert_eq!(looks.drawn(0x1818_1818), 0x3CF0_F0F0);
    }
}
