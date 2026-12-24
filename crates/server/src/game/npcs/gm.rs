// SPDX-License-Identifier: AGPL-3.0-only
//! NPC changes for GM commands: spawning, killing, removing, enraging, calming, pausing and
//! territory spawns around the GM.

use tokio::time::Instant;

use tera_datacenter::{NpcSpawn, QuestNpc, RuntimeCatalog};
use tera_protocol::{
    packets::{S_CREATURE_CHANGE_HP, S_DESPAWN_NPC},
    wire::Packet,
};

use super::{NpcRegistry, WorldSpace, dist_sq_2d};
use crate::online::{Online, WorkEvent};

/// The event territory GM spawns carry: they never respawn and no event waits for them.
const GM_TERRITORY: u32 = u32::MAX;

/// What a GM command does to the NPCs it selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GmNpcAction {
    Kill,
    Enrage,
    Calm,
    ClearAggro,
    Pause,
    Resume,
}

impl NpcRegistry {
    /// Spawns `count` NPCs of `key` in a ring around `origin`; returns how many appeared.
    pub fn gm_spawn(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        (key, count): (QuestNpc, u32),
        (origin, heading): ([f32; 3], i16),
    ) -> usize {
        self.void_attempt(space);
        self.ensure_space(space, catalog);
        let mut spawned = 0;
        for index in 0..count {
            let angle = index as f32 * std::f32::consts::TAU / count.max(1) as f32;
            let radius = if count > 1 { 80.0 } else { 60.0 };
            let spawn = NpcSpawn {
                zone_id: space.zone_id(),
                npc: key,
                xyz: [
                    origin[0] + radius * angle.cos(),
                    origin[1] + radius * angle.sin(),
                    origin[2],
                ],
                heading,
                passive: false,
                patrol_points: Vec::new(),
            };
            if let Some(npc) = self.insert_spawn(space, catalog, &spawn, None) {
                npc.event_territory = Some(GM_TERRITORY);
                spawned += 1;
            }
        }
        if spawned > 0 {
            super::events::notify_space(online, space, || WorkEvent::RefreshNpcs);
        }
        spawned
    }

    /// Applies `action` to the living NPCs of `space` within `range` of `origin`; returns how
    /// many it touched.
    pub fn gm_act(
        &mut self,
        online: &Online,
        space: WorldSpace,
        origin: [f32; 3],
        range: f32,
        action: GmNpcAction,
    ) -> usize {
        self.void_attempt(space);
        let now = Instant::now();
        let ids: Vec<u64> = self
            .npcs
            .within(space)
            .filter(|npc| {
                npc.alive
                    && dist_sq_2d(npc.xyz, origin) <= range * range
                    && (action != GmNpcAction::Kill || !npc.template.is_villager)
            })
            .map(|npc| npc.game_id)
            .collect();
        for &id in &ids {
            if action == GmNpcAction::Kill {
                self.kill_npc(online, id, None, now);
                continue;
            }
            let Some(npc) = self.npcs.get_mut(&id) else {
                continue;
            };
            match action {
                GmNpcAction::Enrage => {
                    npc.start_anger(now);
                }
                GmNpcAction::Calm => npc.end_anger(),
                GmNpcAction::ClearAggro => {
                    if npc.aggro_target.is_some() {
                        npc.leave_combat(online);
                    }
                }
                GmNpcAction::Pause => npc.turn_ai(online, false),
                GmNpcAction::Resume => npc.turn_ai(online, true),
                GmNpcAction::Kill => {}
            }
        }
        ids.len()
    }

    /// Deals `damage` to every attackable NPC of `space` within `range` (`damage`); returns
    /// how many it hit. Whoever dies of it counts as a kill of `attacker`.
    pub fn gm_damage(
        &mut self,
        online: &Online,
        space: WorldSpace,
        origin: [f32; 3],
        range: f32,
        ((attacker, party), damage): ((i32, Option<u64>), i64),
    ) -> usize {
        self.void_attempt(space);
        let now = Instant::now();
        let ids: Vec<u64> = self
            .npcs
            .within(space)
            .filter(|npc| {
                npc.alive && npc.can_be_attacked() && dist_sq_2d(npc.xyz, origin) <= range * range
            })
            .map(|npc| npc.game_id)
            .collect();
        let source = super::aggro::AggroSource {
            char_id: attacker,
            party,
            xyz: origin,
            skill_categories: &[],
            scale: 1.0,
            effect: None,
        };
        let catalog = self.catalog.clone();
        let mut struck = 0;
        for id in ids {
            // The death of one may take others along.
            let Some(npc) = self.npcs.get_mut(&id).filter(|npc| npc.alive) else {
                continue;
            };
            let dies = catalog.as_deref().map_or(damage >= npc.hp, |catalog| {
                let immunity = npc.immunity(now, catalog);
                !immunity.ignores_attacks()
                    && !immunity.blocks_hit_damage()
                    && npc.damage_taken(damage, &[], now, catalog) >= npc.hp
            });
            if dies {
                npc.tally.strike(attacker, party, npc.hp);
                self.finish_npc(online, id, [Some(attacker), None], now);
                struck += 1;
                continue;
            }
            let Some(result) = self.apply_attack_damage(space, id, &source, damage) else {
                continue;
            };
            struck += 1;
            let change = S_CREATURE_CHANGE_HP {
                CurHp: result.hp,
                MaxHp: result.max_hp,
                Diff: -result.applied_damage,
                Target: id,
                Source: super::game_id(attacker),
                ..Default::default()
            };
            if let (Some(npc), Ok(frame)) = (self.npcs.get(&id), change.encode()) {
                npc.tell(online, attacker, &frame);
            }
        }
        struck
    }

    /// Removes every NPC of `space` (`despawnallnpc`); `spawnallnpc` places the zone's spawns
    /// again. Returns how many NPCs were removed.
    pub fn gm_despawn_all(&mut self, online: &Online, space: WorldSpace) -> usize {
        self.void_attempt(space);
        let ids: Vec<u64> = self.npcs.within(space).map(|npc| npc.game_id).collect();
        for id in &ids {
            if let Some(npc) = self.npcs.remove(id)
                && let Ok(frame) = (S_DESPAWN_NPC {
                    GameId: *id,
                    X: npc.xyz[0],
                    Y: npc.xyz[1],
                    Z: npc.xyz[2],
                    Type: 1,
                    ..Default::default()
                })
                .encode()
            {
                npc.broadcast(online, &frame);
            }
        }
        self.initialized_spaces.remove(&space);
        // The next `spawnallnpc` starts its events over as well.
        self.events.forget_spaces(|gone| gone == space);
        ids.len()
    }

    /// Places the zone's spawns in `space` again (`spawnallnpc`).
    pub fn gm_spawn_all(&mut self, online: &Online, catalog: &RuntimeCatalog, space: WorldSpace) {
        self.void_attempt(space);
        self.ensure_space(space, catalog);
        super::events::notify_space(online, space, || WorkEvent::RefreshNpcs);
    }

    /// Sets a dungeon event flag of `space` (`dungeon_flag`); a non-zero value starts the
    /// flag's groups.
    pub fn gm_flag(&mut self, space: WorldSpace, name: &str, value: i32) {
        self.void_attempt(space);
        self.set_event_flag(space, name, value);
    }

    /// Removes every drop of `space` within `range` of `origin` (`lootitem`), whoever owns it.
    pub fn gm_take_drops(
        &mut self,
        space: WorldSpace,
        origin: [f32; 3],
        range: f32,
    ) -> Vec<super::LootDrop> {
        let ids: Vec<u64> = self
            .drops
            .values()
            .filter(|drop| drop.space == space && dist_sq_2d(drop.xyz, origin) <= range * range)
            .map(|drop| drop.game_id)
            .collect();
        ids.iter().filter_map(|id| self.drops.remove(id)).collect()
    }

    /// Where a living NPC of `key` stands (`jumpto`): its zone and position.
    pub fn locate(&self, key: QuestNpc) -> Option<(i32, [f32; 3])> {
        self.npcs
            .values()
            .find(|npc| npc.alive && npc.template.key == key)
            .map(|npc| (npc.space.zone_id(), npc.xyz))
    }

    /// Removes the NPC of `space` nearest to `origin` without loot; returns its template.
    pub fn gm_vaporize(
        &mut self,
        online: &Online,
        space: WorldSpace,
        origin: [f32; 3],
    ) -> Option<QuestNpc> {
        self.void_attempt(space);
        let id = self
            .npcs
            .within(space)
            .filter(|npc| npc.alive)
            .min_by(|a, b| dist_sq_2d(a.xyz, origin).total_cmp(&dist_sq_2d(b.xyz, origin)))
            .map(|npc| npc.game_id)?;
        let npc = self.npcs.remove(&id)?;
        if let Ok(frame) = (S_DESPAWN_NPC {
            GameId: id,
            X: npc.xyz[0],
            Y: npc.xyz[1],
            Z: npc.xyz[2],
            Type: 1,
            ..Default::default()
        })
        .encode()
        {
            npc.broadcast(online, &frame);
        }
        Some(npc.template.key)
    }

    /// Spawns (`spawn`) or removes the NPCs of an event territory, for a GM.
    pub fn gm_territory(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory: u32,
        spawn: bool,
    ) -> bool {
        self.void_attempt(space);
        if catalog
            .combat
            .dungeon_events()
            .territory(territory)
            .is_none()
        {
            return false;
        }
        if spawn {
            self.spawn_territory(online, catalog, space, territory);
        } else {
            self.despawn_territory(online, catalog, space, territory);
        }
        true
    }
}
