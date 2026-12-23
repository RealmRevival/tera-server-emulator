// SPDX-License-Identifier: AGPL-3.0-only
//! Skill polishing ("skill advancement"): levels and options of a skill, and what they cost.

use super::*;

/// One polishing of `SkillPolishingList`: a skill with levels, or with options to choose from.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct SkillPolishing {
    pub id: i32,
    /// Zero-based class ID.
    pub character_class: i32,
    pub required_level: i32,
    /// A skill of this category has to be learned.
    pub skill_category: i32,
    /// Its effects are options; otherwise they are levels.
    pub option: bool,
    /// Options cannot be changed while the character carries an abnormality of these kinds.
    #[serde(default)]
    pub abnormality_kinds: Vec<i32>,
    /// In authored order; levels ascend from 1.
    pub effects: Vec<PolishingEffect>,
    #[serde(default)]
    pub scrolls: Vec<PolishingScroll>,
}

/// One level or option.
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PolishingEffect {
    pub id: i32,
    pub level: i32,
    pub points: i32,
    pub money: i64,
    #[serde(default)]
    pub items: Vec<QuestItemAmount>,
    pub passivities: Vec<i32>,
}

/// A scroll that pays the money of a level or option, and its materials too unless it needs them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PolishingScroll {
    pub item_id: u32,
    pub needs_materials: bool,
}

impl SkillPolishing {
    pub fn effect(&self, id: i32) -> Option<&PolishingEffect> {
        self.effects.iter().find(|effect| effect.id == id)
    }
}

impl RuntimeCatalog {
    pub fn skill_polishing(&self, id: i32) -> Option<&SkillPolishing> {
        self.skill_polishings.get(&id)
    }

    /// The polishings of a class (zero-based class ID), in ID order.
    pub fn class_polishings(&self, class: i32) -> impl Iterator<Item = &SkillPolishing> {
        self.skill_polishings
            .values()
            .filter(move |polishing| polishing.character_class == class)
    }

    /// Passivities that turn another skill into `skill`: without one of them it cannot be used.
    pub fn replacement_passivities(&self, skill: u32) -> &[i32] {
        self.replacements.get(&skill).map_or(&[], Vec::as_slice)
    }

    /// The skill passivity `id` puts in place of others.
    pub fn replacement_skill(&self, id: i32) -> Option<u32> {
        self.passivities.get(&id)?.replacement_skill
    }

    /// Whether passivity `id` puts another skill in place of `skill`.
    pub fn passivity_replaces(&self, id: i32, skill: u32) -> bool {
        self.passivities
            .get(&id)
            .is_some_and(|effect| effect.replaced_skills.contains(&skill))
    }

    /// The skills passivity `id` replaces, and what replaces them.
    pub fn replaced_skills(&self, id: i32) -> impl Iterator<Item = u32> + '_ {
        self.passivities.get(&id).into_iter().flat_map(|effect| {
            effect
                .replaced_skills
                .iter()
                .copied()
                .chain(effect.replacement_skill)
        })
    }

    /// Whether one of `passivities` forbids skills with `categories`.
    pub fn passive_skill_ban(&self, passivities: &[i32], categories: &[i32]) -> bool {
        passivities
            .iter()
            .filter_map(|id| self.passivities.get(id)?.banned_category)
            .any(|category| categories.contains(&category))
    }

    /// Passivities that turn a skill into another one, by the skill they lead to.
    pub(crate) fn index_replacements(&mut self) {
        self.replacements.clear();
        for effect in self.passivities.values() {
            if let Some(skill) = effect.replacement_skill {
                self.replacements.entry(skill).or_default().push(effect.id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn the_client_catalog_describes_every_polishing() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let catalog = RuntimeCatalog::load(&path).unwrap();
        for class in 0..13 {
            let polishings: Vec<_> = catalog.class_polishings(class).collect();
            let levels = polishings.iter().filter(|polishing| !polishing.option);
            assert_eq!((polishings.len(), levels.count()), (5, 3), "class {class}");
        }
        let mut replacements = 0;
        for polishing in catalog.skill_polishings.values() {
            let id = polishing.id;
            let count = if polishing.option { 3 } else { 60 };
            assert_eq!(polishing.effects.len(), count, "polishing {id}");
            assert_eq!(polishing.scrolls.len(), 2, "polishing {id}");
            for (level, effect) in (1..).zip(&polishing.effects) {
                assert_eq!(effect.level, level, "polishing {id}");
                assert_eq!(effect.points, i32::from(!polishing.option));
                assert!(effect.money > 0 && effect.items.len() == 1);
                for passivity in &effect.passivities {
                    let known = &catalog.passivities[passivity];
                    replacements += known.replaced_skills.len();
                }
            }
        }
        assert_eq!(replacements, 73);
    }
}
