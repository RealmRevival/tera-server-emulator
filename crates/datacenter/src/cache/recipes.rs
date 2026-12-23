// SPDX-License-Identifier: AGPL-3.0-only
//! What players craft, and the designs that teach it.

use serde::Deserialize;

use super::RuntimeCatalog;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct Material {
    pub item_id: u32,
    pub amount: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Recipe {
    pub id: i32,
    /// The item that teaches it.
    pub design_item_id: u32,
    #[serde(rename = "RequiredSkillId")]
    pub profession: i32,
    /// The grade of the profession it is for: 0, 1 or 2.
    pub grade: i32,
    #[serde(rename = "RequiredProficiency")]
    pub proficiency: i32,
    /// From here on it teaches nothing more.
    pub most_proficiency: i32,
    /// The proficiency one success gives.
    pub proficiency_gain: i32,
    pub production_points: i32,
    pub result_item_id: u32,
    pub result_count: u32,
    /// What comes instead when the work turns out exceptionally well; 0 for none.
    pub critical_item_id: u32,
    pub critical_count: u32,
    pub materials: Vec<Material>,
}

impl RuntimeCatalog {
    pub fn recipe(&self, id: i32) -> Option<&Recipe> {
        self.recipes.get(&id)
    }

    /// The recipe the design `item` teaches.
    pub fn taught_by(&self, item: u32) -> Option<&Recipe> {
        self.recipe(*self.designs.get(&item)?)
    }

    pub fn recipes(&self) -> impl Iterator<Item = &Recipe> {
        self.recipes.values()
    }
}
