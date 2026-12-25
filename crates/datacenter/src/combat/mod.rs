// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
    sync::Arc,
};

use serde::{Deserialize, Serialize};

mod loading;
mod npc;
mod skills;
mod world_content;

pub(crate) use loading::*;
pub(crate) use npc::NpcSkillGroup;
pub use npc::*;
pub use skills::*;
pub(crate) use world_content::WorldContentFile;

use crate::{
    QuestNpc, SharedList,
    cache::{null_to_default, read_json},
    shared::sharing,
};

pub(crate) const NPC_TABLE_HEADER: &str = "hunting_zone_id\ttemplate_id\tshape_id\tlevel\tmax_hp\tscale\tvillager\tname\tappear_quest_id\tappear_quest_task_id\thide_quest_id\thide_quest_task_id\texp\thide_at_task_start\tattack\tdefence\tsize\twide_broadcaster\twalk_speed\trun_speed\thit_cylinders\tanger_gauge\tspawn_script_id\tdespawn_script_id\tobstacle\tbody\telite\tspecies\tshows_target\tshows_pick";

fn default_crit_bp() -> u32 {
    2500
}

fn default_one() -> i32 {
    1
}

fn default_one_f32() -> f32 {
    1.0
}

pub(crate) fn is_zero_f32(value: &f32) -> bool {
    *value == 0.0
}

pub(crate) fn is_zero_f64(value: &f64) -> bool {
    *value == 0.0
}

pub(crate) fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

pub(crate) fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

pub(crate) fn is_zero_i16(value: &i16) -> bool {
    *value == 0
}

pub(crate) fn is_zero(value: &i32) -> bool {
    *value == 0
}

fn zero_u32(value: &u32) -> bool {
    *value == 0
}

#[derive(Default)]
pub struct CombatCatalog {
    player_skills: HashMap<(u32, u32), PlayerSkill>,
    /// The one skill with a cooldown that turns into this one.
    cooldown_redirects: HashMap<(u32, u32), u32>,
    change_skill_buttons: HashMap<(u32, u32), u32>,
    /// Skills that fire at the targets of a lock-on skill.
    lock_on_shots: HashSet<(u32, u32)>,
    npc_attack_skills: HashMap<QuestNpc, Arc<[NpcAttackSkill]>>,
    reactions: HashMap<(bool, u32, u8), BodyReaction>,
    npcs: HashMap<QuestNpc, NpcTemplate>,
    spawns_by_zone: HashMap<i32, Vec<NpcSpawn>>,
    hunting_zones: HashMap<i32, Vec<u16>>,
    /// AIs that events switch an NPC to, by its number.
    switched_ai: HashMap<(QuestNpc, u32), Arc<crate::NpcCombatAi>>,
    dungeon_events: crate::DungeonEvents,
    dynamic_geo: crate::DynamicGeo,
}

impl CombatCatalog {
    /// The hunting zones whose NPCs belong to continent `zone`.
    pub fn hunting_zones(&self, zone: i32) -> &[u16] {
        self.hunting_zones.get(&zone).map_or(&[], Vec::as_slice)
    }

    /// The AI number `ai` of `npc`: 0 is the one it begins with, which may be none. `None` when
    /// it is not known.
    pub fn npc_ai(&self, npc: QuestNpc, ai: u32) -> Option<Option<&Arc<crate::NpcCombatAi>>> {
        if ai == 0 {
            Some(self.npc(npc)?.behavior.combat_ai.as_ref())
        } else {
            self.switched_ai.get(&(npc, ai)).map(Some)
        }
    }

    /// The reaction a body, a player template or an NPC's `basicActionId`, plays for `motion`.
    pub fn reaction(&self, npc: bool, body: u32, motion: u8) -> Option<&BodyReaction> {
        self.reactions.get(&(npc, body, motion))
    }

    /// The player templates that have skills.
    pub(crate) fn player_templates(&self) -> std::collections::BTreeSet<u32> {
        self.player_skills
            .keys()
            .map(|&(template, _)| template)
            .collect()
    }

    pub(crate) fn player_skill_count(&self) -> usize {
        self.player_skills.len()
    }

    pub fn from_cache(directory: &Path) -> io::Result<Self> {
        sharing(|| Self::read(directory))
    }

    fn read(directory: &Path) -> io::Result<Self> {
        let player_skills: HashMap<(u32, u32), PlayerSkill> =
            read_json::<Vec<PlayerSkill>>(&directory.join("player_skills.json"))?
                .into_iter()
                .map(|skill| ((skill.template_id, skill.skill_id), skill))
                .collect();
        let mut redirect_groups: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for skill in player_skills.values() {
            if skill.cooldown_ms > 0 && skill.redirect_skill_id != 0 {
                redirect_groups
                    .entry((skill.template_id, skill.redirect_skill_id))
                    .or_default()
                    .push(skill.skill_id);
            }
        }
        let cooldown_redirects = redirect_groups
            .into_iter()
            .filter_map(|(key, group)| (group.len() == 1).then(|| (key, group[0])))
            .collect();
        let mut change_skills = HashMap::new();
        for skill in player_skills
            .values()
            .filter(|skill| skill.redirect_skill_id != 0)
        {
            let aliases = std::iter::once(skill.redirect_skill_id).chain(
                skill
                    .connections
                    .iter()
                    .filter(|rule| rule.required_abnormality.is_some())
                    .map(|rule| rule.skill_id),
            );
            for alias in aliases {
                let entry = change_skills
                    .entry((skill.template_id, alias))
                    .or_insert(skill.skill_id);
                if *entry != skill.skill_id {
                    *entry = 0;
                }
            }
        }
        change_skills.retain(|_, id| *id != 0);
        let lock_on_shots = player_skills
            .values()
            .filter(|skill| skill.locks_on && skill.next_skill_id != 0)
            .map(|skill| (skill.template_id, skill.next_skill_id))
            .collect();
        let npc_attack_skills: HashMap<QuestNpc, Arc<[NpcAttackSkill]>> =
            read_json::<Vec<NpcSkillGroup>>(&directory.join("npc_skills.json"))?
                .into_iter()
                .filter(|g| !g.skills.is_empty())
                .map(|g| {
                    (
                        QuestNpc {
                            hunting_zone_id: g.hunting_zone_id,
                            template_id: g.template_id,
                        },
                        g.linked().into(),
                    )
                })
                .collect();
        let reactions = read_json::<Vec<BodyReaction>>(&directory.join("reactions.json"))?
            .into_iter()
            .map(|reaction| ((reaction.npc, reaction.body, reaction.motion), reaction))
            .collect();
        let npcs = load_npcs_tsv(&directory.join("npcs.tsv"))?;
        let mut spawns_by_zone = load_spawns_tsv(&directory.join("spawns.tsv"))?;
        load_ambient_npcs(&directory.join("ambient_npcs.json"), &mut spawns_by_zone)?;
        Ok(Self {
            player_skills,
            cooldown_redirects,
            change_skill_buttons: change_skills,
            lock_on_shots,
            npc_attack_skills,
            reactions,
            npcs,
            spawns_by_zone,
            hunting_zones: read_json(&directory.join("hunting_zones.json"))?,
            switched_ai: HashMap::new(),
            dungeon_events: Default::default(),
            dynamic_geo: Default::default(),
        })
    }

    pub fn apply_npc_rules(&mut self, rules: Vec<ConfiguredNpcRule>) {
        for rule in rules {
            let entry = self.npcs.entry(rule.npc).or_insert_with(|| NpcTemplate {
                key: rule.npc,
                name: rule.name.clone(),
                shape_id: rule.shape_id,
                level: rule.level.max(1),
                max_hp: rule.max_hp.max(1),
                scale: 1.0,
                is_villager: rule.is_villager,
                is_boss: rule.is_boss,
                exp: rule.exp.max(0),
                appear_quest_id: 0,
                appear_quest_task_id: 0,
                hide_quest_id: 0,
                hide_quest_task_id: 0,
                hide_at_task_start: false,
                appear_after_task: false,
                behavior: rule.behavior.clone(),
                loot: None,
                loot_bags: Vec::new(),
                class_loot: Arc::from([]),
                attack: 0.0,
                defence: 0.0,
                size: NpcSize::default(),
                wide_broadcaster: false,
                walk_speed: 60,
                run_speed: 160,
                hit_cylinders: Vec::new(),
                anger_gauge: 0,
                body: 0,
                spawn_script_id: 0,
                despawn_script_id: 0,
                obstacle: false,
                elite: false,
                species: 0,
                shows_target: false,
                shows_pick: false,
            });
            if !rule.name.is_empty() {
                entry.name = rule.name;
            }
            if rule.shape_id != 0 {
                entry.shape_id = rule.shape_id;
            }
            if rule.level > 0 {
                entry.level = rule.level;
            }
            if rule.max_hp > 0 {
                entry.max_hp = rule.max_hp;
            }
            entry.is_villager = rule.is_villager;
            entry.is_boss = rule.is_boss;
            if rule.exp > 0 {
                entry.exp = rule.exp;
            }
            entry.behavior = rule.behavior;
            if !rule.loot.is_empty() {
                entry.loot = Some(rule.loot);
            }
            for spawn in rule.spawns {
                self.spawns_by_zone
                    .entry(spawn.zone_id)
                    .or_default()
                    .push(NpcSpawn {
                        zone_id: spawn.zone_id,
                        npc: rule.npc,
                        xyz: [spawn.x, spawn.y, spawn.z],
                        heading: spawn.heading,
                        passive: false,
                        patrol_points: Vec::new(),
                    });
            }
        }
    }

    pub fn player_skill(&self, template_id: u32, skill_id: u32) -> Option<&PlayerSkill> {
        self.player_skills.get(&(template_id, skill_id))
    }

    /// The skills of one body of a class (zero-based class ID); all bodies have the same.
    pub fn class_skills(&self, class: i32) -> impl Iterator<Item = &PlayerSkill> {
        let of_class = |template: u32| template > 10_000 && template % 100 == class as u32 + 1;
        let templates = self.player_skills.keys().map(|&(template, _)| template);
        let body = templates.filter(|&template| of_class(template)).min();
        let skills = self.player_skills.iter();
        skills
            .filter(move |((template, _), _)| Some(*template) == body)
            .map(|(_, skill)| skill)
    }

    pub fn skill_cooldown(&self, template_id: u32, skill_id: u32) -> Option<&PlayerSkill> {
        self.cooldown_redirects
            .get(&(template_id, skill_id))
            .and_then(|&id| self.player_skill(template_id, id))
            .or_else(|| self.player_skill(template_id, skill_id))
    }

    pub fn change_skill_button(&self, template_id: u32, skill_id: u32) -> Option<u32> {
        self.change_skill_buttons
            .get(&(template_id, skill_id))
            .copied()
    }

    /// Whether `skill_id` fires at the targets of a lock-on skill, which must run until then.
    pub fn is_lock_on_shot(&self, template_id: u32, skill_id: u32) -> bool {
        self.lock_on_shots.contains(&(template_id, skill_id))
    }

    /// The skills somebody who learned `learned` may start: these and, from each to the next,
    /// all that they chain into, turn into or open. What a projectile does is none of them.
    pub fn startable_skills(
        &self,
        template_id: u32,
        learned: impl IntoIterator<Item = u32>,
    ) -> HashSet<u32> {
        let mut open: Vec<u32> = learned.into_iter().collect();
        let mut startable: HashSet<u32> = open.iter().copied().collect();
        while let Some(id) = open.pop() {
            let Some(skill) = self.player_skill(template_id, id) else {
                startable.extend(tera_assets::common_switch(id));
                continue;
            };
            let follow = [
                skill.next_skill_id,
                skill.connect_next_skill_id,
                skill.redirect_skill_id,
                skill.dash.map_or(0, |dash| dash.redirect_skill_id),
            ];
            let follow = follow
                .into_iter()
                .chain(skill.connections.iter().map(|rule| rule.skill_id))
                .chain(skill.opens.iter().copied());
            for id in follow.filter(|&id| id != 0) {
                let flies = self
                    .player_skill(template_id, id)
                    .is_some_and(|skill| skill.life_ms.is_some());
                if !flies && startable.insert(id) {
                    open.push(id);
                }
            }
        }
        startable
    }

    pub fn npc(&self, key: QuestNpc) -> Option<&NpcTemplate> {
        self.npcs.get(&key)
    }

    /// The skills NPC template `key` attacks with, its own or those it borrows.
    pub fn npc_attack_skills(&self, key: QuestNpc) -> &[NpcAttackSkill] {
        self.npc_attack_skills
            .get(&key.skill_lender())
            .map_or(&[], |skills| skills)
    }

    /// The same, to keep.
    pub fn shared_npc_attack_skills(&self, key: QuestNpc) -> Arc<[NpcAttackSkill]> {
        let skills = self.npc_attack_skills.get(&key.skill_lender());
        skills.cloned().unwrap_or_default()
    }

    pub fn npc_template_count(&self) -> usize {
        self.npcs.len()
    }

    pub fn dungeon_events(&self) -> &crate::DungeonEvents {
        &self.dungeon_events
    }

    pub fn dynamic_geo(&self) -> &crate::DynamicGeo {
        &self.dynamic_geo
    }

    pub fn spawns(&self, zone_id: i32) -> &[NpcSpawn] {
        self.spawns_by_zone.get(&zone_id).map_or(&[], Vec::as_slice)
    }

    /// The NPCs of the client's map that stand in `zone` when it opens and belong to no event
    /// territory: those come with their events, or with the territories that fill themselves.
    pub fn standing_spawns(&self, zone: i32) -> impl Iterator<Item = &NpcSpawn> {
        let events = self.dungeon_events();
        let mut owners = events.event_only_territories(zone);
        let placed = events.placed_territories(zone).iter();
        owners.extend(placed.filter_map(|&id| events.territory(id)));
        self.spawns(zone).iter().filter(move |spawn| {
            let owned = |territory: &&crate::EventTerritory| territory.owns(spawn.npc, spawn.xyz);
            !owners.iter().any(owned)
        })
    }

    /// The NPCs players can meet in `zone`: those that stand there and those that events bring.
    pub fn npcs_met(&self, zone: i32) -> HashSet<QuestNpc> {
        let standing = self.standing_spawns(zone).map(|spawn| spawn.npc);
        let events = self.dungeon_events();
        events.npcs_met(zone, self.hunting_zones(zone), standing.collect())
    }

    /// Every authored spawn with its continent.
    pub fn all_spawns(&self) -> impl Iterator<Item = (i32, &NpcSpawn)> {
        self.spawns_by_zone
            .iter()
            .flat_map(|(&zone, spawns)| spawns.iter().map(move |spawn| (zone, spawn)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_pair_that_gives_something_once_is_a_switch() {
        let skills: Vec<PlayerSkill> = serde_json::from_str(
            r#"[{"TemplateId":10101,"SkillId":80100,"NextSkillId":80150,
                 "SelfAbnormalities":[{"DelayMs":455,"AbnormalityId":100100}]},
                {"TemplateId":10101,"SkillId":80150,"NextSkillId":80100},
                {"TemplateId":10101,"SkillId":190100,"NextSkillId":190101},
                {"TemplateId":10101,"SkillId":190101,"NextSkillId":190100}]"#,
        )
        .unwrap();
        let [on, off, strike, second] = skills.as_slice() else {
            unreachable!()
        };
        assert_eq!(on.switched_off_by(off), Some(100_100));
        assert_eq!(off.switched_off_by(on), None);
        assert_eq!(on.switched_off_by(second), None);
        // Two steps of a combo that name each other.
        assert_eq!(strike.switched_off_by(second), None);
    }

    #[test]
    fn a_learned_skill_opens_all_it_leads_to_but_no_projectile() {
        let skills: Vec<PlayerSkill> = serde_json::from_str(
            r#"[{"TemplateId":10101,"SkillId":10100,"NextSkillId":10101,"Opens":[10110,10120]},
                {"TemplateId":10101,"SkillId":10101,"Connections":[{"SkillId":10130}]},
                {"TemplateId":10101,"SkillId":10120,"LifeMs":500,"NextSkillId":10121},
                {"TemplateId":10101,"SkillId":10130,"RedirectSkillId":10100},
                {"TemplateId":10101,"SkillId":10200}]"#,
        )
        .unwrap();
        let catalog = CombatCatalog {
            player_skills: skills
                .into_iter()
                .map(|skill| ((skill.template_id, skill.skill_id), skill))
                .collect(),
            ..Default::default()
        };
        let mut startable: Vec<_> = catalog
            .startable_skills(10_101, [10_100, 60_401_315])
            .into_iter()
            .collect();
        startable.sort_unstable();
        // The wings of a skill book can be taken off again.
        assert_eq!(
            startable,
            [10_100, 10_101, 10_110, 10_130, 60_401_314, 60_401_315]
        );
    }

    /// Run it with `--ignored` and `TERA_TEST_CATALOG` after changing the table or the client.
    #[test]
    #[ignore = "requires a local GF catalog"]
    fn borrowed_skills_exist_and_suit_who_borrows_them() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data"));
        let catalog = CombatCatalog::from_cache(&path).unwrap();
        let mut wrong = Vec::new();
        for (hunting_zone_id, template_id) in tera_assets::npc_skill_borrowers() {
            let own = QuestNpc {
                hunting_zone_id,
                template_id,
            };
            let lender = own.skill_lender();
            let name = format!("{hunting_zone_id}:{template_id}");
            let (Some(npc), Some(other)) = (catalog.npc(own), catalog.npc(lender)) else {
                wrong.push(format!("{name}: no such template"));
                continue;
            };
            let borrowed = catalog.npc_attack_skills(own);
            if borrowed.is_empty() {
                wrong.push(format!("{name}: {} has no skills", lender.template_id));
            }
            // Its own have no power where those of the lender have some.
            let idle = |skill: &NpcAttackSkill| {
                let mut same = borrowed.iter().filter(|it| it.skill_id == skill.skill_id);
                !skill.deals_damage() && same.any(NpcAttackSkill::deals_damage)
            };
            let skills = catalog.npc_attack_skills.get(&own);
            let skills = skills.map_or(&[][..], |skills| skills);
            if skills.iter().any(NpcAttackSkill::deals_damage) && !skills.iter().any(idle) {
                wrong.push(format!("{name}: has skills of its own"));
            }
            // The power of a skill fits the level of its lender.
            if (npc.level - other.level).abs() > 3 {
                wrong.push(format!("{name}: level {} and {}", npc.level, other.level));
            }
            if npc.shape_id != other.shape_id && npc.body / 100 != other.body / 100 {
                wrong.push(format!("{name}: another model"));
            }
        }
        wrong.sort();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
