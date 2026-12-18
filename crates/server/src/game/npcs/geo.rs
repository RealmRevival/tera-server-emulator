// SPDX-License-Identifier: AGPL-3.0-only
//! Dynamic geometry of each world space: doors (`S_SPAWN_DOOR`) that `dynamicGeo` event steps
//! open, and shuttles (lifts) that wait at each stop and travel to the next
//! (`S_MOVE_SHUTTLE`). Layouts follow tera-data.

use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use tera_protocol::{packets::*, wire::Packet};

use super::{NpcRegistry, WorldSpace, broadcast_space};
use crate::online::Online;

static NEXT_ID: AtomicU64 = AtomicU64::new(0x0000_D000_0000_0000);

#[derive(Default)]
pub(super) struct GeoRuntime {
    spaces: HashSet<WorldSpace>,
    doors: HashMap<(WorldSpace, u32), Door>,
    shuttles: HashMap<(WorldSpace, u32), Shuttle>,
    /// Signs players placed (`C_SPAWN_BUILD_OBJECT`), by game ID.
    signs: HashMap<u64, Sign>,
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
    next_at: Instant,
}

impl GeoRuntime {
    pub(super) fn forget_spaces(&mut self, gone: impl Fn(WorldSpace) -> bool) {
        self.spaces.retain(|space| !gone(*space));
        self.doors.retain(|(space, _), _| !gone(*space));
        self.shuttles.retain(|(space, _), _| !gone(*space));
        self.signs.retain(|_, sign| !gone(sign.space));
    }

    /// Drops the signs of a player who left the world.
    pub(super) fn forget_owner(&mut self, owner: i32) {
        self.signs.retain(|_, sign| sign.owner != owner);
    }
}

impl NpcRegistry {
    /// Creates the doors and shuttles of every space players are in, and moves the shuttles.
    pub(super) fn update_geo(&mut self, online: &Online, now: Instant) {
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
                self.geo.doors.insert(
                    (space, door.id),
                    Door {
                        game_id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                        open: door.open,
                    },
                );
            }
            for shuttle in geo.shuttles(space.zone_id()) {
                self.geo.shuttles.insert(
                    (space, shuttle.id),
                    Shuttle {
                        game_id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                        heading: shuttle.heading,
                        stop: 0,
                        moving: false,
                        next_at: now + Duration::from_millis(u64::from(shuttle.stops[0].stop_ms)),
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
            if now < state.next_at {
                continue;
            }
            let count = shuttle.stops.len();
            if state.moving {
                state.moving = false;
                state.stop = (state.stop + 1) % count;
                state.next_at =
                    now + Duration::from_millis(u64::from(shuttle.stops[state.stop].stop_ms));
                continue;
            }
            let from = shuttle.stops[state.stop];
            let to = shuttle.stops[(state.stop + 1) % count];
            let time = from.move_ms.max(1);
            state.moving = true;
            state.next_at = now + Duration::from_millis(u64::from(time));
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
        doors.chain(shuttles).chain(signs).collect()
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
