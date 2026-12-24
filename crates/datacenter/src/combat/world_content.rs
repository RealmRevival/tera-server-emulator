// SPDX-License-Identifier: AGPL-3.0-only
//! NPC rules from the world content file: combat AI, loot, balloons, movement, perception and placements.

use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldContentFile {
    #[serde(default)]
    npc_phases: Vec<WorldNpcPhase>,
    #[serde(default)]
    npc_placements: Vec<WorldNpcPlacement>,
    #[serde(default)]
    npc_perceptions: Vec<WorldNpcPerception>,
    #[serde(default)]
    npc_aggro: Vec<WorldNpcAggro>,
    #[serde(default)]
    npc_patrols: Vec<WorldNpcPatrol>,
    #[serde(default)]
    npc_random_moves: Vec<WorldNpcRandomMove>,
    #[serde(default)]
    npc_balloons: Vec<WorldNpcBalloon>,
    #[serde(default)]
    loot_bags: Vec<WorldLootBag>,
    #[serde(default)]
    npc_loot: Vec<WorldNpcLoot>,
    #[serde(default)]
    npc_combat_ai: Vec<WorldNpcCombatAi>,
    #[serde(default)]
    npc_ai_relatives: Vec<WorldNpcAiRelative>,
    #[serde(default)]
    npc_parties: Vec<WorldNpcParty>,
    #[serde(default)]
    dungeon_events: Vec<crate::DungeonEvent>,
    #[serde(default)]
    event_territories: Vec<crate::EventTerritory>,
    #[serde(default)]
    field_missions: Vec<crate::FieldMission>,
    #[serde(default)]
    geo_doors: Vec<crate::GeoDoor>,
    #[serde(default)]
    geo_shuttles: Vec<crate::GeoShuttle>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcLoot {
    npc: WorldNpcKey,
    #[serde(default)]
    bags: Vec<WorldNpcLootBag>,
    #[serde(default)]
    class_bags: Vec<WorldNpcClassBag>,
}

#[derive(Deserialize)]
struct WorldNpcClassBag {
    class: i32,
    #[serde(flatten)]
    bag: WorldNpcLootBag,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcLootBag {
    chance_bp: f64,
    /// ID of the shared item list in `lootBags`.
    bag: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldLootBag {
    id: u32,
    items: Vec<NpcLootItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcBalloon {
    npc: WorldNpcKey,
    #[serde(flatten)]
    balloon: NpcBalloonRule,
}

#[derive(Deserialize)]
struct WorldNpcParty {
    npc: WorldNpcKey,
    #[serde(flatten)]
    party: crate::NpcParty,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcAiKey {
    hunting_zone_id: u16,
    template_id: u32,
    /// The number of an AI that events switch it to; absent for the one it begins with.
    #[serde(default)]
    ai: Option<u32>,
}

#[derive(Deserialize)]
struct WorldNpcCombatAi {
    npc: WorldNpcAiKey,
    #[serde(flatten)]
    profile: crate::NpcCombatAi,
}

/// An NPC without an authored AI that borrows the one of a relative.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcAiRelative {
    npc: WorldNpcKey,
    relative: WorldNpcKey,
    /// What its skill IDs are higher by.
    skill_offset: i32,
    /// Skills of the NPC that are of another kind than those of the relative.
    #[serde(default)]
    unlike: Vec<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcRandomMove {
    npc: WorldNpcKey,
    #[serde(flatten)]
    random_move: NpcRandomMove,
}

/// How far from the place a route names the one who walks it may stand.
const PATROL_START: f32 = 30.0;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcPatrol {
    npc: WorldNpcKey,
    zone_id: i32,
    /// Where the one stands that walks it; all of its kind on the map do without.
    #[serde(default)]
    at: Option<[f32; 2]>,
    points: Vec<[f32; 3]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcAggro {
    npc: WorldNpcKey,
    #[serde(default)]
    shape_id: u32,
    aggro: NpcAggroRule,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcPerception {
    npc: WorldNpcKey,
    #[serde(default)]
    shape_id: u32,
    perception: WorldPerceptionSpec,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldPerceptionSpec {
    #[serde(default)]
    alert_radius: f32,
    #[serde(default = "default_full_angle")]
    alert_angle: f32,
    #[serde(default)]
    view_radius: f32,
    #[serde(default = "default_full_angle")]
    view_angle: f32,
    #[serde(default)]
    aggressive: bool,
    #[serde(default)]
    passive_caution: bool,
    #[serde(default)]
    leash_range: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcPhase {
    npc: WorldNpcKey,
    #[serde(default)]
    shape_id: u32,
    #[serde(default)]
    appear: Option<QuestPhaseRef>,
    #[serde(default)]
    hide: Option<QuestPhaseRef>,
    #[serde(default)]
    hide_after_task: bool,
    #[serde(default)]
    appear_after_task: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcKey {
    hunting_zone_id: u16,
    template_id: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuestPhaseRef {
    #[serde(default)]
    quest_id: i32,
    #[serde(default)]
    task_id: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorldNpcPlacement {
    continent_id: i32,
    hunting_zone_id: u16,
    template_id: u32,
    x: f32,
    y: f32,
    z: f32,
    #[serde(default)]
    heading: Option<i16>,
}

impl CombatCatalog {
    pub fn apply_world_content(&mut self, text: &str) -> io::Result<()> {
        let content: WorldContentFile = serde_json::from_str(text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        self.dungeon_events
            .extend(content.dungeon_events, content.event_territories);
        self.dungeon_events.add_missions(content.field_missions);
        self.dynamic_geo
            .extend(content.geo_doors, content.geo_shuttles);
        for entry in content.npc_combat_ai {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            if let Some(ai) = entry.npc.ai {
                self.switched_ai.insert((key, ai), entry.profile);
            } else if let Some(npc) = self.npcs.get_mut(&key) {
                npc.behavior.combat_ai = Some(entry.profile);
            }
        }
        for entry in content.npc_ai_relatives {
            let key = |npc: WorldNpcKey| QuestNpc {
                hunting_zone_id: npc.hunting_zone_id,
                template_id: npc.template_id,
            };
            let (own, relative) = (key(entry.npc), key(entry.relative));
            let relative = self.npcs.get(&relative);
            let Some(ai) = relative.and_then(|npc| npc.behavior.combat_ai.as_ref()) else {
                continue;
            };
            let skills = self.npc_attack_skills(own);
            let ai = ai.for_relative(entry.skill_offset, |id| {
                !entry.unlike.contains(&id) && skills.iter().any(|skill| skill.skill_id == id)
            });
            if let Some(npc) = self.npcs.get_mut(&own)
                && npc.behavior.combat_ai.is_none()
            {
                npc.behavior.combat_ai = Some(ai);
            }
        }
        for entry in content.npc_parties {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            if let Some(npc) = self.npcs.get_mut(&key) {
                npc.behavior.party = Some(entry.party);
            }
        }
        for phase in content.npc_phases {
            let key = QuestNpc {
                hunting_zone_id: phase.npc.hunting_zone_id,
                template_id: phase.npc.template_id,
            };
            let Some(npc) = self.npcs.get_mut(&key) else {
                continue;
            };
            if phase.shape_id != 0 && npc.shape_id != 0 && npc.shape_id != phase.shape_id {
                continue;
            }
            if let Some(appear) = phase.appear {
                npc.appear_quest_id = appear.quest_id;
                npc.appear_quest_task_id = appear.task_id;
                npc.appear_after_task = phase.appear_after_task && appear.task_id > 0;
            }
            if let Some(hide) = phase.hide {
                npc.hide_quest_id = hide.quest_id;
                npc.hide_quest_task_id = hide.task_id;
                npc.hide_at_task_start = !phase.hide_after_task && hide.task_id > 0;
            }
        }
        for placement in content.npc_placements {
            let key = QuestNpc {
                hunting_zone_id: placement.hunting_zone_id,
                template_id: placement.template_id,
            };
            let list = self
                .spawns_by_zone
                .entry(placement.continent_id)
                .or_default();
            // Authored route points have headings and can be very close together. A position
            // without a heading can also describe an approximate match to an existing actor.
            let tolerance = if placement.heading.is_some() {
                1.0
            } else {
                200.0
            };
            let existing = list.iter_mut().find(|existing| {
                existing.npc == key && {
                    let dx = existing.xyz[0] - placement.x;
                    let dy = existing.xyz[1] - placement.y;
                    let dz = existing.xyz[2] - placement.z;
                    dx * dx + dy * dy + dz * dz <= tolerance * tolerance
                }
            });
            if let Some(existing) = existing {
                if let Some(heading) = placement.heading {
                    existing.heading = heading;
                }
            } else {
                list.push(NpcSpawn {
                    zone_id: placement.continent_id,
                    npc: key,
                    xyz: [placement.x, placement.y, placement.z],
                    heading: placement.heading.unwrap_or_default(),
                    passive: false,
                    patrol_points: Vec::new(),
                });
            }
        }
        for route in content.npc_patrols {
            if route.points.is_empty()
                || route
                    .points
                    .iter()
                    .flatten()
                    .any(|value| !value.is_finite())
            {
                continue;
            }
            let Some(spawns) = self.spawns_by_zone.get_mut(&route.zone_id) else {
                continue;
            };
            for spawn in spawns.iter_mut().filter(|spawn| {
                let near = |at: [f32; 2]| {
                    (spawn.xyz[0] - at[0]).hypot(spawn.xyz[1] - at[1]) <= PATROL_START
                };
                spawn.npc.hunting_zone_id == route.npc.hunting_zone_id
                    && spawn.npc.template_id == route.npc.template_id
                    && route.at.is_none_or(near)
            }) {
                spawn.patrol_points.clone_from(&route.points);
            }
        }
        for entry in content.npc_perceptions {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            let Some(npc) = self.npcs.get_mut(&key) else {
                continue;
            };
            if entry.shape_id != 0 && npc.shape_id != 0 && npc.shape_id != entry.shape_id {
                continue;
            }
            npc.behavior.alert_radius = entry.perception.alert_radius.max(0.0);
            npc.behavior.alert_angle = entry.perception.alert_angle.clamp(1.0, 360.0);
            npc.behavior.view_angle = entry.perception.view_angle.clamp(1.0, 360.0);
            npc.behavior.aggressive = entry.perception.aggressive;
            npc.behavior.passive_caution = entry.perception.passive_caution;
            npc.behavior.aggro_radius = if entry.perception.aggressive {
                entry.perception.view_radius.max(0.0)
            } else {
                0.0
            };
            if entry.perception.leash_range > 0.0 {
                npc.behavior.leash_range = entry.perception.leash_range;
            }
        }
        for entry in content.npc_aggro {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            let Some(npc) = self.npcs.get_mut(&key) else {
                continue;
            };
            let rule = entry.aggro;
            let finite = [
                rule.view_radius,
                rule.view_angle,
                rule.sight_weight,
                rule.hate_skill_weight,
                rule.big_reaction_weight,
                rule.send_stack_rate,
                rule.send_stack_rate_first,
                rule.receive_rate,
                rule.clan_distance,
            ]
            .iter()
            .all(|value| value.is_finite() && *value >= 0.0);
            if !finite || entry.shape_id != 0 && npc.shape_id != 0 && npc.shape_id != entry.shape_id
            {
                continue;
            }
            npc.behavior.aggro = Some(rule);
        }
        for entry in content.npc_random_moves {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            if let Some(npc) = self.npcs.get_mut(&key) {
                npc.behavior.random_move = Some(entry.random_move);
            }
        }
        for entry in content.npc_balloons {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            if let Some(npc) = self.npcs.get_mut(&key)
                && !entry.balloon.messages.is_empty()
                && entry.balloon.interval_ms > 0
                && entry.balloon.probability > 0.0
            {
                npc.behavior.balloon = Some(entry.balloon);
            }
        }
        let lists: HashMap<u32, Arc<[NpcLootItem]>> = content
            .loot_bags
            .into_iter()
            .map(|bag| (bag.id, Arc::from(bag.items)))
            .collect();
        for entry in content.npc_loot {
            let key = QuestNpc {
                hunting_zone_id: entry.npc.hunting_zone_id,
                template_id: entry.npc.template_id,
            };
            let Some(npc) = self.npcs.get_mut(&key) else {
                continue;
            };
            let bag = |bag: WorldNpcLootBag| {
                let items = lists.get(&bag.bag).cloned().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "NPC {}:{} references missing loot bag {}",
                            key.hunting_zone_id, key.template_id, bag.bag
                        ),
                    )
                })?;
                Ok(NpcLootBag {
                    chance_bp: bag.chance_bp,
                    items,
                })
            };
            npc.loot_bags = entry.bags.into_iter().map(bag).collect::<io::Result<_>>()?;
            npc.class_loot = entry
                .class_bags
                .into_iter()
                .map(|entry| Ok((entry.class, bag(entry.bag)?)))
                .collect::<io::Result<_>>()?;
        }
        self.add_dungeon_loot();
        Ok(())
    }

    /// Adds what the bosses of dungeons drop besides their ordinary loot.
    fn add_dungeon_loot(&mut self) {
        for loot in tera_assets::dungeon_loot() {
            let key = QuestNpc {
                hunting_zone_id: loot.hunting_zone_id,
                template_id: loot.template_id,
            };
            let Some(npc) = self.npcs.get_mut(&key) else {
                continue;
            };
            let bag = NpcLootBag {
                chance_bp: loot.chance.clamp(0.0, 1.0) * 10_000.0,
                items: Arc::from([NpcLootItem {
                    item_id: loot.item_id,
                    min_amount: loot.min_amount,
                    max_amount: loot.max_amount,
                    weight_bp: 1,
                }]),
            };
            npc.loot_bags
                .extend(std::iter::repeat_n(bag, loot.drops as usize));
        }
    }
}
