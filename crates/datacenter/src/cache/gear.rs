// SPDX-License-Identifier: AGPL-3.0-only
//! Passivities of worn gear: the items' own, their enchant effects and equipment sets.
//!
//! Every source adds: an enchant effect stays when the next step is reached, a set keeps the
//! effects of its smaller piece counts, and the same passivity counts once per item granting it.

use super::*;

/// Enchant data an item links to (`EquipmentEnchantData`).
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct EnchantProfile {
    pub(crate) id: i32,
    #[serde(default)]
    pub(crate) effects: Vec<EnchantEffect>,
}

/// A passivity an item has from enchant level `step` on, the same for every copy of the item.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct EnchantEffect {
    pub(crate) step: u32,
    pub(crate) passivity_id: i32,
}

/// An equipment set (`EquipmentSetData`): what wearing enough of its items grants.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct EquipmentSet {
    pub(crate) id: i32,
    pub(crate) effects: Vec<SetEffect>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct SetEffect {
    pub(crate) pieces: usize,
    pub(crate) passivities: Vec<i32>,
}

impl RuntimeCatalog {
    /// Passivities of worn `gear` (item template and enchant level): each item's own, its
    /// enchant effects up to that level, then the sets. Every worn item of a set is a piece,
    /// so two equal rings are two pieces.
    pub fn gear_passivities(&self, gear: &[(u32, u32)]) -> Vec<i32> {
        let mut passivities = Vec::new();
        let mut pieces = BTreeMap::<i32, usize>::new();
        for &(template, enchant) in gear {
            passivities.extend(self.items.passivities(template));
            passivities.extend(
                self.items
                    .enchant_profile(template)
                    .and_then(|id| self.enchant_effects.get(&id))
                    .into_iter()
                    .flatten()
                    .filter(|effect| effect.step <= enchant)
                    .map(|effect| effect.passivity_id),
            );
            if let Some(set) = self.items.equipment_set(template) {
                *pieces.entry(set).or_default() += 1;
            }
        }
        for (set, worn) in pieces {
            passivities.extend(
                self.equipment_sets
                    .get(&set)
                    .into_iter()
                    .flatten()
                    .filter(|effect| effect.pieces <= worn)
                    .flat_map(|effect| &effect.passivities),
            );
        }
        passivities
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gloves 10 (own passivity 1, effects at +3, +6 and +9), ring 20 (two pieces when worn
    /// twice) and belt 21 of a set with effects for two and three pieces.
    fn catalog() -> RuntimeCatalog {
        let temp = tempfile::tempdir().unwrap();
        for (file, text) in [
            (
                "item_metadata.json",
                r#"{"equipment":{},"categories":{},"cooldowns":{},"passivities":{"10":[1]},
                    "enchant_profiles":{"10":3500},"equipment_sets":{"20":7,"21":7}}"#,
            ),
            (
                "enchant_profiles.json",
                r#"[{"Id":3500,"Effects":[{"Step":3,"PassivityId":2},
                    {"Step":6,"PassivityId":3},{"Step":9,"PassivityId":1}]}]"#,
            ),
            (
                "equipment_sets.json",
                r#"[{"Id":7,"Effects":[{"Pieces":2,"Passivities":[4]},
                    {"Pieces":3,"Passivities":[5,6]}]}]"#,
            ),
        ] {
            std::fs::write(temp.path().join(file), text).unwrap();
        }
        RuntimeCatalog::from_cache(temp.path()).unwrap()
    }

    #[test]
    fn enchant_effects_add_up_from_their_step_on() {
        let catalog = catalog();
        let granted = |enchant| catalog.gear_passivities(&[(10, enchant)]);
        assert_eq!(granted(0), [1]);
        assert_eq!(granted(2), [1]);
        assert_eq!(granted(3), [1, 2]);
        assert_eq!(granted(8), [1, 2, 3]);
        // The effect of +9 equals the item's own passivity: both count.
        assert_eq!(granted(15), [1, 2, 3, 1]);
        // Two copies of an item each grant theirs.
        assert_eq!(catalog.gear_passivities(&[(10, 3), (10, 0)]), [1, 2, 1]);
    }

    #[test]
    fn sets_count_every_worn_piece_and_keep_smaller_bonuses() {
        let catalog = catalog();
        let granted = |items: &[u32]| {
            catalog.gear_passivities(&items.iter().map(|&id| (id, 0)).collect::<Vec<_>>())
        };
        assert!(granted(&[20]).is_empty());
        assert_eq!(granted(&[20, 20]), [4]);
        assert_eq!(granted(&[20, 21]), [4]);
        assert_eq!(granted(&[20, 21, 20]), [4, 5, 6]);
        // Items outside the set are no pieces.
        assert_eq!(granted(&[20, 10]), [1]);
    }
}
