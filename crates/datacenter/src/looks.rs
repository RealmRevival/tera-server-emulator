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

/// What faces of a race and gender are made of (`PCCustomizePreset`): the numbers that exist.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct FaceParts {
    pub(crate) skins: BTreeSet<u8>,
    pub(crate) hairs: BTreeSet<u8>,
    pub(crate) hair_tones: BTreeSet<u8>,
    /// Decals and decorations of each face.
    pub(crate) faces: BTreeMap<u8, [BTreeSet<u8>; 2]>,
}

/// What a coupon changes (`LookChangeItem@category`).
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum FacePart {
    Hair,
    HairTone,
    Face,
    SkinTone,
}

impl FacePart {
    pub(crate) fn parse(category: &str) -> Option<Self> {
        Some(match category {
            "hair" => Self::Hair,
            "hairtone" => Self::HairTone,
            "face" => Self::Face,
            "skintone" => Self::SkinTone,
            _ => return None,
        })
    }

    /// Its byte in an appearance.
    fn index(self) -> usize {
        match self {
            Self::SkinTone => 1,
            Self::Face => 2,
            Self::Hair => 4,
            Self::HairTone => 5,
        }
    }
}

/// One look that a coupon has, and the hair colour that comes with it, if any.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Style {
    pub id: u8,
    #[serde(default)]
    pub hair_tone: Option<u8>,
}

impl Style {
    /// `appearance` with this style. A new face has neither decal nor decoration: those belong to
    /// the old one.
    pub fn on(self, part: FacePart, mut appearance: [u8; 8]) -> [u8; 8] {
        appearance[part.index()] = self.id;
        if let Some(tone) = self.hair_tone {
            appearance[FacePart::HairTone.index()] = tone;
        }
        if part == FacePart::Face {
            (appearance[3], appearance[7]) = (0, 0);
        }
        appearance
    }

    pub fn is_worn(self, part: FacePart, appearance: [u8; 8]) -> bool {
        appearance[part.index()] == self.id
    }
}

/// A coupon for one part of the look (`ChangeLookData`).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Coupon {
    pub part: FacePart,
    /// The server draws the style; otherwise the player chooses one.
    #[serde(default)]
    pub drawn: bool,
    /// The player may keep the old look after seeing the new one.
    #[serde(default)]
    pub may_refuse: bool,
    /// The styles by race and gender.
    pub(crate) styles: Vec<((i32, i32), Vec<Style>)>,
}

impl Coupon {
    /// The styles for a race and gender; `None` when the coupon is not for them.
    pub fn styles(&self, body: (i32, i32)) -> Option<&[Style]> {
        let styles = self.styles.iter().find(|(whose, _)| *whose == body);
        styles
            .map(|(_, styles)| styles.as_slice())
            .filter(|styles| !styles.is_empty())
    }
}

/// The first byte of every appearance.
const FACE_VERSION: u8 = 101;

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
    /// The characters there are (`UserData`): race, gender and class.
    #[serde(default)]
    pub(crate) characters: BTreeSet<(i32, i32, i32)>,
    #[serde(default)]
    pub(crate) faces: Vec<((i32, i32), FaceParts)>,
    #[serde(default)]
    pub(crate) coupons: BTreeMap<u32, Coupon>,
}

impl Looks {
    pub fn voucher(&self, item: u32) -> Option<LookVoucher> {
        self.vouchers.get(&item).copied()
    }

    pub fn coupon(&self, item: u32) -> Option<&Coupon> {
        self.coupons.get(&item)
    }

    /// What the dye `item` does.
    pub fn dye(&self, item: u32) -> Option<&DyeList> {
        self.dye_lists.get(self.dyes.get(&item)?)
    }

    /// Whether there are characters of this race, gender and class. All of them, without data.
    pub fn exists(&self, character: (i32, i32, i32)) -> bool {
        self.characters.is_empty() || self.characters.contains(&character)
    }

    /// Whether a character of this race and gender can look like `wanted`. What it has already
    /// stays possible, also when no list has it.
    pub fn is_face(&self, body: (i32, i32), wanted: [u8; 8], now: Option<[u8; 8]>) -> bool {
        let Some((_, parts)) = self.faces.iter().find(|(whose, _)| *whose == body) else {
            return self.faces.is_empty();
        };
        let kept = |index: usize| now.is_some_and(|now| now[index] == wanted[index]);
        // Where there is nothing to choose the client sends what was left from another body.
        let listed = |set: &BTreeSet<u8>, index: usize| {
            set.is_empty() || set.contains(&wanted[index]) || wanted[index] == 0
        };
        let known = |set: &BTreeSet<u8>, index: usize| listed(set, index) || kept(index);
        let [version, _, face, ..] = wanted;
        let on_face = |kind: usize, index: usize| {
            let set = parts.faces.get(&face).map(|on_face| &on_face[kind]);
            set.is_none_or(|set| listed(set, index)) || kept(2) && kept(index)
        };
        (version == FACE_VERSION || kept(0))
            && known(&parts.skins, 1)
            && (parts.faces.contains_key(&face) || kept(2))
            && on_face(0, 3)
            && known(&parts.hairs, 4)
            && known(&parts.hair_tones, 5)
            && on_face(1, 7)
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
    fn faces_are_made_of_parts_that_exist_or_that_the_character_has() {
        let set = |parts: &[u8]| parts.iter().copied().collect::<BTreeSet<u8>>();
        let parts = FaceParts {
            skins: set(&[0, 1]),
            hairs: set(&[0, 1, 2]),
            hair_tones: set(&[0, 9]),
            faces: BTreeMap::from([
                (0, [set(&[0, 5]), set(&[0])]),
                (1, [set(&[0]), set(&[0, 1])]),
            ]),
        };
        let mut looks = Looks::default();
        let face = [101, 1, 0, 5, 2, 9, 3, 0];
        assert!(looks.is_face((0, 0), [9; 8], None), "no data");
        looks.faces = vec![((0, 0), parts)];
        assert!(looks.is_face((0, 0), face, None));
        assert!(!looks.is_face((1, 0), face, None), "another body");
        for (index, part) in [(0, 100), (1, 2), (2, 7), (3, 6), (4, 30), (5, 1), (7, 1)] {
            let mut forged = face;
            forged[index] = part;
            assert!(!looks.is_face((0, 0), forged, None), "{index}");
            // Hair from a coupon stays when something else changes.
            assert!(looks.is_face((0, 0), forged, Some(forged)), "{index}");
        }
        let other = [101, 1, 1, 5, 2, 9, 3, 0];
        assert!(
            !looks.is_face((0, 0), other, Some(face)),
            "a decal of another face"
        );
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
