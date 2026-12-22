// SPDX-License-Identifier: AGPL-3.0-only
//! Enchant data and equipment sets: what worn gear grants beside its own passivities.

use std::{
    collections::{BTreeMap, HashMap},
    io,
};

use serde::Serialize;

use crate::{
    Document,
    cache::{EnchantEffect, EquipmentSet, SetEffect},
};

use super::{fields, sheets};

/// `EnchantData/Enchant`: the basic stat rate of an ordinary step and the fixed effects.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct EnchantProfile {
    id: i32,
    attack_rate: f32,
    defense_rate: f32,
    impact_rate: f32,
    balance_rate: f32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    effects: Vec<EnchantEffect>,
}

pub(super) struct GearTables {
    pub(super) profiles: Vec<EnchantProfile>,
    pub(super) sets: Vec<EquipmentSet>,
}

impl GearTables {
    pub(super) fn read(doc: &Document) -> io::Result<Self> {
        Ok(Self {
            profiles: enchant_profiles(doc)?,
            sets: equipment_sets(doc)?,
        })
    }

    /// Every passivity the enchant effects and the sets grant.
    pub(super) fn passivities(&self) -> impl Iterator<Item = i32> {
        let enchant = self.profiles.iter().flat_map(|profile| &profile.effects);
        let sets = self.sets.iter().flat_map(|set| &set.effects);
        enchant
            .map(|effect| effect.passivity_id)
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

/// The effects every copy of an item has: `steps` pairs an enchant level with a passivity
/// category. A category of one passivity always grants it; from a larger one each item draws
/// its own passivity when it is made, which needs state the item does not have, so those steps
/// are left out.
fn fixed_effects(steps: &[(u32, i32)], categories: &HashMap<i32, Vec<i32>>) -> Vec<EnchantEffect> {
    steps
        .iter()
        .filter_map(|&(step, category)| match categories.get(&category)?[..] {
            [passivity_id] => Some(EnchantEffect { step, passivity_id }),
            _ => None,
        })
        .collect()
}

fn enchant_profiles(doc: &Document) -> io::Result<Vec<EnchantProfile>> {
    let mut profiles = BTreeMap::new();
    let mut steps = HashMap::new();
    let mut categories = HashMap::new();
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
                        categories.insert(id, passivity_ids(attrs.text("passivityLink")));
                    }
                    "Enchant" => {
                        let mut profile = EnchantProfile {
                            id,
                            attack_rate: 1.03,
                            defense_rate: 1.03,
                            impact_rate: 1.03,
                            balance_rate: 1.03,
                            effects: Vec::new(),
                        };
                        let mut effects = Vec::new();
                        for child in doc.children(entry)? {
                            let attrs = fields(doc, Some(child))?;
                            match doc.name(child)?.as_str() {
                                "BasicStat" => profile.read_rate(&attrs),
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
            profile.effects = fixed_effects(&steps, &categories);
        }
    }
    Ok(profiles.into_values().collect())
}

impl EnchantProfile {
    /// Rates with an `enchantStep` replace the ordinary one at that step only: not kept.
    fn read_rate(&mut self, attrs: &super::Attributes) {
        let rate = attrs.float("rate", 1.03);
        if !rate.is_finite() || rate <= 0.0 || attrs.integer("enchantStep", 0) > 0 {
            return;
        }
        match attrs.text("kind").to_ascii_lowercase().as_str() {
            "attack" => self.attack_rate = rate,
            "defence" => self.defense_rate = rate,
            "impact" => self.impact_rate = rate,
            "balance" => self.balance_rate = rate,
            _ => {}
        }
    }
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
    use super::*;

    #[test]
    fn only_categories_of_one_passivity_become_fixed_effects() {
        let categories = HashMap::from([
            (120316, passivity_ids("5,6, 7")),
            (120331, passivity_ids("1410178")),
            (120332, passivity_ids(" 1410179;")),
            (9, passivity_ids("")),
        ]);
        let steps = [
            (0, 120316),
            (0, 120316),
            (7, 120331),
            (8, 120332),
            (9, 9),
            (10, 404),
        ];
        let effect = |step, passivity_id| EnchantEffect { step, passivity_id };
        assert_eq!(
            fixed_effects(&steps, &categories),
            [effect(7, 1410178), effect(8, 1410179)]
        );
    }
}
