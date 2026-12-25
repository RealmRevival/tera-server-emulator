// SPDX-License-Identifier: AGPL-3.0-only

use super::presentation::Viewer;
use super::{
    DespawnedNpc, NEXT_WORLD_NPC_ID, NpcRegistry, NpcVisibility, SpawnedNpc, VisibleWorldNpc,
    WorldSpace, dist_sq_2d, game_id,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tera_database::SavedQuest;
use tera_datacenter::{Applicant, NpcSpawn, RuntimeCatalog, WorkNpcSpawn};
use tera_protocol::packets::S_SPAWN_NPC;
use tokio::time::Instant;

use crate::party::CopyKind;

const NPC_SPAWN_GRACE: Duration = Duration::from_millis(1_500);

impl SpawnedNpc {
    pub fn spawn_packet(&self) -> S_SPAWN_NPC {
        let [x, y, z] = self.xyz;
        let attackable = !self.template.is_villager;
        S_SPAWN_NPC {
            GameId: self.game_id,
            Parts: self.part_entries(),
            X: x,
            Y: y,
            Z: z,
            Heading: self.heading,
            TemplateId: self.template.key.template_id,
            HuntingZoneId: self.template.key.hunting_zone_id,
            ShapeId: self.template.shape_id as i32,
            Level: self.template.level,
            MaxHp: self.max_hp,
            HpLevel: self.hp_level(),
            Relation: if attackable { 10 } else { 12 },
            Villager: !attackable,
            Aggressive: attackable && self.template.behavior.aggressive,
            Target: self.aggro_target.map_or(0, game_id),
            WalkSpeed: self.walk_speed(),
            RunSpeed: self.run_speed(),
            NpcName: shown_name(&self.template.name),
            SpawnScript: self.template.spawn_script_id,
            Owner: self
                .player_owner
                .as_ref()
                .map_or(0, |owner| game_id(owner.char_id)),
            FlightInteractionType: self.interaction_rule(),
            ..Default::default()
        }
    }
}

/// The name over the head of an NPC. Whoever has none in the client's own table carries the
/// Korean one of the developers in the catalog, which is not meant for players: none is shown.
fn shown_name(name: &str) -> String {
    let hangul = |c| matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7a3}');
    if name.contains(hangul) {
        String::new()
    } else {
        name.to_owned()
    }
}

/// Whether a quest may look for the NPC just where the map shows it: villagers, whoever a quest
/// brings, takes away or sends the player to. Several of them on one point take turns there.
fn keeps_its_place(catalog: &RuntimeCatalog, key: tera_datacenter::QuestNpc) -> bool {
    catalog.is_quest_contact(key)
        || catalog.combat.npc(key).is_some_and(|npc| {
            npc.is_villager || npc.appear_quest_id != 0 || npc.hide_quest_id != 0
        })
}

/// The next place beside a point on which the client's map shows several monsters: it names a
/// pack by a single point. An emulator choice: the first keeps the point and the others stand
/// around it in a spiral, each at the next place to which one can walk from there without a wall
/// or a drop in between. `last` is the number of the place given before. Without any such place
/// they share the point.
fn beside(zone: i32, point: [f32; 3], last: &mut u32) -> [f32; 3] {
    const STEP: f32 = 90.0;
    /// Turns each one away from all before it.
    const GOLDEN_ANGLE: f32 = 2.399_963;
    /// About 570 units away.
    const FARTHEST: u32 = 40;
    let start = crate::game::terrain::settle(zone, point);
    while *last < FARTHEST {
        *last += 1;
        let (sin, cos) = (*last as f32 * GOLDEN_ANGLE).sin_cos();
        let far = STEP * (*last as f32).sqrt();
        let aside = [point[0] + far * cos, point[1] + far * sin, start[2]];
        let walk = crate::game::terrain::walk_reachable(zone, start, aside, true);
        if walk.reached {
            return walk.end;
        }
    }
    point
}

impl NpcRegistry {
    pub fn ensure_space(&mut self, space: WorldSpace, catalog: &RuntimeCatalog) {
        if !self.initialized_spaces.insert(space) {
            return;
        }
        let encounter_npcs: HashSet<_> = catalog
            .encounter_stages(space.zone_id())
            .flat_map(|(_, spawns)| spawns.iter().map(|spawn| spawn.npc))
            .collect();
        let open_world = tera_assets::dungeon_place(space.zone_id()).is_none();
        let mut crowds = HashMap::<_, u32>::new();
        for spawn in catalog.combat.standing_spawns(space.zone_id()) {
            if encounter_npcs.contains(&spawn.npc) {
                continue;
            }
            if !open_world || keeps_its_place(catalog, spawn.npc) {
                self.insert_spawn(space, catalog, spawn, None);
                continue;
            }
            let Some(last) = crowds.get_mut(&spawn.xyz.map(f32::to_bits)) else {
                crowds.insert(spawn.xyz.map(f32::to_bits), 0);
                self.insert_spawn(space, catalog, spawn, None);
                continue;
            };
            let spawn = NpcSpawn {
                xyz: beside(space.zone_id(), spawn.xyz, last),
                ..spawn.clone()
            };
            self.insert_spawn(space, catalog, &spawn, None);
        }
        self.open_events(space, catalog);
    }

    pub(super) fn insert_spawn(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
        spawn: &NpcSpawn,
        work_origin: Option<(i32, [f32; 3])>,
    ) -> Option<&mut SpawnedNpc> {
        let template = catalog.combat.npc(spawn.npc)?.clone();
        let id = NEXT_WORLD_NPC_ID.fetch_add(1, Ordering::Relaxed);
        let max_hp = template.max_hp.max(1);
        let key = template.key;
        let recovers_at = tera_assets::npc_hp_recovery(key.hunting_zone_id, key.template_id)
            .map(|(_, seconds)| Instant::now() + Duration::from_secs(seconds.max(1)));
        let mut attack_skills = catalog.combat.shared_npc_attack_skills(spawn.npc);
        if template.scale != 1.0 {
            for skill in Arc::make_mut(&mut attack_skills) {
                skill.reach_as_far_as(template.scale);
            }
        }
        let suicides = super::gifts::suicides(&attack_skills, max_hp, catalog);
        // Above or below the ground a monster could never take a step. Villagers may sit on
        // things the geometry leaves out.
        let xyz = if template.is_villager || spawn.passive {
            spawn.xyz
        } else {
            crate::game::terrain::settle(space.zone_id(), spawn.xyz)
        };
        let encore = self.events.current_encore();
        let mission = self.events.current_mission();
        self.npcs.insert(
            id,
            SpawnedNpc {
                game_id: id,
                space,
                presentation: super::presentation::Presentation::new(&template),
                template,
                attack_skills,
                spawn_xyz: xyz,
                spawn_heading: spawn.heading,
                fought_from: None,
                xyz,
                heading: spawn.heading,
                hp: max_hp,
                max_hp,
                alive: true,
                passive: spawn.passive,
                patrol_points: spawn.patrol_points.clone(),
                patrol_index: 0,
                one_way: false,
                next_patrol_at: None,
                next_balloon_at: None,
                wander_target: None,
                wander_rng: crate::damage::SplitMix(id),
                alert_target: None,
                returning: false,
                state: super::NpcStatus::Peace,
                noted_state: super::NpcStatus::Peace,
                engage_after: None,
                aggro_target: None,
                active_attack: None,
                air_reaction: None,
                reaction: None,
                parts: HashMap::new(),
                wear: Default::default(),
                repeats: Vec::new(),
                effects: Default::default(),
                next_attack_at: None,
                combat_ai: Default::default(),
                attacks_started: 0,
                respawn_at: None,
                encounter: None,
                work_origin,
                abnormalities: Vec::new(),
                abnormality_levels: HashMap::new(),
                abnormality_damage: HashMap::new(),
                abnormality_frames: Vec::new(),
                left_behind: Vec::new(),
                suicides,
                repeated_skill: tera_assets::npc_repeated_skill(
                    spawn.npc.hunting_zone_id,
                    spawn.npc.template_id,
                )
                .map(|(skill, ms)| (skill, Duration::from_millis(u64::from(ms)))),
                death_skill: tera_assets::npc_death_skill(
                    spawn.npc.hunting_zone_id,
                    spawn.npc.template_id,
                ),
                last_act: None,
                fear: None,
                cut_short: false,
                aftermath: Vec::new(),
                abnormality_follow_ups: Vec::new(),
                hp_changes: Vec::new(),
                abnormality_casters: HashMap::new(),
                shield: Default::default(),
                abnormality_ticks: HashMap::new(),
                stat_links: Default::default(),
                abnormality_strength: HashMap::new(),
                ai_off: false,
                threat: HashMap::new(),
                spread: HashMap::new(),
                aggro_decay_at: None,
                forced_top: None,
                anger: 0,
                enraged_until: None,
                event_territory: None,
                event_place: None,
                event_party: None,
                hp_events_fired: Vec::new(),
                npc_target: None,
                dialog_partners: Default::default(),
                last_player_attacker: None,
                tally: Default::default(),
                moving_speed: None,
                summoner: None,
                player_owner: None,
                decoy: None,
                route: Default::default(),
                path_retry_at: None,
                path_failures: 0,
                chased: None,
                back: false,
                encore,
                in_fight: false,
                ai_switched: false,
                recovers_at,
                mission,
                on_orders: false,
                untouchable: false,
                ordered: None,
                air: None,
            },
        );
        self.npcs.get_mut(&id)
    }

    pub fn spawn_work(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
        work_origin: (i32, [f32; 3]),
        heading: i16,
        spawns: &[WorkNpcSpawn],
    ) -> bool {
        let mut added = false;
        let [x, y, z] = work_origin.1;
        for spawn in spawns {
            let (min, max) = (spawn.min_distance, spawn.max_distance);
            if !(1..=64).contains(&spawn.count)
                || !(0.0..=max).contains(&min)
                || !max.is_finite()
                || catalog.combat.npc(spawn.npc).is_none()
            {
                continue;
            }
            let existing = self
                .npcs
                .within(space)
                .filter(|npc| {
                    npc.alive
                        && npc.template.key == spawn.npc
                        && npc.work_origin == Some(work_origin)
                })
                .count();
            for _ in existing..spawn.count as usize {
                let position = (0..8).find_map(|_| {
                    let angle = self.unit_roll() * std::f32::consts::TAU;
                    let radius = min + self.unit_roll() * (max - min);
                    let xyz = [x + angle.cos() * radius, y + angle.sin() * radius, z];
                    xyz.iter().all(|v| v.abs() <= 1_000_000.0).then_some(xyz)
                });
                let Some(xyz) = position else { break };
                self.insert_spawn(
                    space,
                    catalog,
                    &NpcSpawn {
                        zone_id: space.zone_id(),
                        npc: spawn.npc,
                        xyz,
                        heading,
                        passive: false,
                        patrol_points: Vec::new(),
                    },
                    Some(work_origin),
                );
                added = true;
            }
        }
        added
    }

    pub fn has_work_npcs(&self, space: WorldSpace) -> bool {
        space.is_for(CopyKind::Battleground)
            || self
                .npcs
                .within(space)
                .any(|npc| npc.work_origin.is_some() || npc.player_owner.is_some())
    }

    #[cfg(test)]
    pub fn spawn_near(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
        origin: [f32; 3],
        already_visible: &mut HashSet<u64>,
        known: &HashMap<i32, &SavedQuest>,
        who: Applicant,
    ) -> NpcVisibility {
        let nothing = HashMap::new();
        self.spawn_near_but(
            space,
            catalog,
            origin,
            already_visible,
            (known, who),
            &nothing,
        )
    }

    /// The same for a player who has taken what some NPCs in the air had for it: those are not
    /// there for it until the time noted for them.
    pub fn spawn_near_but(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
        origin: [f32; 3],
        already_visible: &mut HashSet<u64>,
        (known, who): (&HashMap<i32, &SavedQuest>, Applicant),
        taken: &HashMap<u64, Instant>,
    ) -> NpcVisibility {
        self.ensure_space(space, catalog);
        let mut result = NpcVisibility::default();
        let now = tokio::time::Instant::now();
        if space.is_for(CopyKind::Private) {
            self.sync_encounters(space, catalog, known, already_visible, &mut result, now);
        }
        let viewer = Viewer::new(catalog, known, who);
        for npc in self.npcs.within_mut(space) {
            if !npc.alive {
                continue;
            }
            if let Some((_, at)) = npc.encounter
                && at > now
            {
                result.next_encounter_spawn =
                    Some(result.next_encounter_spawn.map_or(at, |old| old.min(at)));
                continue;
            }
            let taken = taken.get(&npc.game_id).is_some_and(|&until| until > now);
            if taken || !viewer.sees(npc) {
                if already_visible.remove(&npc.game_id) {
                    // Quest phases are per viewer. A player leaving a phase must not
                    // interrupt an attack against someone still watching the shared NPC.
                    if space.is_for(CopyKind::Private) {
                        npc.alert_target = None;
                        npc.aggro_target = None;
                        npc.active_attack = None;
                        npc.combat_ai.reset();
                    }
                    result.despawned.push(DespawnedNpc {
                        game_id: npc.game_id,
                        xyz: npc.xyz,
                        reason: 2,
                        despawn_script_id: npc.template.despawn_script_id,
                    });
                }
                continue;
            }
            let d2 = dist_sq_2d(npc.xyz, origin);
            let (spawn_sq, despawn_sq) = npc.presentation.ranges;
            if d2 > despawn_sq {
                if already_visible.remove(&npc.game_id) {
                    result.despawned.push(DespawnedNpc {
                        game_id: npc.game_id,
                        xyz: npc.xyz,
                        reason: 1,
                        despawn_script_id: npc.template.despawn_script_id,
                    });
                }
                continue;
            }
            if d2 <= spawn_sq && already_visible.insert(npc.game_id) {
                if npc.aggro_target.is_none() {
                    npc.engage_after = Some(Instant::now() + NPC_SPAWN_GRACE);
                }
                if !npc.template.is_villager {
                    tracing::debug!(
                        target: "npc",
                        "Spawning {}:{} (gid={:#x}, shape={}) at ({:.0},{:.0},{:.0}) dist={:.0}",
                        npc.template.key.hunting_zone_id,
                        npc.template.key.template_id,
                        npc.game_id,
                        npc.template.shape_id,
                        npc.xyz[0],
                        npc.xyz[1],
                        npc.xyz[2],
                        d2.sqrt()
                    );
                }
                result.spawned.push(VisibleWorldNpc {
                    game_id: npc.game_id,
                    npc: npc.template.key,
                    xyz: npc.xyz,
                    is_villager: npc.template.is_villager,
                    packet: npc.spawn_packet(),
                    abnormalities: npc.carried(Instant::now(), catalog),
                    flight: npc.flight_frames(catalog, now),
                });
            }
        }
        result
    }

    /// Despawns the markers whose objective is done, leaving story scene actors (like `599:202`)
    /// intact during a departure script (#21, #42).
    pub fn despawn_hidden_markers(
        &self,
        space: WorldSpace,
        already_visible: &mut HashSet<u64>,
        known: &HashMap<i32, &SavedQuest>,
    ) -> Vec<DespawnedNpc> {
        let mut despawned = Vec::new();
        for npc in self.npcs.within(space) {
            if !npc.alive || !npc.is_marker() || npc.visible_in_phase(known) {
                continue;
            }
            if already_visible.remove(&npc.game_id) {
                despawned.push(DespawnedNpc {
                    game_id: npc.game_id,
                    xyz: npc.xyz,
                    reason: 2,
                    despawn_script_id: npc.template.despawn_script_id,
                });
            }
        }
        despawned
    }

    fn sync_encounters(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
        known: &HashMap<i32, &SavedQuest>,
        visible: &mut HashSet<u64>,
        result: &mut NpcVisibility,
        now: tokio::time::Instant,
    ) {
        let mut pending: Vec<_> = catalog
            .encounter_stages(space.zone_id())
            .filter(|&((quest, task), _)| {
                known
                    .get(&quest)
                    .is_some_and(|row| !row.completed && row.step == task)
            })
            .flat_map(|(_, spawns)| spawns.iter().copied())
            .collect();
        self.npcs.retain_within(space, |npc| {
            let Some((spawn, _)) = npc.encounter else {
                return true;
            };
            if let Some(index) = pending.iter().position(|row| *row == spawn) {
                pending.swap_remove(index);
                return true;
            }
            if visible.remove(&npc.game_id) && npc.alive {
                result.despawned.push(DespawnedNpc {
                    game_id: npc.game_id,
                    xyz: npc.xyz,
                    reason: 2,
                    despawn_script_id: npc.template.despawn_script_id,
                });
            }
            false
        });
        for spawn in pending {
            let position = spawn.position;
            // The events of the map bring the same actors to a player who has come this far in
            // it. The stage stands in for them after a new login, when the events are over.
            let at = [position.x, position.y, position.z];
            let present = self.npcs.within(space).any(|npc| {
                npc.alive
                    && npc.encounter.is_none()
                    && npc.encore.is_none()
                    && npc.template.key == spawn.npc
                    && dist_sq_2d(npc.spawn_xyz, at) < 100.0 * 100.0
            });
            if present {
                continue;
            }
            let placement = NpcSpawn {
                zone_id: position.zone_id,
                npc: spawn.npc,
                xyz: at,
                heading: spawn.heading,
                passive: false,
                patrol_points: Vec::new(),
            };
            if let Some(npc) = self.insert_spawn(space, catalog, &placement, None) {
                npc.template.is_boss |= spawn.boss;
                npc.encounter = Some((
                    spawn,
                    now + Duration::from_millis(u64::from(spawn.delay_ms)),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::shown_name;

    #[test]
    fn a_name_of_the_developers_is_not_shown() {
        assert_eq!(shown_name("Jerad"), "Jerad");
        assert_eq!(shown_name("\u{ACBD}\u{BE44}\u{BCD1} 2"), "");
        assert_eq!(shown_name(""), "");
    }
}
