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
        self.fill_territory(catalog, space, territory_id);
        notify_space(online, space, || WorkEvent::RefreshNpcs);
    }

    /// Fills the places of a territory. Each spawn step only tops each place up to its count:
    /// one whose NPCs are alive spawns nothing (#43). The world's initial placement and the
    /// event step share one territory: the catalog's static copy of a place is the territory's
    /// NPC, so it is taken over instead of doubled, and a dead static copy is dropped so its
    /// respawn cannot exceed the count later.
    pub(super) fn fill_territory(
        &mut self,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory_id: u32,
    ) {
        let Some(territory) = catalog.combat.dungeon_events().territory(territory_id) else {
            return;
        };
        self.cancel_respawns(space, territory_id);
        let mut claimed = HashSet::new();
        let own = catalog.combat.hunting_zones(space.zone_id());
        let rows: Vec<_> = territory.npcs_of(own).collect();
        // A territory that draws holds one NPC, until that one is gone.
        let draws = rows.iter().any(|row| row.chance.is_some());
        let taken = draws
            && self.npcs.values().any(|npc| {
                npc.alive && npc.space == space && npc.event_territory == Some(territory_id)
            });
        let drawn = (draws && !taken)
            .then(|| tera_datacenter::EventTerritory::draw(&rows, self.unit_roll()))
            .flatten();
        for (index, row) in rows.into_iter().enumerate() {
            if draws && drawn != Some(index) {
                continue;
            }
            let copies: Vec<(u64, bool)> = self
                .npcs
                .within(space)
                .filter(|npc| {
                    !claimed.contains(&npc.game_id)
                        && match npc.event_place {
                            Some(place) => {
                                npc.event_territory == Some(territory_id) && place == *row
                            }
                            None => {
                                npc.event_territory
                                    .is_none_or(|territory| territory == territory_id)
                                    && npc.work_origin.is_none()
                                    && npc.encounter.is_none()
                                    && npc.summoner.is_none()
                                    && npc.player_owner.is_none()
                                    && territory.stands_at(
                                        row,
                                        npc.template.key,
                                        npc.spawn_xyz,
                                        TERRITORY_MATCH_DISTANCE,
                                    )
                            }
                        }
                })
                // One that still casts its last skill goes by itself; another takes its place.
                .filter(|npc| npc.last_act.is_none())
                .map(|npc| (npc.game_id, npc.alive))
                .collect();
            let mut missing = usize::from(row.count);
            for (id, alive) in copies {
                if !alive {
                    self.npcs.remove(&id);
                } else if missing > 0
                    && let Some(npc) = self.npcs.get_mut(&id)
                {
                    npc.event_territory = Some(territory_id);
                    npc.event_place = Some(*row);
                    npc.event_party = PartyKey::of(space, row);
                    claimed.insert(id);
                    missing -= 1;
                }
            }
            if self.is_spent(space, row.npc.key()) {
                continue;
            }
            for _ in 0..missing {
                claimed.extend(self.place_npc(space, catalog, territory, row));
            }
        }
        if !claimed.is_empty() {
            self.events.cleared.remove(&(space, territory_id));
        }
    }

    pub(in crate::game::npcs) fn despawn_territory(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        territory_id: u32,
    ) {
        let territory = catalog.combat.dungeon_events().territory(territory_id);
        self.cancel_respawns(space, territory_id);
        let removed: Vec<u64> = self
            .npcs
            .within(space)
            .filter(|npc| {
                npc.event_territory == Some(territory_id)
                    || npc.event_territory.is_none()
                        && npc.summoner.is_none()
                        && npc.player_owner.is_none()
                        && territory.is_some_and(|territory| {
                            territory.npcs.iter().any(|row| {
                                territory.stands_at(
                                    row,
                                    npc.template.key,
                                    npc.spawn_xyz,
                                    TERRITORY_MATCH_DISTANCE,
                                )
                            })
                        })
            })
            .map(|npc| npc.game_id)
            .collect();
        let mut left = Vec::new();
        // If only summons are left, the wave itself is dead.
        let called_off = removed.iter().any(|id| {
            let npc = &self.npcs[id];
            npc.alive && !npc.is_companion()
        });
        if called_off {
            let removals = &mut self.events.removals;
            *removals.entry((space, territory_id)).or_default() += 1;
        }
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
                    if space.contains_player(player) && player.visible_npcs.remove(&id) {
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
        let is_helper = |npc: &SpawnedNpc| npc.alive && npc.template.key == helper;
        if self.npcs.within(space).any(is_helper) {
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
