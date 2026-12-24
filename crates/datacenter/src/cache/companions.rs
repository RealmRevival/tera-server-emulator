// SPDX-License-Identifier: AGPL-3.0-only
//! What companions use by themselves, grow by and bring from adventures.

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

/// What companions grow by (`ServantConfig`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct CompanionGrowth {
    /// The most companions a character can ever keep (`Storage@maxSize`).
    pub most_places: u32,
    pub most_fellowship: i32,
    pub evolution: Evolution,
    /// What it costs to combine two pets.
    pub combining_price: i64,
    /// What it costs to promote a partner, by its level and that of the one that is used up,
    /// each from 1 on.
    pub promotion_prices: Vec<Vec<i64>>,
    /// The item that changes a gift.
    pub gift_voucher: u32,
    /// Items that give a pet experience.
    pub experience: BTreeMap<u32, i32>,
}

/// What a pet needs to become a partner.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Evolution {
    pub level: i32,
    pub price: i64,
    /// Items, each as often as it is needed.
    pub materials: Vec<u32>,
}

/// Where partners go on their own, and what they bring.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct CompanionAdventures {
    pub areas: Vec<CompanionArea>,
    /// What a run brings; one of the entries comes.
    pub rewards: BTreeMap<i32, Vec<AdventureRewards>>,
    pub tickets: Vec<AdventureTicket>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct CompanionArea {
    pub id: i32,
    /// What it costs the partner.
    pub energy: i32,
    /// The client hides it.
    pub closed: bool,
    pub runs: Vec<AdventureRun>,
}

/// An area for the partners of one grade (`ServantData@rareGrade`).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AdventureRun {
    pub grade: i32,
    pub least_level: i32,
    pub most_level: i32,
    pub seconds: i64,
    pub reward: i32,
    /// What it brings when it goes especially well.
    pub great_reward: i32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AdventureRewards {
    pub chance: f64,
    pub grade: i32,
    /// One of these comes, by its chance, with all of its items.
    pub bags: Vec<(f64, Vec<AdventureReward>)>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AdventureReward {
    pub item: u32,
    pub min: u32,
    pub max: u32,
}

/// An item that shortens an adventure.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AdventureTicket {
    pub item: u32,
    pub seconds: i64,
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
    /// Run it with `--ignored` and `TERA_TEST_CATALOG` after changing the extraction.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn growth_and_adventures_are_complete() {
        let dir = std::env::var_os("TERA_TEST_CATALOG").expect("TERA_TEST_CATALOG");
        let catalog = RuntimeCatalog::from_cache(Path::new(&dir)).unwrap();
        let all = &catalog.companions;
        let growth = &all.growth;
        assert_eq!((growth.most_places, growth.most_fellowship), (100, 50));
        assert_eq!(
            (growth.evolution.level, growth.evolution.price),
            (10, 20_000_000)
        );
        assert_eq!(growth.evolution.materials, [206_912]);
        assert_eq!(
            (growth.gift_voucher, growth.combining_price),
            (206_911, 20_000_000)
        );
        // From each level below the highest one, with a partner of any level.
        assert_eq!(growth.promotion_prices.len(), 9);
        assert!(
            growth
                .promotion_prices
                .iter()
                .all(|row| row.len() == 10 && row.is_sorted())
        );
        assert!(growth.experience.len() > 1_000 && growth.experience[&206_915] == 8_767);
        let ability = |id| all.ability(id).unwrap();
        for one in &all.abilities {
            if let Some(becomes) = one.transfer {
                assert!(
                    ability(becomes.ability).deletable && becomes.price > 0,
                    "{}",
                    one.id
                );
            }
        }
        for draw in ["partner", "pet"] {
            for &(id, _) in tera_assets::companion_draws(draw) {
                assert_eq!(all.get(id).unwrap().partner, draw == "partner", "{id}");
            }
        }
        for template in all.templates.iter().filter(|template| template.partner) {
            assert!(
                !tera_assets::companion_gifts(template.id).is_empty(),
                "{}",
                template.id
            );
            assert!((1..=3).contains(&template.grade));
        }

        let adventures = &all.adventures;
        let near_one = |sum: f64| (sum - 1.0).abs() < 0.03;
        assert!(adventures.areas.iter().any(|area| !area.closed));
        for run in adventures.areas.iter().flat_map(|area| &area.runs) {
            assert!(run.seconds > 0 && run.least_level <= run.most_level);
            for reward in [run.reward, run.great_reward] {
                let kinds = &adventures.rewards[&reward];
                assert!(
                    near_one(kinds.iter().map(|kind| kind.chance).sum()),
                    "{reward}"
                );
                for kind in kinds {
                    assert!(
                        near_one(kind.bags.iter().map(|bag| bag.0).sum()),
                        "{reward}"
                    );
                    let mut items = kind.bags.iter().flat_map(|bag| &bag.1);
                    assert!(
                        items.all(|item| (1..=item.max).contains(&item.min)),
                        "{reward}"
                    );
                }
            }
        }
        assert_eq!(adventures.tickets.len(), 1);
        assert_eq!(catalog.items.companion_places(206_914), Some(10));
    }
}
