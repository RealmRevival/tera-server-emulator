// SPDX-License-Identifier: AGPL-3.0-only

//! What hangs or flies in the air of a mission, for players to pass through or to shoot at from
//! their mounts: eggs, ghosts and whales. Such an NPC neither notices nor fights anybody, and no
//! skill reaches it. It moves by a way of the client's data, which every client follows by
//! itself once it knows how the moves begin.

use std::time::Duration;

use tera_assets::AirObject;
use tera_datacenter::{
    DungeonEventTrigger, EventTerritoryNpc, FlightNeed, FlightPosition, MissionBring, NpcFlight,
    NpcSpawn, RuntimeCatalog,
};
use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use super::{NpcRegistry, SpawnedNpc, WorldSpace, events::Layer};
use crate::online::{Online, WorkEvent};

/// How much farther than the client's distance a player may be: both move on while the request
/// is under way.
const REACH_SLACK: f32 = 200.0;

/// The part of an NPC that belongs to the air.
pub(super) struct Airborne {
    /// The rule by which players take what it has; 0 for none.
    rule: u32,
    /// How often they have.
    uses: u32,
    flight: Option<Flight>,
    /// When it is gone, and whether that is because players have taken all it had.
    leaves: Option<(Instant, bool)>,
}

struct Flight {
    id: u32,
    began: Instant,
    from: [f32; 3],
    /// The speed at the begin of each move.
    starts: Vec<[f32; 3]>,
}

/// One that is on its way: a step of a mission has told an NPC to let go of it.
pub(super) struct Dropped {
    at: Instant,
    layer: Layer,
    step: MissionBring,
}

/// Who wants to take something.
pub struct Taker<'a> {
    pub player: i32,
    pub here: [f32; 3],
    pub flies: bool,
    /// Enough time has passed since it did the same the last time.
    pub rested: bool,
    pub carries: &'a dyn Fn(u32) -> bool,
}

/// What a player has taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taken {
    pub points: i64,
    /// How much the points count in the mission.
    pub rate: f64,
    pub interval: Duration,
    pub object: &'static AirObject,
}

/// Why the player takes nothing, as the client numbers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum NotTaken {
    NotFlying = 2,
    NotMoving = 3,
    Nothing = 4,
    TooFar = 5,
    TooSoon = 6,
    LacksEffect = 7,
    UsedUp = 8,
    NoPart = 9,
}

impl Flight {
    fn new(way: &NpcFlight, from: [f32; 3], now: Instant, roll: impl FnMut() -> f32) -> Self {
        Self {
            id: way.id,
            began: now,
            from,
            starts: starts(way, roll),
        }
    }

    fn position(&self, way: &NpcFlight, now: Instant) -> FlightPosition {
        let seconds = now.saturating_duration_since(self.began).as_secs_f32();
        way.stage(&self.starts, seconds)
    }

    fn place(&self, at: &FlightPosition) -> [f32; 3] {
        std::array::from_fn(|axis| self.from[axis] + at.offset[axis])
    }

    /// The whole flight, for clients that see the object from now on.
    fn frame(&self, npc: u64, way: &NpcFlight, now: Instant) -> S_SET_FLY_MOVE_INFO {
        let at = self.position(way, now);
        let [x, y, z] = self.place(&at);
        let starts = self.starts.iter();
        S_SET_FLY_MOVE_INFO {
            Starts: starts
                .map(|&[x, y, z]| FlyMoveEntry {
                    SpeedX: x,
                    SpeedY: y,
                    SpeedZ: z,
                })
                .collect(),
            Npc: npc,
            Flight: self.id as i32,
            FromX: self.from[0],
            FromY: self.from[1],
            FromZ: self.from[2],
            X: x,
            Y: y,
            Z: z,
            Elapsed: (at.seconds * 1_000.0) as i64,
            Move: at.index as i32,
        }
    }
}

/// The speed with which each move of `way` begins, drawn where the data leaves a choice.
fn starts(way: &NpcFlight, mut roll: impl FnMut() -> f32) -> Vec<[f32; 3]> {
    let steps = way.moves.iter().enumerate();
    let speeds = steps.map(|(index, step)| {
        let known = tera_assets::flight_start(way.id, index);
        known.map_or_else(
            || step.own_start(),
            |[least, most]| {
                std::array::from_fn(|axis| {
                    least[axis] + (most[axis] - least[axis]) * roll().clamp(0.0, 1.0)
                })
            },
        )
    });
    speeds.collect()
}

impl SpawnedNpc {
    pub(super) fn is_airborne(&self) -> bool {
        self.air.is_some()
    }

    /// The rule by which players take what it has, as the client is told.
    pub(super) fn interaction_rule(&self) -> u32 {
        self.air.as_ref().map_or(0, |air| air.rule)
    }

    /// What a client that sees it from now on has to know of its flight.
    pub(super) fn flight_frames(&self, catalog: &RuntimeCatalog, now: Instant) -> Vec<Vec<u8>> {
        let flight = self.air.as_ref().and_then(|air| air.flight.as_ref());
        let known = flight.and_then(|flight| Some((flight, catalog.npc_flight(flight.id)?)));
        let frame = known.map(|(flight, way)| flight.frame(self.game_id, way, now).encode());
        frame.into_iter().flatten().collect()
    }
}

impl NpcRegistry {
    /// Lets the NPC `id` hang or fly at `xyz` as its `place` says from `now` on, for good or for
    /// as long as it `lasts`.
    pub(super) fn lift(
        &mut self,
        catalog: &RuntimeCatalog,
        id: u64,
        (place, xyz): (&EventTerritoryNpc, [f32; 3]),
        (now, lasts): (Instant, Option<Duration>),
    ) {
        let way = catalog.npc_flight(place.flight);
        let flight = way.map(|way| Flight::new(way, xyz, now, || self.unit_roll()));
        if let Some(npc) = self.npcs.get_mut(&id) {
            (npc.xyz, npc.spawn_xyz) = (xyz, xyz);
            npc.untouchable = true;
            npc.air = Some(Box::new(Airborne {
                rule: place.interaction,
                uses: 0,
                flight,
                leaves: lasts.map(|lasts| (now + lasts, false)),
            }));
        }
    }

    /// A player takes what the NPC `id` has. What it is worth to the player is the matter of its
    /// session.
    pub fn take(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        id: u64,
        who: &Taker<'_>,
        now: Instant,
    ) -> Result<Taken, NotTaken> {
        let player = online.players.get(&who.player);
        let player = player.ok_or(NotTaken::Nothing)?;
        let npc = self.npcs.get_mut(&id).ok_or(NotTaken::Nothing)?;
        let seen = npc.alive && npc.space.contains_player(player);
        let (air, layer) = match (npc.layer(), npc.air.as_mut()) {
            (layer, Some(air)) if seen => (air, layer),
            _ => return Err(NotTaken::Nothing),
        };
        let known = catalog.npc_interaction(air.rule);
        let known = known.zip(tera_assets::air_object(air.rule));
        let (rule, object) = known.ok_or(NotTaken::Nothing)?;
        match rule.flight {
            FlightNeed::Flying if !who.flies => return Err(NotTaken::NotFlying),
            FlightNeed::Moving if !who.flies => return Err(NotTaken::NotMoving),
            _ => {}
        }
        let away = (0..3).map(|axis| (npc.xyz[axis] - who.here[axis]).powi(2));
        if away.sum::<f32>().sqrt() > rule.distance + REACH_SLACK {
            return Err(NotTaken::TooFar);
        }
        if !who.rested {
            return Err(NotTaken::TooSoon);
        }
        if rule.needs.is_some_and(|needs| !(who.carries)(needs)) {
            return Err(NotTaken::LacksEffect);
        }
        if object.uses > 0 && air.uses >= object.uses {
            return Err(NotTaken::UsedUp);
        }
        let rate = match layer.mission {
            Some(mission) if player.takes_part_in(mission) => self.missions.passing_rate(mission),
            _ => None,
        };
        let rate = match rate {
            None if rule.in_mission => return Err(NotTaken::NoPart),
            rate => rate.unwrap_or(0.0),
        };
        air.uses += 1;
        if object.uses > 0 && air.uses >= object.uses {
            let stays = Duration::from_millis(u64::from(object.leaves_ms));
            air.leaves = Some((now + stays, true));
        }
        let taken = Taken {
            points: rule.points,
            rate,
            interval: Duration::from_millis(u64::from(rule.interval_ms)),
            object,
        };
        let wanted = rule.id;
        self.queue_while_flagged(layer, |trigger| match trigger {
            DungeonEventTrigger::NpcInteraction { rule, flag } if *rule == wanted => Some(flag),
            _ => None,
        });
        Ok(taken)
    }

    /// Where a flying NPC is, for a client that asks.
    pub fn flight_of(
        &self,
        catalog: &RuntimeCatalog,
        space: WorldSpace,
        id: u64,
    ) -> Option<S_CURR_FLY_MOVE_INFO> {
        let npc = self.npcs.get(&id).filter(|npc| npc.space == space)?;
        let flight = npc.air.as_ref()?.flight.as_ref()?;
        let at = flight.position(catalog.npc_flight(flight.id)?, Instant::now());
        let [x, y, z] = flight.place(&at);
        Some(S_CURR_FLY_MOVE_INFO {
            Npc: id,
            Elapsed: (at.seconds * 1_000.0) as i64,
            X: x,
            Y: y,
            Z: z,
            Move: at.index as i32,
        })
    }

    /// An NPC of the scene is about to let go of another one.
    pub(super) fn queue_drop(&mut self, layer: Layer, step: &MissionBring, now: Instant) {
        self.missions.drops.push(Dropped {
            at: now + Duration::from_millis(u64::from(step.delay_ms)),
            layer,
            step: *step,
        });
    }

    /// Whatever the scene of `layer` was about to let go of does not come any more.
    pub(super) fn forget_drops(&mut self, layer: Layer) {
        self.missions.drops.retain(|drop| drop.layer != layer);
    }

    /// Moves what flies in the scene of `layer`, brings what is due and takes away what is over.
    pub(super) fn move_through_the_air(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        layer: Layer,
        now: Instant,
    ) {
        let mut gone = Vec::new();
        let mut again = Vec::new();
        for npc in self.npcs.within_mut(layer.space) {
            if npc.layer() != layer || !npc.alive {
                continue;
            }
            let Some(air) = npc.air.as_mut() else {
                continue;
            };
            if let Some((at, used_up)) = air.leaves
                && at <= now
            {
                gone.push((npc.game_id, used_up));
                continue;
            }
            let Some(flight) = air.flight.as_mut() else {
                continue;
            };
            let Some(way) = catalog.npc_flight(flight.id) else {
                continue;
            };
            let whole = Duration::from_secs_f32(way.seconds());
            if way.repeats && !whole.is_zero() && now >= flight.began + whole {
                // It begins anew where it has come to.
                let end = way.stage(&flight.starts, way.seconds());
                flight.from = flight.place(&end);
                flight.began += whole;
                again.push(npc.game_id);
            }
            let at = flight.place(&flight.position(way, now));
            let (east, north) = (at[0] - npc.xyz[0], at[1] - npc.xyz[1]);
            if east.hypot(north) > 1.0 {
                let turn = north.atan2(east) * (32_768.0 / std::f32::consts::PI);
                npc.heading = turn as i32 as i16;
            }
            npc.xyz = at;
        }
        for id in again {
            let flight = self.npcs.get(&id).and_then(|npc| npc.air.as_ref());
            let flight = flight.and_then(|air| air.flight.as_ref());
            let Some(way) = flight.and_then(|flight| catalog.npc_flight(flight.id)) else {
                continue;
            };
            let speeds = starts(way, || self.unit_roll());
            let npc = self.npcs.get_mut(&id);
            if let Some(flight) = npc
                .and_then(|npc| npc.air.as_mut())
                .and_then(|air| air.flight.as_mut())
            {
                flight.starts = speeds;
            }
            if let Some(npc) = self.npcs.get(&id) {
                for frame in npc.flight_frames(catalog, now) {
                    npc.broadcast(online, &frame);
                }
            }
        }
        for (id, used_up) in gone {
            self.leave_the_air(online, catalog, id, used_up, now);
        }
        self.bring_drops(online, catalog, layer, now);
    }

    /// Takes the NPC away. One whose place says so comes back when players have used it up.
    fn leave_the_air(
        &mut self,
        online: &mut Online,
        catalog: &RuntimeCatalog,
        id: u64,
        used_up: bool,
        now: Instant,
    ) {
        let Some(npc) = self.npcs.remove(&id) else {
            return;
        };
        super::events::vanish(online, &npc);
        if !used_up {
            return;
        }
        let layer = npc.layer();
        let key = npc.template.key;
        self.queue_while_flagged(layer, |trigger| match trigger {
            DungeonEventTrigger::NpcGone { npc, flag } if npc.key() == key => Some(flag),
            _ => None,
        });
        if let (Some(territory), Some(place)) = (npc.event_territory, npc.event_place)
            && let Some(respawn) = place.respawn
            && catalog
                .combat
                .dungeon_events()
                .territory(territory)
                .is_some()
        {
            let at = now + Duration::from_millis(u64::from(respawn.after_ms));
            self.events.bring_back(at, layer, territory, place);
        }
    }

    fn bring_drops(
        &mut self,
        online: &Online,
        catalog: &RuntimeCatalog,
        layer: Layer,
        now: Instant,
    ) {
        let due = |drop: &mut Dropped| drop.layer == layer && drop.at <= now;
        let due: Vec<_> = self.missions.drops.extract_if(.., due).collect();
        // Where something came, and from how far away it is seen.
        let mut came: Vec<([f32; 3], f32)> = Vec::new();
        for Dropped { step, .. } in due {
            let events = catalog.combat.dungeon_events();
            let Some(territory) = events.territory(step.territory) else {
                continue;
            };
            let row = |place: u16| territory.npcs.get(usize::from(place)).copied();
            let (Some(by), Some(place)) = (row(step.by), row(step.place)) else {
                continue;
            };
            let is_caller = |npc: &&SpawnedNpc| {
                npc.alive
                    && npc.layer() == layer
                    && npc.event_territory == Some(step.territory)
                    && npc.event_place == Some(by)
            };
            let caller = self.npcs.within(layer.space).find(is_caller);
            let Some((from, heading)) = caller.map(|npc| (npc.xyz, npc.heading)) else {
                continue;
            };
            let turn = f32::from(heading) * (std::f32::consts::PI / 32_768.0);
            let (sin, cos) = turn.sin_cos();
            let xyz = [
                from[0] + step.x * cos - step.y * sin,
                from[1] + step.x * sin + step.y * cos,
                from[2] + step.z,
            ];
            let spawn = NpcSpawn {
                zone_id: layer.space.zone_id(),
                npc: place.npc.key(),
                xyz,
                heading,
                passive: false,
                patrol_points: Vec::new(),
            };
            let id = self.in_layer(layer, |world| {
                let npc = world.insert_spawn(layer.space, catalog, &spawn, None)?;
                npc.event_territory = Some(step.territory);
                Some(npc.game_id)
            });
            if let Some(id) = id {
                let lasts = Duration::from_millis(u64::from(step.lasts_ms));
                let lasts = (!lasts.is_zero()).then_some(lasts);
                self.lift(catalog, id, (&place, xyz), (now, lasts));
                let seen = self.npcs.get(&id).map(|npc| npc.presentation.ranges.0);
                came.extend(seen.map(|range| (xyz, range)));
            }
        }
        // It happens every other second: nobody else on the map has to look around for it.
        for player in online.players.within(layer.space) {
            let here = [player.x, player.y, player.z];
            let sees = |&(at, range): &([f32; 3], f32)| super::dist_sq_2d(at, here) <= range;
            if came.iter().any(sees) {
                let _ = player.work_mailbox.try_send(WorkEvent::RefreshNpcs);
            }
        }
    }

    /// Queues the events of `layer` for which `flag_of` names a flag that is set.
    fn queue_while_flagged(
        &mut self,
        layer: Layer,
        flag_of: impl Fn(&DungeonEventTrigger) -> Option<&String>,
    ) {
        self.in_layer(layer, |world| {
            let events = &world.events;
            let set = |flag: &String| flag.is_empty() || events.is_flagged(layer, flag);
            let waiting = world.matching(layer.space, |trigger| flag_of(trigger).is_some_and(set));
            world.queue(layer.space, waiting);
        });
    }
}

#[cfg(test)]
mod tests;
