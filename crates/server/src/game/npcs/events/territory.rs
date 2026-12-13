// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

impl SpawnedNpc {
    pub(super) fn matches(&self, space: WorldSpace, npc: EventNpc) -> bool {
        self.space == space && self.alive && self.template.key == npc.key()
    }
}

impl NpcRegistry {
    pub(super) fn spawn_territory(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory_id: u32,
    ) {
        let Some(territory) = catalog.combat.dungeon_events().territory(territory_id) else {
            return;
        };
        if self
            .npcs
            .values()
            .any(|npc| npc.space == space && npc.alive && npc.event_territory == Some(territory_id))
        {
            return;
        }
        for row in &territory.npcs {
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
            }
        }
        notify_space(online, space, || WorkEvent::RefreshNpcs);
    }

    pub(super) fn despawn_territory(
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
        for id in removed {
            let Some(npc) = self.npcs.remove(&id) else {
                continue;
            };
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
                for player in online.players.values_mut() {
                    if space.contains_player(player.id, player.zone)
                        && player.visible_npcs.remove(&id)
                    {
                        let _ = player.mailbox.try_send(frame.clone());
                    }
                }
            }
        }
    }
}
