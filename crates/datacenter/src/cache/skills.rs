// SPDX-License-Identifier: AGPL-3.0-only
//! Skills, abnormalities, and crests.

use super::*;

impl RuntimeCatalog {
    pub fn has_class_skills(&self) -> bool {
        !self.class_skills.is_empty()
    }

    /// Whether the catalog knows which active skills `class` learns. Without them nothing can
    /// tell a learned skill from another one.
    pub fn knows_active_skills(&self, class: i32) -> bool {
        self.class_skills
            .get(&class)
            .is_some_and(|skills| skills.iter().any(|skill| skill.is_active))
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
                is_trainer_skill(entry_class, skill)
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
                skill.skill_id == skill_id
                    && is_trainer_skill(entry_class, skill)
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

    /// The level at which player `template` learns `skill_id`, or the skill that leads to it;
    /// the lowest when several do. `None` for projectiles and skills nobody learns.
    pub fn learn_level(&self, template: u32, skill_id: u32) -> Option<i32> {
        self.learn_levels
            .get_or_init(|| self.find_learn_levels())
            .get(&(template, skill_id))
            .copied()
    }

    fn find_learn_levels(&self) -> HashMap<(u32, u32), i32> {
        let mut levels = HashMap::<(u32, u32), i32>::new();
        for template in self.combat.player_templates() {
            // 10101 is the first race and gender, and the first class.
            let (class, body) = (
                (template % 100) as i32 - 1,
                (template / 100 % 100) as i32 - 1,
            );
            let mut learned: Vec<_> = [class, -1]
                .iter()
                .filter_map(|class| self.class_skills.get(class))
                .flatten()
                .filter(|skill| {
                    skill.is_active
                        && !skill.auto_learn
                        && (skill.race < 0 || skill.race == body / 2)
                        && (skill.gender < 0 || skill.gender == body % 2)
                })
                .filter_map(|skill| {
                    let id = u32::try_from(skill.skill_id).ok()?;
                    Some((skill.required_level, id))
                })
                .collect();
            learned.sort_unstable();
            let known: HashSet<_> = learned.iter().map(|&(_, id)| id).collect();
            for (level, id) in learned {
                let mut open = vec![id];
                while let Some(id) = open.pop() {
                    if levels.contains_key(&(template, id)) {
                        continue;
                    }
                    let Some(skill) = self.combat.player_skill(template, id) else {
                        continue;
                    };
                    levels.insert((template, id), level);
                    open.extend(skill.leads_to.iter().filter(|to| !known.contains(to)));
                }
            }
        }
        levels
    }

    /// Whether a skill ID is active or passive according to the class skill table.
    /// Whether a character of this class, race and gender can have learned `skill_id`. The talents of
    /// other races it cannot; what no list has, such as skills from books, it can.
    pub fn skill_fits(&self, (class, race, gender): (i32, i32, i32), skill_id: u64) -> bool {
        let lists = [class, -1]
            .into_iter()
            .filter_map(|class| self.class_skills.get(&class));
        let mut listed = lists
            .flatten()
            .filter(|skill| skill.skill_id == skill_id)
            .peekable();
        listed.peek().is_none()
            || listed.any(|skill| {
                (skill.race < 0 || skill.race == race)
                    && (skill.gender < 0 || skill.gender == gender)
            })
    }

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

    /// The passive skills that work for a character: those granted at its level and those of
    /// `learned` it is high enough for, each once and at its current rank. A higher rank takes
    /// the place of the ranks before it.
    pub fn passive_skills(
        &self,
        class: i32,
        level: i32,
        template: u32,
        (race, gender): (i32, i32),
        learned: &[u64],
    ) -> Vec<u64> {
        let mut passives: Vec<u64> = self
            .granted_skills(class, level, template, race, gender)
            .into_iter()
            .filter_map(|(id, active)| (!active).then_some(id))
            .collect();
        let mut previous = HashMap::new();
        for skill in [class, -1]
            .into_iter()
            .filter_map(|class| self.class_skills.get(&class))
            .flatten()
            .filter(|skill| !skill.is_active)
            .filter(|skill| skill.race < 0 || skill.race == race)
            .filter(|skill| skill.gender < 0 || skill.gender == gender)
        {
            if skill.prev_skill_id != 0 {
                previous.insert(skill.skill_id, skill.prev_skill_id);
            }
            if skill.required_level <= level
                && learned.contains(&skill.skill_id)
                && !passives.contains(&skill.skill_id)
            {
                passives.push(skill.skill_id);
            }
        }
        let mut replaced = std::collections::HashSet::new();
        for mut id in &passives {
            while let Some(rank) = previous.get(id)
                && replaced.insert(*rank)
            {
                id = rank;
            }
        }
        passives.retain(|id| !replaced.contains(id));
        passives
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

// Catalog 168 keeps the active classEnhance grants but does not store their learnType.
// Keep their metadata for combat and characters that already know them.
fn is_trainer_skill(class: i32, skill: &SkillGrant) -> bool {
    let enhancement = skill.is_active
        && u32::try_from(skill.skill_id)
            .is_ok_and(|id| tera_assets::class_enhancement_skill(class, id));
    !enhancement && !is_auto_granted(class, skill)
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
    fn class_enhancement_is_not_a_free_trainer_skill() {
        let mut catalog = RuntimeCatalog::default();
        let grant = |skill_id| SkillGrant {
            skill_id,
            is_active: true,
            race: -1,
            gender: -1,
            required_level: 65,
            auto_learn: false,
            cost: 0,
            prev_skill_id: 0,
        };
        // 310100 is a normal Archer skill but a Slayer enhancement.
        catalog
            .class_skills
            .insert(2, vec![grant(300100), grant(310100)]);
        catalog
            .class_skills
            .insert(5, vec![grant(310100), grant(370100), grant(380100)]);
        for (class, id) in [(2, 300100), (2, 310100), (5, 370100), (5, 380100)] {
            assert!(catalog.skill_learn_entry(class, 0, 0, id).is_none());
            assert!(catalog.skill_is_active(class, 0, 0, id));
        }
        assert!(catalog.learnable_skills(2, 0, 0).is_empty());
        let archer = catalog.learnable_skills(5, 0, 0);
        assert_eq!(archer.len(), 1);
        assert_eq!(archer[0].skill_id, 310100);
        assert!(catalog.skill_learn_entry(5, 0, 0, 310100).is_some());
    }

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
                skill_category: None,
                also_category: None,
                prob: 1.0,
                ..Passivity::default()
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
                skill_category: Some(754),
                also_category: None,
                prob: 1.0,
                ..Passivity::default()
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
                skill_category: Some(755),
                also_category: None,
                prob: 1.0,
                ..Passivity::default()
            },
        );
        let passives = [94002, 94009];
        assert_eq!(
            catalog
                .conditional_passive(94009)
                .map(|p| (p.kind, p.value, p.skill_category)),
            Some((155, 4.0, Some(755)))
        );
        assert_eq!(
            catalog.passive_cooldown_reset_categories(&passives, &[13001, 754, 755]),
            [(13006, 1.0)]
        );
        assert!(
            catalog
                .passive_cooldown_reset_categories(&passives, &[13001])
                .is_empty()
        );
    }

    #[test]
    fn a_skill_counts_as_learned_with_the_one_that_leads_to_it() {
        let temp = tempfile::tempdir().unwrap();
        for (name, text) in [
            (
                "player_skills.json",
                r#"[{"TemplateId":10101,"SkillId":10100,"LeadsTo":[10101,10200,30100]},
                    {"TemplateId":10101,"SkillId":10101,"LeadsTo":[10102,10100]},
                    {"TemplateId":10101,"SkillId":10102},
                    {"TemplateId":10101,"SkillId":10200,"LeadsTo":[10102]},
                    {"TemplateId":10101,"SkillId":10120},
                    {"TemplateId":10101,"SkillId":30100},
                    {"TemplateId":10201,"SkillId":30100}]"#,
            ),
            (
                "class_skills.json",
                r#"{"0":[{"SkillId":10100,"IsActive":true,"RequiredLevel":1,"Race":-1,"Gender":-1,"AutoLearn":false},
                         {"SkillId":10200,"IsActive":true,"RequiredLevel":6,"Race":-1,"Gender":-1,"AutoLearn":false},
                         {"SkillId":30100,"IsActive":true,"RequiredLevel":1,"Race":0,"Gender":0,"AutoLearn":true},
                         {"SkillId":30100,"IsActive":true,"RequiredLevel":9,"Race":0,"Gender":1,"AutoLearn":false}]}"#,
            ),
        ] {
            std::fs::write(temp.path().join(name), text).unwrap();
        }
        let catalog = RuntimeCatalog::from_cache(temp.path()).unwrap();
        let level = |skill| catalog.learn_level(10101, skill);
        // Both links of the chain, but the next rank keeps its own level.
        assert_eq!(
            [10100, 10101, 10102, 10200].map(level),
            [Some(1), Some(1), Some(1), Some(6)]
        );
        // A projectile that no skill leads to.
        assert_eq!(level(10120), None);
        // A starting skill counts by whoever teaches it; without a teacher, by what leads to it.
        assert_eq!(level(30100), Some(1));
        assert_eq!(catalog.learn_level(10201, 30100), Some(9));
    }
}
