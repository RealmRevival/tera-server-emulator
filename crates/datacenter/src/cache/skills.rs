// SPDX-License-Identifier: AGPL-3.0-only
//! Skills, abnormalities, crests and equipment upgrades.

use super::*;

impl RuntimeCatalog {
    pub fn upgrade(&self, item: u32) -> Option<UpgradeRule> {
        self.upgrades.get(&item).copied()
    }

    pub fn abnormality_duration(&self, id: u32) -> Option<u64> {
        self.abnormalities
            .get(&id)
            .and_then(|effect| u64::try_from(effect.stats.duration_ms).ok())
            .filter(|&duration| duration > 0)
    }

    /// Global stats omit bonuses limited to a particular skill family.
    pub fn attack_speed_for(&self, id: u32, categories: &[i32]) -> i32 {
        let Some(entry) = self.abnormalities.get(&id) else {
            return 0;
        };
        if entry.by_skill_category.is_empty()
            || entry
                .by_skill_category
                .iter()
                .any(|c| categories.contains(c))
        {
            entry.stats.attack_speed_bonus
        } else {
            0
        }
    }

    pub fn abnormality_stats(&self, id: u32) -> AbnormalityStats {
        let mut stats = self
            .abnormalities
            .get(&id)
            .map_or_else(AbnormalityStats::default, |entry| entry.stats);
        // GF 115.02 catalogs generated before combat speed projection omitted Skirmish Running's stat.
        if id == 90300 && stats.duration_ms > 0 && stats.combat_speed_bonus == 0 {
            stats.combat_speed_bonus = 30;
        }
        stats
    }

    /// Stat changes of abnormality `id` (see [`crate::StatEffect`]).
    pub fn abnormality_stat_effects(&self, id: u32) -> &[crate::StatEffect] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.stat_effects.as_slice())
    }

    /// Abnormalities applied when `id` expires (effect 223).
    pub fn abnormality_then_apply(&self, id: u32) -> &[u32] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.then_apply.as_slice())
    }

    /// Cooldown multiplier abnormality `id` applies to a skill with `categories` (effect 208);
    /// an abnormality without categories, or with `9999`, covers every skill.
    pub fn abnormality_cooldown_scale(&self, id: u32, categories: &[i32]) -> f64 {
        let Some(entry) = self.abnormalities.get(&id) else {
            return 1.0;
        };
        let Some(scale) = entry.cooldown_scale else {
            return 1.0;
        };
        let covered = entry.by_skill_category.is_empty()
            || entry
                .by_skill_category
                .iter()
                .any(|category| *category == 9999 || categories.contains(category));
        if covered { f64::from(scale) } else { 1.0 }
    }

    /// Whether abnormality `id` forbids a skill with `categories` (effect 210): the skills of
    /// its `bySkillCategory`, or every skill when it names none or `9999`.
    pub fn abnormality_blocks_skill(&self, id: u32, categories: &[i32]) -> bool {
        self.abnormalities.get(&id).is_some_and(|entry| {
            entry.blocks_skills
                && (entry.by_skill_category.is_empty()
                    || entry
                        .by_skill_category
                        .iter()
                        .any(|category| *category == 9999 || categories.contains(category)))
        })
    }

    /// HP change abnormality `id` makes when it finishes (effect 221).
    pub fn abnormality_hp_on_end(&self, id: u32) -> Option<crate::HpChange> {
        self.abnormalities
            .get(&id)
            .and_then(|entry| entry.hp_on_end)
    }

    /// Abnormalities that end together with `id` (effect 264).
    pub fn abnormality_ends_with(&self, id: u32) -> &[u32] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.ends_with.as_slice())
    }

    /// Periodic HP and MP changes of abnormality `id`.
    pub fn abnormality_ticks(&self, id: u32) -> &[crate::AbnormalityTick] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| entry.ticks.as_slice())
    }

    pub fn abnormality_tooltip_values(&self, id: u32) -> &[AbnormalityTooltipValue] {
        self.abnormalities
            .get(&id)
            .map_or(&[], |entry| &entry.tooltip_values)
    }

    /// Whether abnormality `id` authors an effect of type `effect`.
    pub fn abnormality_has_effect(
        &self,
        id: u32,
        effect: tera_assets::effects::AbnormalityEffectType,
    ) -> bool {
        self.abnormality_tooltip_values(id)
            .iter()
            .any(|value| value.effect_type == effect.id() as u32)
    }

    /// The stat change passivity `id` always applies: unconditional, not limited to a skill
    /// category, on a creature stat (types 1-4 and 6-9) with method 1, 2 or 3.
    pub fn passive_stat_effect(&self, id: i32) -> Option<crate::StatEffect> {
        let effect = self.passivities.get(&id)?;
        (effect.condition == 0
            && effect.skill_category.is_none()
            && matches!(effect.r#type, 1..=4 | 6..=9)
            && (1..=3).contains(&effect.method)
            && effect.value.is_finite())
        .then_some(crate::StatEffect {
            kind: effect.r#type as u16,
            method: effect.method as u8,
            value: effect.value,
        })
    }

    /// Passivity `id` when it scales damage under a condition: damage taken (102), damage
    /// dealt (152) or skill power (161), authored as a share (method 3).
    pub fn conditional_passive(&self, id: i32) -> Option<crate::ConditionalPassive> {
        let effect = self.passivities.get(&id)?;
        (matches!(effect.r#type, 102 | 152 | 161)
            && effect.method == 3
            && effect.value.is_finite()
            && effect.value > 0.0)
            .then_some(crate::ConditionalPassive {
                kind: effect.r#type as u16,
                value: effect.value,
                condition: effect.condition,
                condition_value: effect.condition_value,
                mob_size: effect.mob_size,
                skill_category: effect.skill_category.filter(|&c| c != 9999),
            })
    }

    pub fn passive_run_speed(&self, skill_id: u64) -> i32 {
        i32::try_from(skill_id)
            .ok()
            .and_then(|id| self.passivities.get(&id))
            .filter(|effect| {
                effect.condition == 0
                    && effect.skill_category.is_none()
                    && tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                        == Some(tera_assets::effects::PassivityEffectType::RunSpeed)
                    && effect.method == 2
            })
            .map_or(0, |effect| effect.value.round_ties_even() as i32)
    }

    /// Crit-rate multiplier from granted passive skills (`SkillCritRateMultiplier`, `method == 3`),
    /// e.g. Valkyrie Slash 4th hit (`94009`, category `755`, `value = 4.0` -> `5.0x` crit chance).
    pub fn passive_crit_rate_multiplier(
        &self,
        granted_passives: &[u64],
        categories: &[i32],
    ) -> f64 {
        let mut multiplier = 1.0;
        for &skill_id in granted_passives {
            let Ok(id) = i32::try_from(skill_id) else {
                continue;
            };
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::SkillCritRateMultiplier)
                && effect.method == 3
                && effect.value > 0.0
                && effect
                    .skill_category
                    .is_some_and(|category| categories.contains(&category))
            {
                multiplier *= 1.0 + f64::from(effect.value);
            }
        }
        multiplier
    }

    /// Skill categories whose cooldown should be reset when casting a skill with `categories`
    /// (`SkillCooldownReset`, e.g. Valkyrie `94002`: Slash 4th hit resets Leaping Slash `13006`).
    pub fn passive_cooldown_reset_categories(
        &self,
        granted_passives: &[u64],
        categories: &[i32],
    ) -> Vec<i32> {
        let mut reset = Vec::new();
        for &skill_id in granted_passives {
            let Ok(id) = i32::try_from(skill_id) else {
                continue;
            };
            let Some(effect) = self.passivities.get(&id) else {
                continue;
            };
            if tera_assets::effects::PassivityEffectType::from_id(effect.r#type)
                == Some(tera_assets::effects::PassivityEffectType::SkillCooldownReset)
                && effect
                    .skill_category
                    .is_some_and(|category| categories.contains(&category))
            {
                let target_category = effect.value.round_ties_even() as i32;
                if target_category > 0 && !reset.contains(&target_category) {
                    reset.push(target_category);
                }
            }
        }
        reset
    }

    /// Passivities of the active crests the character can use: its class, its level, and
    /// within the crest points of that level, in activation order.
    pub fn crest_passivities(&self, ids: &[i32], character_class: i32, level: i32) -> Vec<i32> {
        let mut available = self.crest_points.range(..=level).next_back().map_or_else(
            || if self.crest_points.is_empty() { 55 } else { 0 },
            |(_, &points)| points,
        );
        let mut passivities = Vec::new();
        for crest in ids.iter().filter_map(|id| self.crests.get(id)) {
            if crest.character_class != character_class
                || crest.required_level > level
                || crest.cost_points <= 0
                || crest.cost_points > available
            {
                continue;
            }
            available -= crest.cost_points;
            passivities.push(crest.passivity_id);
        }
        passivities
    }

    pub fn crest_skill_modifiers(
        &self,
        ids: &[i32],
        character_class: i32,
        level: i32,
        categories: &[i32],
    ) -> (f64, i32) {
        let mut cooldown = 1.0;
        let mut mp_delta = 0_i32;
        for passivity in self.crest_passivities(ids, character_class, level) {
            let Some(effect) = self.passivities.get(&passivity).filter(|effect| {
                effect.condition == 0
                    && effect
                        .skill_category
                        .is_some_and(|id| categories.contains(&id))
            }) else {
                continue;
            };
            match (
                tera_assets::effects::PassivityEffectType::from_id(effect.r#type),
                effect.method,
            ) {
                (Some(tera_assets::effects::PassivityEffectType::SkillCooldownScale), 3)
                    if effect.value > 0.0 && effect.value <= 1.0 =>
                {
                    cooldown *= f64::from(effect.value)
                }
                (Some(tera_assets::effects::PassivityEffectType::SkillMpCostDelta), 2) => {
                    mp_delta = mp_delta.saturating_add(effect.value.round_ties_even() as i32)
                }
                _ => {}
            }
        }
        (cooldown, mp_delta)
    }

    pub fn has_class_skills(&self) -> bool {
        !self.class_skills.is_empty()
    }

    /// Manually learnable class skills for the race and gender, in catalog order.
    pub fn learnable_skills(&self, class: i32, race: i32, gender: i32) -> Vec<LearnableSkill> {
        let mut seen = std::collections::HashSet::new();
        [class, -1]
            .into_iter()
            .filter_map(|entry_class| {
                self.class_skills
                    .get(&entry_class)
                    .map(|skills| (entry_class, skills))
            })
            .flat_map(|(entry_class, skills)| skills.iter().map(move |skill| (entry_class, skill)))
            .filter(|&(entry_class, skill)| {
                !is_auto_granted(entry_class, skill)
                    && (skill.race < 0 || skill.race == race)
                    && (skill.gender < 0 || skill.gender == gender)
                    && seen.insert((skill.skill_id, skill.is_active))
            })
            .map(|(_, skill)| LearnableSkill {
                skill_id: skill.skill_id,
                is_active: skill.is_active,
                required_level: skill.required_level,
                cost: skill.cost,
                prev_skill_id: skill.prev_skill_id,
            })
            .collect()
    }

    /// Looks up a single manually learnable skill for the character's class, race and gender.
    pub fn skill_learn_entry(
        &self,
        class: i32,
        race: i32,
        gender: i32,
        skill_id: u64,
    ) -> Option<LearnableSkill> {
        [class, -1]
            .into_iter()
            .filter_map(|entry_class| {
                self.class_skills
                    .get(&entry_class)
                    .map(|skills| (entry_class, skills))
            })
            .flat_map(|(entry_class, skills)| skills.iter().map(move |skill| (entry_class, skill)))
            .find(|&(entry_class, skill)| {
                !is_auto_granted(entry_class, skill)
                    && skill.skill_id == skill_id
                    && (skill.race < 0 || skill.race == race)
                    && (skill.gender < 0 || skill.gender == gender)
            })
            .map(|(_, skill)| LearnableSkill {
                skill_id: skill.skill_id,
                is_active: skill.is_active,
                required_level: skill.required_level,
                cost: skill.cost,
                prev_skill_id: skill.prev_skill_id,
            })
    }

    /// Whether a skill ID is active or passive according to the class skill table.
    pub fn skill_is_active(&self, class: i32, race: i32, gender: i32, skill_id: u64) -> bool {
        [class, -1]
            .into_iter()
            .filter_map(|class| self.class_skills.get(&class))
            .flatten()
            .find(|skill| {
                skill.skill_id == skill_id
                    && (skill.race < 0 || skill.race == race)
                    && (skill.gender < 0 || skill.gender == gender)
            })
            .is_none_or(|skill| skill.is_active)
    }

    pub fn granted_skills(
        &self,
        class: i32,
        level: i32,
        template: u32,
        race: i32,
        gender: i32,
    ) -> Vec<(u64, bool)> {
        let mut seen = std::collections::HashSet::new();
        let mut skills: Vec<_> = [class, -1]
            .into_iter()
            .filter_map(|entry_class| {
                self.class_skills
                    .get(&entry_class)
                    .map(|skills| (entry_class, skills))
            })
            .flat_map(|(entry_class, skills)| skills.iter().map(move |skill| (entry_class, skill)))
            .filter(|&(entry_class, skill)| {
                is_auto_granted(entry_class, skill)
                    && skill.required_level <= level
                    && (skill.race < 0 || skill.race == race)
                    && (skill.gender < 0 || skill.gender == gender)
            })
            .map(|(_, skill)| (skill.skill_id, skill.is_active))
            .filter(|&skill| seen.insert(skill))
            .collect();
        // The client DataCenter strips DefaultSkillSet.passiveSkillIdList, and five classes
        // omit their base movement-speed passive from SkillGetConList as well.
        if self.class_skills.contains_key(&class)
            && level >= starting_level(class)
            && let Some(speed_passive) = starting_speed_passive(class)
            && self.passivities.contains_key(&(speed_passive as i32))
            && seen.insert((speed_passive, false))
        {
            skills.push((speed_passive, false));
        }
        let skills = current_ranks(skills);
        if skills.is_empty() {
            self.template_skills
                .get(&template)
                .into_iter()
                .flatten()
                .map(|&id| (id, true))
                .collect()
        } else {
            skills
        }
    }
}

fn starting_level(class: i32) -> i32 {
    if class == 8 { 50 } else { 1 }
}

fn is_auto_granted(class: i32, skill: &SkillGrant) -> bool {
    skill.auto_learn
        || (!skill.is_active
            && skill.cost == 0
            && skill.prev_skill_id == 0
            && skill.required_level <= starting_level(class))
}

fn starting_speed_passive(class: i32) -> Option<u64> {
    match class {
        0 | 8 => Some(10001),               // Warrior, Reaper (+50 run speed)
        1 | 3 => Some(10000),               // Lancer, Berserker (+65 run speed)
        2 | 4..=7 | 10..=12 => Some(10002), // Slayer, Sorc, Archer, Priest, Mystic, Brawler, Ninja, Valkyrie (+60)
        9 => Some(10003),                   // Gunner (+75 run speed)
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_grants_starting_passives_even_when_client_datacenter_omits_default_passive_list() {
        let mut catalog = RuntimeCatalog::default();
        catalog.class_skills.insert(
            -1,
            vec![
                SkillGrant {
                    skill_id: 19100,
                    is_active: false,
                    race: 0,
                    gender: -1,
                    required_level: 1,
                    auto_learn: false,
                    cost: 0,
                    prev_skill_id: 0,
                },
                SkillGrant {
                    skill_id: 19200,
                    is_active: false,
                    race: 1,
                    gender: -1,
                    required_level: 1,
                    auto_learn: false,
                    cost: 0,
                    prev_skill_id: 0,
                },
            ],
        );
        catalog.class_skills.insert(
            4,
            vec![
                SkillGrant {
                    skill_id: 10100,
                    is_active: true,
                    race: -1,
                    gender: -1,
                    required_level: 1,
                    auto_learn: true,
                    cost: 0,
                    prev_skill_id: 0,
                },
                SkillGrant {
                    skill_id: 10002,
                    is_active: false,
                    race: -1,
                    gender: -1,
                    required_level: 1,
                    auto_learn: false,
                    cost: 0,
                    prev_skill_id: 0,
                },
                SkillGrant {
                    skill_id: 15020,
                    is_active: false,
                    race: -1,
                    gender: -1,
                    required_level: 20,
                    auto_learn: false,
                    cost: 1641,
                    prev_skill_id: 0,
                },
                SkillGrant {
                    skill_id: 15050,
                    is_active: false,
                    race: -1,
                    gender: -1,
                    required_level: 65,
                    auto_learn: false,
                    cost: 0,
                    prev_skill_id: 0,
                },
            ],
        );
        catalog.class_skills.insert(
            1,
            vec![SkillGrant {
                skill_id: 10100,
                is_active: true,
                race: -1,
                gender: -1,
                required_level: 1,
                auto_learn: true,
                cost: 0,
                prev_skill_id: 0,
            }],
        );
        catalog.passivities.insert(
            10000,
            Passivity {
                id: 10000,
                r#type: 18,
                method: 2,
                value: 65.0,
                condition: 0,
                condition_value: 0.0,
                mob_size: None,
                skill_category: None,
            },
        );

        let sorcerer_lvl1 = catalog.granted_skills(4, 1, 10105, 0, 0);
        assert!(sorcerer_lvl1.contains(&(10100, true)));
        assert!(sorcerer_lvl1.contains(&(10002, false)));
        assert!(sorcerer_lvl1.contains(&(19100, false)));
        assert!(!sorcerer_lvl1.contains(&(19200, false)));
        assert!(!sorcerer_lvl1.contains(&(15020, false)));
        assert!(!sorcerer_lvl1.contains(&(15050, false)));

        let sorcerer_lvl65 = catalog.granted_skills(4, 65, 10105, 0, 0);
        assert!(!sorcerer_lvl65.contains(&(15020, false)));
        assert!(!sorcerer_lvl65.contains(&(15050, false)));

        let learnable_ids: Vec<_> = catalog
            .learnable_skills(4, 0, 0)
            .into_iter()
            .map(|skill| skill.skill_id)
            .collect();
        assert!(!learnable_ids.contains(&10002));
        assert!(!learnable_ids.contains(&19100));
        assert!(learnable_ids.contains(&15020));
        assert!(catalog.skill_learn_entry(4, 0, 0, 10002).is_none());
        assert!(catalog.skill_learn_entry(4, 0, 0, 19100).is_none());

        let lancer_lvl1 = catalog.granted_skills(1, 1, 10102, 0, 0);
        assert!(lancer_lvl1.contains(&(10000, false)));
        assert!(lancer_lvl1.contains(&(19100, false)));
    }

    #[test]
    fn resolves_passive_crit_multiplier_and_cooldown_reset_categories() {
        let mut catalog = RuntimeCatalog::default();
        catalog.passivities.insert(
            94002,
            Passivity {
                id: 94002,
                r#type: 76,
                method: 0,
                value: 13006.0,
                condition: 0,
                condition_value: 0.0,
                mob_size: None,
                skill_category: Some(754),
            },
        );
        catalog.passivities.insert(
            94009,
            Passivity {
                id: 94009,
                r#type: 155,
                method: 3,
                value: 4.0,
                condition: 25,
                condition_value: 0.0,
                mob_size: None,
                skill_category: Some(755),
            },
        );
        let passives = [94002, 94009];
        assert_eq!(
            catalog.passive_crit_rate_multiplier(&passives, &[13001, 754, 755]),
            5.0
        );
        assert_eq!(
            catalog.passive_crit_rate_multiplier(&passives, &[13001]),
            1.0
        );
        assert_eq!(
            catalog.passive_cooldown_reset_categories(&passives, &[13001, 754, 755]),
            vec![13006]
        );
        assert!(
            catalog
                .passive_cooldown_reset_categories(&passives, &[13001])
                .is_empty()
        );
    }
}
