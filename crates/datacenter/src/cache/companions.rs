// SPDX-License-Identifier: AGPL-3.0-only
//! What companions use by themselves.

use super::*;

/// A place in the windows for what companions use by themselves (`ServantConfig`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct CareSlot {
    /// What fits there.
    pub items: Vec<u32>,
    /// The limits of the percentage.
    pub least: i32,
    pub most: i32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run it with `--ignored` and `TERA_TEST_CATALOG` after changing the extraction.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn what_companions_use_by_themselves_has_an_effect() {
        let dir = std::env::var_os("TERA_TEST_CATALOG").expect("TERA_TEST_CATALOG");
        let catalog = RuntimeCatalog::from_cache(Path::new(&dir)).unwrap();
        let all = &catalog.companions;
        let works = |potion: &u32| {
            let effect = catalog.items.use_effect(*potion);
            effect.is_some_and(|effect| {
                effect.hp_diff > 0 || effect.mp_diff > 0 || !effect.abnormalities.is_empty()
            })
        };
        let limits = |slots: &[CareSlot]| {
            let limits = slots.iter().map(|slot| (slot.least, slot.most));
            Vec::from_iter(limits)
        };
        assert_eq!(limits(&all.auto_potions), [(10, 90), (0, 90)]);
        assert_eq!(limits(&all.auto_meals), [(10, 90), (10, 90)]);
        for slot in &all.auto_potions {
            assert!(slot.items.len() > 10 && slot.items.iter().all(works));
        }
        for (slot, partner) in all.auto_meals.iter().zip([false, true]) {
            let food = |&item: &u32| all.food(item, partner).is_some();
            assert!(slot.items.len() > 5 && slot.items.iter().all(food));
        }
        for ability in &all.abilities {
            let drinks = matches!(ability.work, 6 | 7);
            assert_eq!(drinks, !ability.potions.is_empty(), "{}", ability.id);
            assert_eq!(
                drinks,
                (0.1..0.9).contains(&ability.below),
                "{}",
                ability.id
            );
            assert!(ability.potions.iter().all(works), "{}", ability.id);
        }
    }
}
