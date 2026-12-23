// SPDX-License-Identifier: AGPL-3.0-only
//! Enchant data and equipment sets: what worn gear grants beside its own passivities.

use std::{
    collections::{BTreeMap, HashMap},
    io,
};

use crate::{
    Document,
    cache::{
        EnchantEffect, EnchantProfile, EquipmentSet, GearStat, PassivityPool, SetEffect, StatRate,
    },
};

use super::{fields, sheets};

pub(super) struct GearTables {
    pub(super) profiles: Vec<EnchantProfile>,
    /// `Category`: the passivities one option or enchant effect is drawn from, with repeats.
    pub(super) pools: Vec<PassivityPool>,
    pub(super) sets: Vec<EquipmentSet>,
}

impl GearTables {
    pub(super) fn read(doc: &Document) -> io::Result<Self> {
        let (profiles, pools) = enchant_profiles(doc)?;
        Ok(Self {
            profiles,
            pools: pools.into_values().collect(),
            sets: equipment_sets(doc)?,
        })
    }

    /// Every passivity the options, enchant effects and sets can grant.
    pub(super) fn passivities(&self) -> impl Iterator<Item = i32> {
        let sets = self.sets.iter().flat_map(|set| &set.effects);
        self.pools
            .iter()
            .flat_map(|pool| pool.passivities.iter().copied())
            .chain(sets.flat_map(|effect| effect.passivities.iter().copied()))
    }
}

/// Passivity IDs of a link attribute, separated by commas, semicolons or spaces.
fn passivity_ids(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter_map(|id| id.parse().ok())
        .filter(|&id| id > 0)
        .collect()
}

/// The enchant effects of an item: `steps` pairs an enchant level with a passivity category. A
/// category of one passivity grants it to every copy; from a larger one each item draws its own
/// when it is made.
fn effects(steps: &[(u32, i32)], categories: &Pools) -> Vec<EnchantEffect> {
    steps
        .iter()
        .filter_map(
            |&(step, category)| match categories.get(&category)?.passivities[..] {
                [] => None,
                [passivity_id] => Some(EnchantEffect {
                    step,
                    passivity_id,
                    pool: 0,
                }),
                _ => Some(EnchantEffect {
                    step,
                    passivity_id: 0,
                    pool: category,
                }),
            },
        )
        .collect()
}

type Pools = BTreeMap<i32, PassivityPool>;

fn enchant_profiles(doc: &Document) -> io::Result<(Vec<EnchantProfile>, Pools)> {
    let mut profiles = BTreeMap::new();
    let mut steps = HashMap::new();
    let mut categories = BTreeMap::new();
    for sheet in sheets(doc, "EquipmentEnchantData")? {
        for group in doc.children(sheet)? {
            for entry in doc.children(group)? {
                let attrs = fields(doc, Some(entry))?;
                let id = attrs.integer("id", 0);
                if id <= 0 {
                    continue;
                }
                match doc.name(entry)?.as_str() {
                    "Category" => {
                        let pool = PassivityPool {
                            id,
                            passivities: passivity_ids(attrs.text("passivityLink")),
                            unchangeable: attrs.flag("unchangeable"),
                        };
                        categories.insert(id, pool);
                    }
                    "Enchant" => {
                        let mut profile = EnchantProfile {
                            id,
                            rates: Vec::new(),
                            effects: Vec::new(),
                        };
                        let mut effects = Vec::new();
                        for child in doc.children(entry)? {
                            let attrs = fields(doc, Some(child))?;
                            match doc.name(child)?.as_str() {
                                "BasicStat" => profile.rates.extend(stat_rate(&attrs)),
                                "Effect" => effects.push((
                                    attrs.number("step"),
                                    attrs.integer("passivityCategoryId", 0),
                                )),
                                _ => {}
                            }
                        }
                        profiles.insert(id, profile);
                        steps.insert(id, effects);
                    }
                    _ => {}
                }
            }
        }
    }
    for (id, steps) in steps {
        if let Some(profile) = profiles.get_mut(&id) {
            profile.effects = effects(&steps, &categories);
        }
    }
    Ok((profiles.into_values().collect(), categories))
}

/// `BasicStat`: the rate of one kind, for the step `enchantStep` names or for every other step.
fn stat_rate(attrs: &super::Attributes) -> Option<StatRate> {
    let stat = match attrs.text("kind") {
        "attack" => GearStat::Attack,
        "defence" => GearStat::Defence,
        "impact" => GearStat::Impact,
        "balance" => GearStat::Balance,
        "physicalAttack" => GearStat::PhysicalAttack,
        "magicalAttack" => GearStat::MagicalAttack,
        "physicalDefence" => GearStat::PhysicalDefence,
        "magicalDefence" => GearStat::MagicalDefence,
        _ => return None,
    };
    let rate = attrs.float("rate", f32::NAN);
    rate.is_finite().then(|| StatRate {
        stat,
        step: Some(attrs.number("enchantStep")).filter(|&step| step > 0),
        rate,
    })
}

/// Sets by ID. Items name their set themselves (`ItemData@equipmentSetId`); the item lists of
/// the sheet leave some of them out and only serve the client's tooltip.
fn equipment_sets(doc: &Document) -> io::Result<Vec<EquipmentSet>> {
    let mut sets = BTreeMap::new();
    for sheet in sheets(doc, "EquipmentSetData")? {
        for entry in doc.children(sheet)? {
            let id = fields(doc, Some(entry))?.integer("id", 0);
            if id <= 0 {
                continue;
            }
            let mut effects = Vec::new();
            for child in doc.children(entry)? {
                if doc.name(child)? != "Effect" {
                    continue;
                }
                let attrs = fields(doc, Some(child))?;
                let pieces = attrs.number("countOfEquipment") as usize;
                let passivities = passivity_ids(attrs.text("passiveList"));
                if pieces > 0 && !passivities.is_empty() {
                    effects.push(SetEffect {
                        pieces,
                        passivities,
                    });
                }
            }
            sets.insert(id, EquipmentSet { id, effects });
        }
    }
    Ok(sets.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::super::Attributes;
    use super::*;
    use crate::Value;

    #[test]
    fn basic_stats_keep_their_kind_and_step() {
        let row = |kind: &str, rate: f32, step: Option<u32>| {
            let mut row = vec![
                ("kind".to_owned(), Value::Text(kind.into())),
                ("rate".to_owned(), Value::Float(rate)),
            ];
            row.extend(step.map(|step| ("enchantStep".to_owned(), Value::Integer(step))));
            stat_rate(&Attributes(row))
        };
        let rate = |stat, step, rate| Some(StatRate { stat, step, rate });
        assert_eq!(
            row("defence", 1.045, None),
            rate(GearStat::Defence, None, 1.045)
        );
        assert_eq!(
            row("physicalAttack", 1.11, Some(11)),
            rate(GearStat::PhysicalAttack, Some(11), 1.11)
        );
        assert_eq!(row("defense", 1.045, None), None);
    }

    #[test]
    fn categories_of_one_passivity_are_fixed_and_larger_ones_are_drawn() {
        let categories = [
            (120316, "5,6, 7"),
            (120331, "1410178"),
            (120332, " 1410179;"),
            (9, ""),
        ]
        .into_iter()
        .map(|(id, text)| {
            let pool = PassivityPool {
                id,
                passivities: passivity_ids(text),
                unchangeable: false,
            };
            (id, pool)
        })
        .collect();
        let steps = [
            (0, 120316),
            (0, 120316),
            (7, 120331),
            (8, 120332),
            (9, 9),
            (10, 404),
        ];
        let effect = |step, passivity_id, pool| EnchantEffect {
            step,
            passivity_id,
            pool,
        };
        assert_eq!(
            effects(&steps, &categories),
            [
                effect(0, 0, 120316),
                effect(0, 0, 120316),
                effect(7, 1410178, 0),
                effect(8, 1410179, 0)
            ]
        );
    }
}
