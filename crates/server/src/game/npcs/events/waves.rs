// SPDX-License-Identifier: AGPL-3.0-only
//! The NPCs of event territories as groups: where they stand, when they come back, and what
//! happens once the last one is dead.
//!
//! A territory holds single NPCs and parties. A spawn step fills every place of all of them;
//! nothing is drawn. NPCs that come back do so one by one, or, in a party that spawns together,
//! all at once after the last member died. A territory counts as cleared when its last living
//! NPC dies, whether some are due to come back or not. Removing NPCs clears nothing.

use tera_datacenter::{EventTerritory, EventTerritoryNpc, FLOOR_DRIFT};

use super::*;
use crate::game::terrain;

/// Tries for a random place on open ground, and how many of them look for one with room.
const PLACE_TRIES: usize = 100;
const ROOMY_TRIES: usize = 12;

/// A party of an event territory: parties are numbered within their hunting zone. Whom the fight of
/// one that is back brings is another party than that of the dungeon.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::game::npcs) struct PartyKey {
    pub(super) layer: Layer,
    hunting_zone: u16,
    party: u32,
}

/// An NPC that comes back to its place.
pub(super) struct Respawn {
    at: Instant,
    pub(super) layer: Layer,
    territory: u32,
    place: EventTerritoryNpc,
    /// Only if its party is at peace by then.
    at_peace: bool,
}

impl PartyKey {
    /// The party of the NPC that stands at `place`.
    pub(super) fn of(layer: Layer, place: &EventTerritoryNpc) -> Option<Self> {
        Some(Self {
            layer,
            hunting_zone: place.npc.hunting_zone_id,
            party: place.party?,
        })
    }

    #[cfg(test)]
    pub fn new(space: WorldSpace, hunting_zone: u16, party: u32) -> Self {
        Self {
            layer: space.into(),
            hunting_zone,
            party,
        }
    }
}

impl EventRuntime {
    /// Lets the NPC of `place` come back at a time.
    pub(in crate::game::npcs) fn bring_back(
        &mut self,
        at: Instant,
        layer: Layer,
        territory: u32,
        place: EventTerritoryNpc,
    ) {
        self.respawns.push(Respawn {
            at,
            layer,
            territory,
            place,
            at_peace: false,
        });
    }
}

impl SpawnedNpc {
    fn body_radius(&self) -> f32 {
        body_radius(&self.template)
    }
}

fn body_radius(template: &tera_datacenter::NpcTemplate) -> f32 {
    let bodies = template.hit_cylinders.iter();
    bodies.map(|body| body.radius).fold(0.0, f32::max)
}

/// Every place of `party` in a territory, as often as it counts.
fn party_places(
    catalog: &RuntimeCatalog,
    territory: u32,
    party: Option<PartyKey>,
) -> Vec<EventTerritoryNpc> {
    let territory = catalog.combat.dungeon_events().territory(territory);
    territory
        .zip(party)
        .into_iter()
        .flat_map(|(territory, party)| {
            let own = catalog.combat.hunting_zones(party.layer.space.zone_id());
            let members = territory.npcs_of(own);
            members.filter(move |member| PartyKey::of(party.layer, member) == Some(party))
        })
        .flat_map(|member| std::iter::repeat_n(*member, usize::from(member.count)))
        .collect()
}

impl NpcRegistry {
    /// Starts the events of a space that just came to be: the territories that stand from the
    /// start are filled, then the `initialize` groups run.
    pub(in crate::game::npcs) fn open_events(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
    ) {
        let events = catalog.combat.dungeon_events();
        for &territory in events.placed_territories(space.zone_id()) {
            self.fill_territory(catalog, space, territory);
        }
        self.queue_matching(space, |trigger| *trigger == DungeonEventTrigger::Initialize);
    }

    /// After the death of an NPC of `territory`: if it was the last one, starts the groups that
    /// wait for it. A group that waits for several territories starts when the last of them is
    /// cleared.
    pub(in crate::game::npcs) fn check_eliminate_trigger(
        &mut self,
        space: WorldSpace,
        territory: u32,
    ) {
        let layer = self.events.layer(space);
        if self.is_held(layer, territory) {
            return;
        }
        self.events.cleared.insert((layer, territory));
        let cleared = std::mem::take(&mut self.events.cleared);
        let done = |id: &u32| cleared.contains(&(layer, *id));
        self.queue_matching(space, |trigger| match trigger {
            DungeonEventTrigger::Eliminate(id) | DungeonEventTrigger::EliminateRepeatedly(id) => {
                *id == territory
            }
            DungeonEventTrigger::EliminateAll(ids) => {
                ids.contains(&territory) && ids.iter().all(done)
            }
            _ => false,
        });
        self.events.cleared = cleared;
    }

    /// Whether a living NPC of `territory` is there, of the same `layer`. Its summons count, except those that
    /// leave with a dead summoner (an emulator choice, as nothing would clear it after them).
    pub(in crate::game::npcs) fn is_held(&self, layer: Layer, territory: u32) -> bool {
        let leaving = |npc: &SpawnedNpc| {
            npc.summoner.is_some_and(|summoner| {
                let owner = self.npcs.get(&summoner.id);
                summoner.leaves_with_owner && !owner.is_some_and(|owner| owner.alive)
            })
        };
        let mut there = self.npcs.within(layer.space);
        there.any(|npc| {
            npc.alive
                && npc.layer() == layer
                && npc.event_territory == Some(territory)
                && !leaving(npc)
        })
    }

    /// Those of `territories` that have living NPCs, with their removals so far. A step that
    /// waits for a territory nothing could be placed in goes on at once (an emulator choice, so
    /// that no dungeon stops there).
    pub(super) fn still_held(&self, space: WorldSpace, territories: &[u32]) -> Vec<(u32, u32)> {
        let held = territories.iter().copied();
        let layer = self.events.layer(space);
        held.filter(|&id| self.is_held(layer, id))
            .map(|id| (id, self.removals(space, id)))
            .collect()
    }

    fn removals(&self, space: WorldSpace, territory: u32) -> u32 {
        let removals = &self.events.removals;
        let layer = self.events.layer(space);
        removals.get(&(layer, territory)).copied().unwrap_or(0)
    }

    /// Ends the events that wait for a wave another event took away: nobody can clear it any
    /// more, and as long as they run they could not start again (an emulator choice).
    pub(super) fn end_called_off_events(&mut self) {
        let mut running = std::mem::take(&mut self.events.running);
        running.retain(|run| {
            if self.is_fought_off(run) {
                return false;
            }
            self.events.enter(run.layer);
            let mut waits = run.waits_for.iter();
            waits.all(|&(id, removals)| self.removals(run.layer.space, id) == removals)
        });
        self.events.leave();
        self.events.running = running;
    }

    /// Ends what the wounds of an NPC of the kind `key` set off, or were about to, where that is
    /// over with its death.
    pub(in crate::game::npcs) fn end_with_npc(&mut self, space: WorldSpace, key: QuestNpc) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let ends = |index: usize| {
            let event = catalog.combat.dungeon_events().get(index);
            event.is_some_and(|event| {
                event.ends_on_death
                    && matches!(event.trigger, DungeonEventTrigger::NpcHp(hp) if hp.npc.key() == key)
            })
        };
        let layer = self.events.layer(space);
        let running = &mut self.events.running;
        running.retain(|run| run.layer != layer || !ends(run.event));
        let pending = &mut self.events.pending;
        pending.retain(|&(at, index)| at != layer || !ends(index));
    }

    /// Whether the event of `run` is over because the NPC whose reset began it fights again.
    fn is_fought_off(&self, run: &RunningEvent) -> bool {
        let catalog = self.catalog.as_ref();
        let event = catalog.and_then(|it| it.combat.dungeon_events().get(run.event));
        let Some(DungeonEventTrigger::NpcReset(npc)) = event
            .filter(|event| event.ends_in_combat)
            .map(|event| &event.trigger)
        else {
            return false;
        };
        let mut there = self.npcs.within(run.layer.space);
        there.any(|one| {
            one.template.key == npc.key()
                && one.layer() == run.layer
                && one.alive
                && one.in_fight
                && !one.returning
        })
    }

    /// Notes when an NPC that just died comes back. Members of a party that spawns together
    /// come back together, once the last of them is dead.
    pub(super) fn queue_event_respawn(&mut self, npc_id: u64) {
        let Some(npc) = self.npcs.get(&npc_id) else {
            return;
        };
        let (Some(territory), Some(place)) = (npc.event_territory, npc.event_place) else {
            return;
        };
        let space = npc.space;
        let Some(at) = npc.respawn_at else {
            return;
        };
        let mut back = vec![place];
        if place.respawn.is_some_and(|respawn| respawn.party) {
            let party = npc.event_party;
            // Companions have no place to come back to, so nobody waits for them.
            let survivor = |other: &SpawnedNpc| other.is_authored() && other.event_party == party;
            if party.is_none() || self.npcs.within(space).any(survivor) {
                return;
            }
            let Some(catalog) = &self.catalog else {
                return;
            };
            back = party_places(catalog, territory, party);
        }
        let layer = npc.layer();
        for place in back {
            self.events.respawns.push(Respawn {
                at,
                layer,
                territory,
                place,
                at_peace: false,
            });
        }
    }

    /// A party that spawns together went home with members missing: they are back after the
    /// party's respawn time, unless it fights again by then.
    pub(in crate::game::npcs) fn revive_party(&mut self, party: PartyKey, now: Instant) {
        let member = self
            .npcs
            .within(party.layer.space)
            .find(|npc| npc.alive && npc.event_party == Some(party) && npc.event_place.is_some());
        let (Some(territory), Some(catalog)) = (
            member.and_then(|npc| npc.event_territory),
            self.catalog.clone(),
        ) else {
            return;
        };
        for place in party_places(&catalog, territory, Some(party)) {
            if let Some(respawn) = place.respawn.filter(|respawn| respawn.party) {
                self.events.respawns.push(Respawn {
                    at: now + Duration::from_millis(u64::from(respawn.after_ms)),
                    layer: party.layer,
                    territory,
                    place,
                    at_peace: true,
                });
            }
        }
    }

    /// Brings back the NPCs of event territories whose time has come.
    pub(super) fn respawn_event_npcs(&mut self, online: &Online, now: Instant) {
        if self.events.respawns.is_empty() {
            return;
        }
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.events.respawns)
            .into_iter()
            .partition(|respawn| respawn.at <= now);
        self.events.respawns = waiting;
        let mut changed = HashSet::new();
        for respawn in due {
            let space = respawn.layer.space;
            let of_dungeon = respawn.layer.encore.is_none();
            if of_dungeon && self.is_spent(space, respawn.place.npc.key()) {
                continue;
            }
            let events = catalog.combat.dungeon_events();
            let Some(territory) = events.territory(respawn.territory) else {
                continue;
            };
            let there = self.npcs.within(space).filter(|npc| {
                npc.alive
                    && npc.layer() == respawn.layer
                    && npc.event_territory == Some(respawn.territory)
                    && npc.event_place == Some(respawn.place)
            });
            if respawn.at_peace {
                let party = PartyKey::of(respawn.layer, &respawn.place);
                let members = self.npcs.within(space);
                let mut members =
                    members.filter(|npc| npc.is_authored() && npc.event_party == party);
                // It fights again, or its last member has died since: then the whole party comes
                // back after its own time.
                let peaceful = members.clone().next().is_some()
                    && members.all(|npc| npc.state != NpcStatus::Combat);
                if !peaceful {
                    continue;
                }
            }
            let twins = territory.npcs.iter().filter(|row| **row == respawn.place);
            if there.count() < twins.map(|row| usize::from(row.count)).sum() {
                self.events.enter(respawn.layer);
                self.place_npc(space, &catalog, territory, &respawn.place);
                self.events.leave();
                changed.insert(space);
            }
        }
        for space in changed {
            notify_space(online, space, || WorkEvent::RefreshNpcs);
        }
    }

    /// Whether an NPC of an event territory is due to come back by itself.
    pub(super) fn awaits(&self, space: WorldSpace, npc: tera_datacenter::QuestNpc) -> bool {
        let mut all = self.events.respawns.iter();
        all.any(|it| it.layer.space == space && it.place.npc.key() == npc)
    }

    /// Drops the NPCs of a territory that wait to come back.
    pub(super) fn cancel_respawns(&mut self, space: WorldSpace, territory: u32) {
        let layer = self.events.layer(space);
        let respawns = &mut self.events.respawns;
        respawns.retain(|respawn| (respawn.layer, respawn.territory) != (layer, territory));
    }

    /// Puts one NPC on `place`; returns its game ID.
    pub(super) fn place_npc(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
        territory: &EventTerritory,
        place: &EventTerritoryNpc,
    ) -> Option<u64> {
        let (xyz, heading) = if place.random && territory.in_air {
            self.place_in_the_air(space, territory)
        } else if place.random {
            self.random_place(space, catalog, territory, place)
        } else if place.formation {
            let shift = self.formation_shift(space, catalog, territory, place);
            let [x, y, z] = std::array::from_fn(|i| place.xyz()[i] + shift[i]);
            let ground = terrain::ground_below(space.zone_id(), [x, y, z + FORMATION_CLIMB]);
            ([x, y, ground.unwrap_or(z)], place.heading)
        } else {
            (place.xyz(), place.heading)
        };
        let spawn = NpcSpawn {
            zone_id: space.zone_id(),
            npc: place.npc.key(),
            xyz,
            heading,
            passive: false,
            patrol_points: territory.route(place).to_vec(),
        };
        let npc = self.insert_spawn(space, catalog, &spawn, None)?;
        npc.one_way = true;
        npc.event_territory = Some(territory.id);
        npc.event_place = Some(*place);
        npc.event_party = PartyKey::of(npc.layer(), place);
        let id = npc.game_id;
        if place.interaction != 0 || place.flight != 0 {
            self.lift(catalog, id, (place, xyz), (Instant::now(), None));
        }
        // It is there again, so nobody has to bring it back.
        if self.events.encore.is_none()
            && let Some(fallen) = self.events.fallen.get_mut(&space)
        {
            let its = |one: &clears::Fallen| (one.territory, one.place) == (territory.id, *place);
            if let Some(at) = fallen.iter().position(its) {
                fallen.swap_remove(at);
            }
        }
        Some(id)
    }

    /// A place anywhere between the bounds of a territory, with room around it.
    fn place_in_the_air(
        &mut self,
        space: WorldSpace,
        territory: &EventTerritory,
    ) -> ([f32; 3], i16) {
        let there = self.npcs.within(space);
        let there = there.filter(|npc| npc.alive && npc.event_territory == Some(territory.id));
        let others: Vec<[f32; 3]> = there.map(|npc| npc.spawn_xyz).collect();
        let corners = territory.fence.iter();
        let (low, high) = corners.fold(([f32::MAX; 2], [f32::MIN; 2]), |(low, high), corner| {
            let least = std::array::from_fn(|axis| low[axis].min(corner[axis]));
            (
                least,
                std::array::from_fn(|axis| high[axis].max(corner[axis])),
            )
        });
        let low = [low[0], low[1], territory.min_z];
        let high = [high[0], high[1], territory.max_z];
        let (mut best, mut room) = (low, -1.0);
        let mut found = 0;
        for _ in 0..PLACE_TRIES {
            let xyz =
                std::array::from_fn(|axis| low[axis] + self.unit_roll() * (high[axis] - low[axis]));
            if !territory.contains(xyz) || is_underground(space.zone_id(), xyz, territory.max_z) {
                continue;
            }
            let away = |other: &[f32; 3]| {
                let axes = (0..3).map(|axis| (xyz[axis] - other[axis]).powi(2));
                axes.sum::<f32>().sqrt()
            };
            // The roomiest of a few, where none has all the room it should.
            let nearest = others.iter().map(away).fold(territory.spacing, f32::min);
            if nearest > room {
                (best, room) = (xyz, nearest);
            }
            found += 1;
            if room >= territory.spacing || found >= ROOMY_TRIES {
                break;
            }
        }
        (best, (self.unit_roll() * 65_536.0) as i32 as u16 as i16)
    }

    /// Where a party placed in formation stands, measured from its own places: the same for
    /// every member while one of them lives.
    fn formation_shift(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
        territory: &EventTerritory,
        place: &EventTerritoryNpc,
    ) -> [f32; 3] {
        let Some(party) = PartyKey::of(self.events.layer(space), place) else {
            return [0.0; 3];
        };
        let together = self
            .npcs
            .within(space)
            .any(|npc| npc.is_authored() && npc.event_party == Some(party));
        if together && let Some(&shift) = self.events.formations.get(&party) {
            return shift;
        }
        let to = self.random_point(space.zone_id(), catalog, territory, place);
        let shift = std::array::from_fn(|i| to[i] - place.xyz()[i]);
        self.events.formations.insert(party, shift);
        shift
    }

    /// A place for an NPC that stands anywhere in its territory: one of the territory's spots
    /// nobody took, or a point with room around it.
    fn random_place(
        &mut self,
        space: WorldSpace,
        catalog: &RuntimeCatalog,
        territory: &EventTerritory,
        place: &EventTerritoryNpc,
    ) -> ([f32; 3], i16) {
        let template = catalog.combat.npc(place.npc.key());
        let radius = template.map_or(0.0, body_radius);
        let others: Vec<([f32; 3], f32)> = self
            .npcs
            .within(space)
            .filter(|npc| npc.alive && npc.event_territory == Some(territory.id))
            .map(|npc| (npc.xyz, npc.body_radius()))
            .collect();
        let heading = (self.unit_roll() * 65_536.0) as i32 as u16 as i16;
        let free: Vec<[f32; 3]> = territory
            .spots
            .iter()
            .copied()
            .filter(|&spot| others.iter().all(|&(xyz, _)| dist_sq_2d(xyz, spot) > 1.0))
            .collect();
        if !free.is_empty() {
            let pick = (self.unit_roll() * free.len() as f32) as usize;
            return (free[pick.min(free.len() - 1)], heading);
        }
        let mut xyz = place.xyz();
        for _ in 0..ROOMY_TRIES {
            xyz = self.random_point(space.zone_id(), catalog, territory, place);
            let roomy = others.iter().all(|&(other, body)| {
                dist_sq_2d(xyz, other) >= territory.spacing.max(radius + body).powi(2)
            });
            if roomy {
                break;
            }
        }
        (xyz, heading)
    }

    /// A random point inside the fence on ground that can be walked to from the NPC's own
    /// place, so never inside a wall. Some have no place of their own; those start from
    /// [`starting_point`]. If no point is found, that start is taken. Without terrain and
    /// collision data every point of the fence counts as reachable, at the height of the start.
    fn random_point(
        &mut self,
        zone: i32,
        catalog: &RuntimeCatalog,
        territory: &EventTerritory,
        place: &EventTerritoryNpc,
    ) -> [f32; 3] {
        if territory.fence.len() < 3 {
            return place.xyz();
        }
        let bounds = |axis: usize| {
            let values = territory.fence.iter().map(move |point| point[axis]);
            values.fold((f32::MAX, f32::MIN), |(low, high), v| {
                (low.min(v), high.max(v))
            })
        };
        let ((left, right), (low, high)) = (bounds(0), bounds(1));
        let start = if territory.contains(place.xyz()) {
            terrain::settle(zone, place.xyz())
        } else {
            // The same for every copy of the dungeon.
            let known = self.events.starts.entry((zone, territory.id));
            *known
                .or_insert_with(|| terrain::settle(zone, starting_point(zone, catalog, territory)))
        };
        for _ in 0..PLACE_TRIES {
            let x = left + self.unit_roll() * (right - left);
            let y = low + self.unit_roll() * (high - low);
            let end = terrain::walk_reachable(zone, start, [x, y, start[2]], true).end;
            let level = end[2].clamp(territory.min_z, territory.max_z);
            let inside = (end[2] - level).abs() <= FLOOR_DRIFT
                && territory.contains([end[0], end[1], level]);
            if inside && dist_sq_2d(end, [x, y, 0.0]) <= 1.0 {
                return end;
            }
        }
        start
    }
}

/// Where a random placement in `territory` starts if its NPC has no place there: on the authored
/// place nearest to the middle of the fence, of any NPC of the dungeon, as that has ground. If
/// none lies inside, on the ground in the middle; without terrain data at the height of the
/// nearest place outside that is within the bounds, else halfway between them.
fn starting_point(zone: i32, catalog: &RuntimeCatalog, territory: &EventTerritory) -> [f32; 3] {
    let corners = territory.fence.len() as f32;
    let [x, y] = std::array::from_fn(|axis| {
        let values = territory.fence.iter().map(|point| point[axis]);
        values.sum::<f32>() / corners
    });
    let own = catalog.combat.hunting_zones(zone);
    let mut hunting_zones: Vec<u16> = territory
        .npcs_of(own)
        .map(|row| row.npc.hunting_zone_id)
        .collect();
    hunting_zones.extend(own);
    let placed = catalog.combat.spawns(zone).iter().map(|spawn| spawn.xyz);
    let known: Vec<[f32; 3]> = catalog
        .combat
        .dungeon_events()
        .authored_places(&hunting_zones)
        .chain(placed)
        .filter(|xyz| (territory.min_z - FLOOR_DRIFT..=territory.max_z).contains(&xyz[2]))
        .collect();
    let distance = |xyz: &&[f32; 3]| dist_sq_2d(**xyz, [x, y, 0.0]);
    let nearest = |places: &mut dyn Iterator<Item = &[f32; 3]>| {
        places
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .copied()
    };
    if let Some(inside) = nearest(&mut known.iter().filter(|xyz| {
        let level = xyz[2].max(territory.min_z);
        territory.contains([xyz[0], xyz[1], level])
    })) {
        return inside;
    }
    let ground = terrain::ground_below(zone, [x, y, territory.max_z]);
    let level = ground
        .filter(|z| *z >= territory.min_z)
        .or_else(|| nearest(&mut known.iter()).map(|xyz| xyz[2]))
        .unwrap_or((territory.min_z + territory.max_z) / 2.0);
    [x, y, level]
}

/// Whether the ground is above `xyz`, seen from the height `top`.
fn is_underground(zone: i32, [x, y, z]: [f32; 3], top: f32) -> bool {
    terrain::ground_below(zone, [x, y, top]).is_some_and(|ground| ground > z)
}

/// How far above its shifted height a member of a formation looks for ground.
const FORMATION_CLIMB: f32 = 100.0;

#[cfg(test)]
pub(super) mod tests;
