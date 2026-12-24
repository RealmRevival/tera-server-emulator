// SPDX-License-Identifier: AGPL-3.0-only
//! Dynamic geometry of each world space: doors (`S_SPAWN_DOOR`) that `dynamicGeo` event steps
//! open, and shuttles (lifts) that wait at each stop and travel to the next
//! (`S_MOVE_SHUTTLE`). Shuttles marked `auto="false"` rest until a
//! `Shuttle` event step (or a passenger, for `moveWhenStepOn`) calls them; they then run their
//! stops to the end, and the next call runs them back. Layouts follow tera-data.

use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::time::Instant;

use tera_assets::Campfire;
use tera_protocol::{packets::*, wire::Packet};

use super::{NpcRegistry, WorldSpace, broadcast_space};
use crate::online::{Online, WorkEvent};

static NEXT_ID: AtomicU64 = AtomicU64::new(0x0000_D000_0000_0000);

#[derive(Default)]
pub(super) struct GeoRuntime {
    spaces: HashSet<WorldSpace>,
    doors: HashMap<(WorldSpace, u32), Door>,
    shuttles: HashMap<(WorldSpace, u32), Shuttle>,
    /// Signs players placed (`C_SPAWN_BUILD_OBJECT`), by game ID.
    signs: HashMap<u64, Sign>,
    campfires: HashMap<u64, Burning>,
    /// When those near a campfire hear of it next.
    warms: Option<Instant>,
}

/// A campfire somebody has lit.
struct Burning {
    space: WorldSpace,
    place: [f32; 3],
    fire: &'static Campfire,
    ends: Instant,
    weak: bool,
}

impl Burning {
    /// Whether `at` is near enough to rest here. Whole units count.
    fn warms(&self, at: [f32; 3]) -> bool {
        let [dx, dy, dz] = std::array::from_fn(|axis| at[axis] - self.place[axis]);
        dx.hypot(dy).trunc() < self.fire.radius && dz.trunc().abs() < self.fire.height
    }

    fn spawn(&self, game_id: u64) -> Option<Vec<u8>> {
        let [x, y, z] = self.place;
        let spawn = S_SPAWN_BONFIRE {
            GameId: game_id,
            Kind: self.fire.kind,
            X: x,
            Y: y,
            Z: z,
            Weak: i32::from(self.weak),
            ..Default::default()
        };
        spawn.encode().ok()
    }
}

struct Sign {
    space: WorldSpace,
    owner: i32,
    frame: Vec<u8>,
}

struct Door {
    game_id: u64,
    open: bool,
}

struct Shuttle {
    game_id: u64,
    heading: i16,
    /// The stop it waits at or travels from.
    stop: usize,
    moving: bool,
    /// When it arrives or leaves its stop; `None` while a called shuttle rests.
    next_at: Option<Instant>,
    /// A called shuttle runs back toward its first stop.
    backward: bool,
}

impl Shuttle {
    /// The stop after the current one: the next in its direction for a called shuttle, the
    /// next in the cycle otherwise.
    fn next_stop(&self, route: &tera_datacenter::GeoShuttle) -> usize {
        if route.manual && self.backward {
            self.stop.saturating_sub(1)
        } else {
            (self.stop + 1) % route.stops.len()
        }
    }

    /// How long the leg from the current stop takes; running back reuses the time of the
    /// same leg forward.
    fn leg_ms(&self, route: &tera_datacenter::GeoShuttle) -> u32 {
        let from = if route.manual && self.backward {
            self.stop.saturating_sub(1)
        } else {
            self.stop
        };
        route.stops[from].move_ms.max(1)
    }

    /// Whether a called shuttle reached the end of its run.
    fn at_end(&self, route: &tera_datacenter::GeoShuttle) -> bool {
        route.manual
            && if self.backward {
                self.stop == 0
            } else {
                self.stop + 1 == route.stops.len()
            }
    }
}

impl GeoRuntime {
    pub(super) fn forget_spaces(&mut self, gone: impl Fn(WorldSpace) -> bool) {
        self.spaces.retain(|space| !gone(*space));
        self.doors.retain(|(space, _), _| !gone(*space));
        self.shuttles.retain(|(space, _), _| !gone(*space));
        self.signs.retain(|_, sign| !gone(sign.space));
        self.campfires.retain(|_, fire| !gone(fire.space));
    }

    /// A door that is shut.
    #[cfg(test)]
    pub(super) fn put_door(&mut self, space: WorldSpace, id: u32) {
        let door = Door {
            game_id: 1,
            open: false,
        };
        self.doors.insert((space, id), door);
    }

    #[cfg(test)]
    pub(super) fn open_doors(&self, space: WorldSpace) -> impl Iterator<Item = u32> {
        let its = self.doors.iter().filter(move |((at, _), _)| *at == space);
        its.filter(|(_, door)| door.open).map(|((_, id), _)| *id)
    }

    /// Drops the signs of a player who left the world.
    pub(super) fn forget_owner(&mut self, owner: i32) {
        self.signs.retain(|_, sign| sign.owner != owner);
    }
}

impl NpcRegistry {
    /// Creates the doors and shuttles of every space players are in, and moves the shuttles.
    pub(super) fn update_geo(&mut self, online: &Online, now: Instant) {
        self.tend_campfires(online, now);
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let geo = catalog.combat.dynamic_geo();
        let spaces: HashSet<WorldSpace> = online
            .players
            .values()
            .map(|player| WorldSpace::for_player(online, player.zone, player.id))
            .collect();
        for &space in &spaces {
            if !self.geo.spaces.insert(space) {
                continue;
            }
            for door in geo.doors(space.zone_id()) {
                let known = self.geo.doors.entry((space, door.id));
                known.or_insert_with(|| Door {
                    game_id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                    open: door.open,
                });
            }
            for shuttle in geo.shuttles(space.zone_id()) {
                self.geo.shuttles.insert(
                    (space, shuttle.id),
                    Shuttle {
                        game_id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                        heading: shuttle.heading,
                        stop: 0,
                        moving: false,
                        next_at: (!shuttle.manual).then(|| {
                            now + Duration::from_millis(u64::from(shuttle.stops[0].stop_ms))
                        }),
                        backward: false,
                    },
                );
            }
        }
        for ((space, id), state) in &mut self.geo.shuttles {
            let Some(shuttle) = geo
                .shuttles(space.zone_id())
                .iter()
                .find(|shuttle| shuttle.id == *id)
            else {
                continue;
            };
            if state.next_at.is_none_or(|at| now < at) {
                continue;
            }
            if state.moving {
                state.moving = false;
                state.stop = state.next_stop(shuttle);
                state.next_at = if state.at_end(shuttle) {
                    // A called shuttle rests at the end of its run; the next call turns it.
                    state.backward = !state.backward;
                    None
                } else {
                    Some(now + Duration::from_millis(u64::from(shuttle.stops[state.stop].stop_ms)))
                };
                continue;
            }
            let from = shuttle.stops[state.stop];
            let to = shuttle.stops[state.next_stop(shuttle)];
            let time = state.leg_ms(shuttle);
            state.moving = true;
            state.next_at = Some(now + Duration::from_millis(u64::from(time)));
            if let Ok(frame) = (S_MOVE_SHUTTLE {
                GameId: state.game_id,
                FromX: from.x,
                FromY: from.y,
                FromZ: from.z,
                ToX: to.x,
                ToY: to.y,
                ToZ: to.z,
                Time: time,
            })
            .encode()
            {
                broadcast_space(online, *space, &frame);
            }
        }
    }

    /// The doors and shuttles of `space` for a player who just arrived.
    pub fn geo_spawns(&self, space: WorldSpace) -> Vec<Vec<u8>> {
        let Some(catalog) = self.catalog.as_ref() else {
            return Vec::new();
        };
        let geo = catalog.combat.dynamic_geo();
        let doors = self
            .geo
            .doors
            .iter()
            .filter(|((door_space, _), _)| *door_space == space)
            .filter_map(|((_, id), door)| {
                S_SPAWN_DOOR {
                    GameId: door.game_id,
                    Id: *id,
                    Open: door.open,
                }
                .encode()
                .ok()
            });
        let shuttles = self
            .geo
            .shuttles
            .iter()
            .filter(|((shuttle_space, _), _)| *shuttle_space == space)
            .filter_map(|((_, id), state)| {
                let shuttle = geo
                    .shuttles(space.zone_id())
                    .iter()
                    .find(|shuttle| shuttle.id == *id)?;
                let at = shuttle.stops[state.stop];
                S_SPAWN_SHUTTLE {
                    GameId: state.game_id,
                    Id: *id,
                    X: at.x,
                    Y: at.y,
                    Z: at.z,
                    Heading: state.heading,
                }
                .encode()
                .ok()
            });
        let signs = self
            .geo
            .signs
            .values()
            .filter(|sign| sign.space == space)
            .map(|sign| sign.frame.clone());
        let fires = self.geo.campfires.iter();
        let fires = fires
            .filter(|(_, fire)| fire.space == space)
            .filter_map(|(&id, fire)| fire.spawn(id));
        doors.chain(shuttles).chain(signs).chain(fires).collect()
    }

    /// Whether a campfire burns so near to `place` that `fire` cannot be lit there.
    pub(crate) fn campfire_near(
        &self,
        space: WorldSpace,
        place: [f32; 3],
        fire: &Campfire,
    ) -> bool {
        /// So far apart are the edges of two campfires at least.
        const BETWEEN: f32 = 16.0;
        self.geo.campfires.values().any(|other| {
            let away = (place[0] - other.place[0]).hypot(place[1] - other.place[1]);
            other.space == space && away < fire.radius + other.fire.radius + BETWEEN
        })
    }

    pub(crate) fn light_campfire(
        &mut self,
        online: &Online,
        space: WorldSpace,
        place: [f32; 3],
        fire: &'static Campfire,
    ) {
        let game_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let burning = Burning {
            space,
            place,
            fire,
            ends: Instant::now() + fire.lasts,
            weak: false,
        };
        if let Some(frame) = burning.spawn(game_id) {
            broadcast_space(online, space, &frame);
        }
        self.geo.campfires.insert(game_id, burning);
    }

    /// Lets campfires burn down, and once a second tells those near one of it.
    fn tend_campfires(&mut self, online: &Online, now: Instant) {
        const BEAT: Duration = Duration::from_secs(1);
        if self.geo.campfires.is_empty() || self.geo.warms.is_some_and(|next| now < next) {
            return;
        }
        self.geo.warms = Some(now + BEAT);
        self.geo.campfires.retain(|&id, burning| {
            let space = burning.space;
            if now >= burning.ends {
                let gone = S_DESPAWN_BONFIRE {
                    GameId: id,
                    BurntOut: true,
                };
                if let Ok(frame) = gone.encode() {
                    broadcast_space(online, space, &frame);
                }
                return false;
            }
            if !burning.weak && now + burning.fire.weak >= burning.ends {
                burning.weak = true;
                let weak = S_BONFIRE_STATUS {
                    GameId: id,
                    Weak: true,
                };
                if let Ok(frame) = weak.encode() {
                    broadcast_space(online, space, &frame);
                }
            }
            for player in online.players.within(space) {
                if burning.warms([player.x, player.y, player.z]) {
                    let _ = player.work_mailbox.try_send(WorkEvent::Campfire {
                        space,
                        fire: burning.fire,
                    });
                }
            }
            true
        });
    }

    /// Places a player's sign; a player keeps one sign at a time.
    pub fn place_sign(
        &mut self,
        online: &Online,
        space: WorldSpace,
        owner: (i32, &str),
        (item_id, xyz, heading, message): (u32, [f32; 3], i16, String),
    ) {
        self.remove_signs_of(online, owner.0);
        let game_id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let Ok(frame) = (S_SPAWN_BUILD_OBJECT {
            OwnerName: owner.1.to_owned(),
            Message: message,
            GameId: game_id,
            ItemId: item_id,
            X: xyz[0],
            Y: xyz[1],
            Z: xyz[2],
            Heading: heading,
            ..Default::default()
        })
        .encode() else {
            return;
        };
        broadcast_space(online, space, &frame);
        self.geo.signs.insert(
            game_id,
            Sign {
                space,
                owner: owner.0,
                frame,
            },
        );
    }

    /// Removes the sign `game_id` if `owner` placed it.
    pub fn remove_sign(&mut self, online: &Online, owner: i32, game_id: u64) {
        if self
            .geo
            .signs
            .get(&game_id)
            .is_some_and(|sign| sign.owner == owner)
            && let Some(sign) = self.geo.signs.remove(&game_id)
            && let Ok(frame) = (S_DESPAWN_BUILD_OBJECT { GameId: game_id }).encode()
        {
            broadcast_space(online, sign.space, &frame);
        }
    }

    /// Removes every sign `owner` placed, when they place another or leave the world.
    pub fn remove_signs_of(&mut self, online: &Online, owner: i32) {
        let ids: Vec<u64> = self
            .geo
            .signs
            .iter()
            .filter(|(_, sign)| sign.owner == owner)
            .map(|(&id, _)| id)
            .collect();
        for id in ids {
            self.remove_sign(online, owner, id);
        }
    }

    /// Calls a resting shuttle (a `Shuttle` event step, or a passenger of a `moveWhenStepOn`
    /// shuttle): it leaves after its stop's wait. Cycling and travelling shuttles ignore it.
    pub(super) fn call_shuttle(&mut self, space: WorldSpace, id: u32, now: Instant) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let Some(route) = catalog
            .combat
            .dynamic_geo()
            .shuttles(space.zone_id())
            .iter()
            .find(|shuttle| shuttle.id == id)
        else {
            return;
        };
        if let Some(state) = self.geo.shuttles.get_mut(&(space, id))
            && state.next_at.is_none()
        {
            let wait = route.stops[state.stop].stop_ms;
            state.next_at = Some(now + Duration::from_millis(u64::from(wait)));
        }
    }

    /// A player boards shuttle `game_id`; a `moveWhenStepOn` shuttle answers the call.
    pub fn board_shuttle(&mut self, space: WorldSpace, game_id: u64) {
        let Some(catalog) = self.catalog.clone() else {
            return;
        };
        let boarded = self
            .geo
            .shuttles
            .iter()
            .find(|((shuttle_space, _), state)| *shuttle_space == space && state.game_id == game_id)
            .map(|((_, id), _)| *id);
        if let Some(id) = boarded
            && catalog
                .combat
                .dynamic_geo()
                .shuttles(space.zone_id())
                .iter()
                .any(|shuttle| shuttle.id == id && shuttle.step_on)
        {
            self.call_shuttle(space, id, Instant::now());
        }
    }

    /// Moves the doors of battleground matches and shows them to the players there.
    pub(crate) fn move_doors(&mut self, online: &Online, moves: &[crate::battlegrounds::DoorMove]) {
        for it in moves {
            // The match may be quicker than the look for new spaces, which leaves this door alone.
            let door = self.geo.doors.entry((it.space, it.door));
            let door = door.or_insert_with(|| Door {
                game_id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                open: false,
            });
            door.open = it.open;
            let shown = S_SPAWN_DOOR {
                GameId: door.game_id,
                Id: it.door,
                Open: door.open,
            };
            if let Ok(frame) = shown.encode() {
                broadcast_space(online, it.space, &frame);
            }
        }
    }

    /// Opens a door (`dynamicGeo`) and shows it open to the space.
    pub(super) fn open_door(&mut self, online: &Online, space: WorldSpace, id: u32) {
        let Some(door) = self.geo.doors.get_mut(&(space, id)) else {
            return;
        };
        door.open = true;
        if let Ok(frame) = (S_SPAWN_DOOR {
            GameId: door.game_id,
            Id: id,
            Open: true,
        })
        .encode()
        {
            broadcast_space(online, space, &frame);
        }
    }
}
