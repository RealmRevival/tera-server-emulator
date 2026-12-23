// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

impl SpawnedNpc {
    pub(super) fn matches(&self, space: WorldSpace, npc: EventNpc) -> bool {
        self.space == space && self.alive && self.template.key == npc.key()
    }
}

impl NpcRegistry {
    pub(in crate::game::npcs) fn spawn_territory(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory_id: u32,
    ) {
        let Some(territory) = catalog.combat.dungeon_events().territory(territory_id) else {
            return;
        };
        // Each spawn step only tops each spawn template of the territory
        // up to its count, a row whose NPC is already alive spawns nothing (#43). The world's
        // initial placement and the event step share one territory there: the catalog's static
        // copy of a row is the territory's NPC, so it is taken over instead of doubled, and a
        // dead static copy is dropped so its respawn cannot exceed the count later.
        let limit = TERRITORY_MATCH_DISTANCE * TERRITORY_MATCH_DISTANCE;
        let mut claimed = HashSet::new();
        let own = catalog.combat.hunting_zones(space.zone_id());
        for row in territory.npcs_of(own) {
            let copies: Vec<(u64, bool)> = self
                .npcs
                .values()
                .filter(|npc| {
                    npc.space == space
                        && !claimed.contains(&npc.game_id)
                        && (npc.event_territory == Some(territory_id)
                            || npc.event_territory.is_none()
                                && npc.work_origin.is_none()
                                && npc.encounter.is_none())
                        && npc.template.key == row.npc.key()
                        && dist_sq_2d([row.x, row.y, row.z], npc.spawn_xyz) <= limit
                })
                .map(|npc| (npc.game_id, npc.alive))
                .collect();
            if let Some(&(id, _)) = copies.iter().find(|(_, alive)| *alive) {
                claimed.insert(id);
                if let Some(npc) = self.npcs.get_mut(&id) {
                    npc.event_territory = Some(territory_id);
                }
                continue;
            }
            for (id, _) in copies {
                self.npcs.remove(&id);
            }
            let spawn = NpcSpawn {
                zone_id: space.zone_id(),
                npc: row.npc.key(),
                xyz: [row.x, row.y, row.z],
                heading: row.heading,
                passive: false,
                patrol_points: Vec::new(),
            };
            if let Some(npc) = self.insert_spawn(space, catalog, &spawn, None) {
                npc.event_territory = Some(territory_id);
                claimed.insert(npc.game_id);
            }
        }
        notify_space(online, space, || WorkEvent::RefreshNpcs);
    }

    pub(in crate::game::npcs) fn despawn_territory(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory_id: u32,
    ) {
        let rows = catalog
            .combat
            .dungeon_events()
            .territory(territory_id)
            .map_or(&[][..], |territory| territory.npcs.as_slice());
        let limit = TERRITORY_MATCH_DISTANCE * TERRITORY_MATCH_DISTANCE;
        let removed: Vec<u64> = self
            .npcs
            .values()
            .filter(|npc| {
                npc.space == space
                    && (npc.event_territory == Some(territory_id)
                        || npc.event_territory.is_none()
                            && rows.iter().any(|row| {
                                row.npc.key() == npc.template.key
                                    && dist_sq_2d([row.x, row.y, row.z], npc.spawn_xyz) <= limit
                            }))
            })
            .map(|npc| npc.game_id)
            .collect();
        let mut left = Vec::new();
        for id in removed {
            let Some(npc) = self.npcs.remove(&id) else {
                continue;
            };
            if npc.alive && !left.contains(&npc.template.key) {
                left.push(npc.template.key);
            }
            if let Ok(frame) = (S_DESPAWN_NPC {
                GameId: id,
                X: npc.xyz[0],
                Y: npc.xyz[1],
                Z: npc.xyz[2],
                Type: 2,
                DespawnScript: npc.template.despawn_script_id,
            })
            .encode()
            {
                for player in online.players.values_mut() {
                    if space.contains_player(player.id, player.zone)
                        && player.visible_npcs.remove(&id)
                    {
                        let _ = player.mailbox.try_send(frame.clone());
                    }
                }
            }
        }
        for key in left {
            self.release_from(online, catalog, space, key, Instant::now());
        }
    }

    /// Lets those an event would free at the death of `helper` go when the last one has left
    /// without dying: its fight was reset, or an event took it away. Otherwise nothing could end
    /// their immunity any more. An emulator choice.
    pub(in crate::game::npcs) fn release_from(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        helper: tera_datacenter::QuestNpc,
        now: Instant,
    ) {
        let is_helper =
            |npc: &SpawnedNpc| npc.space == space && npc.alive && npc.template.key == helper;
        if self.npcs.values().any(is_helper) {
            return;
        }
        for (_, event) in catalog.combat.dungeon_events().in_zone(space.zone_id()) {
            let DungeonEventTrigger::NpcHp(trigger) = event.trigger else {
                continue;
            };
            if trigger.npc.key() != helper || trigger.percent > 0.0 {
                continue;
            }
            for task in &event.tasks {
                if let DungeonEventAction::Abnormality(it) = &task.action
                    && it.remove
                    && it.npc.is_some()
                {
                    self.event_abnormality(online, catalog, space, it, now);
                }
            }
        }
    }
}
