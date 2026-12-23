// SPDX-License-Identifier: AGPL-3.0-only
//! Actors that walk behind a player: the NPC of an escort task and the summoned companion.

use std::{io, time::Duration};

use tera_protocol::{packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{actors, online::Online};

const TICK: Duration = Duration::from_millis(100);
const STOP_RANGE: f32 = 95.0;
/// How close a companion goes to what its owner wants.
pub const ERRAND_RANGE: f32 = 40.0;
const SPEED: i16 = 220;

/// Why an actor appears or goes (`SPAWN_REASON` on the wire): it was summoned or dismissed.
pub const SUMMON: i32 = 0;
/// It comes into or goes out of a viewer's sight.
pub const SIGHT: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FollowerKind {
    Escort,
    Companion,
}

impl FollowerKind {
    pub const ALL: [Self; 2] = [Self::Escort, Self::Companion];

    pub fn despawn(self, id: u64, reason: i32) -> io::Result<Vec<u8>> {
        match self {
            Self::Escort => S_DESPAWN_NPC {
                GameId: id,
                ..Default::default()
            }
            .encode(),
            Self::Companion => S_REQUEST_DESPAWN_SERVANT {
                GameId: id,
                Reason: reason,
            }
            .encode(),
        }
    }
}

/// A player has at most one follower of each kind.
#[derive(Clone)]
pub enum Follower {
    Escort(S_SPAWN_NPC),
    Companion(S_REQUEST_SPAWN_SERVANT),
}

/// Runs an expression on the packet of either kind; both name the shared fields alike.
macro_rules! actor {
    ($follower:expr, $actor:ident => $body:expr) => {
        match $follower {
            Follower::Escort($actor) => $body,
            Follower::Companion($actor) => $body,
        }
    };
}

impl Follower {
    pub fn kind(&self) -> FollowerKind {
        match self {
            Self::Escort(_) => FollowerKind::Escort,
            Self::Companion(_) => FollowerKind::Companion,
        }
    }

    pub fn id(&self) -> u64 {
        actor!(self, actor => actor.GameId)
    }

    /// Puts it at `xyz` without a step on the way.
    pub fn put(&mut self, xyz: [f32; 3]) {
        actor!(self, actor => [actor.X, actor.Y, actor.Z] = xyz);
    }

    pub fn spawn(&self, reason: i32) -> io::Result<Vec<u8>> {
        match self {
            Self::Escort(actor) => actor.encode(),
            Self::Companion(actor) => S_REQUEST_SPAWN_SERVANT {
                Reason: reason,
                ..actor.clone()
            }
            .encode(),
        }
    }

    /// The frame that takes it from its owner's screen.
    pub fn dismiss(&self) -> io::Result<Vec<u8>> {
        match self {
            Self::Escort(actor) => actors::despawn(actor).encode(),
            Self::Companion(actor) => FollowerKind::Companion.despawn(actor.GameId, SUMMON),
        }
    }

    /// The next step toward `goal`; `None` once closer than `stop`.
    fn step(&mut self, goal: [f32; 3], stop: f32) -> io::Result<Option<Vec<u8>>> {
        actor!(self, actor => {
            let from = [actor.X, actor.Y, actor.Z];
            let delta = [goal[0] - from[0], goal[1] - from[1], goal[2] - from[2]];
            let distance = delta.iter().map(|value| value.powi(2)).sum::<f32>().sqrt();
            if distance <= stop + 0.01 {
                return Ok(None);
            }
            let step = (f32::from(SPEED) * TICK.as_secs_f32()).min(distance - stop);
            let offset = delta.map(|value| value * step / distance);
            let angle = delta[1].atan2(delta[0]);
            let heading = (angle * (32768.0 / std::f32::consts::PI)) as i32 as i16;
            [actor.X, actor.Y, actor.Z] =
                [from[0] + offset[0], from[1] + offset[1], from[2] + offset[2]];
            actor.Heading = heading;
            S_NPC_LOCATION {
                GameId: actor.GameId,
                X: from[0],
                Y: from[1],
                Z: from[2],
                Heading: heading,
                Speed: SPEED,
                DestX: actor.X,
                DestY: actor.Y,
                DestZ: actor.Z,
                MoveType: 0,
            }
            .encode()
            .map(Some)
        })
    }
}

/// Moves the followers of `owner` one tick and tells the players who see them; returns the
/// frames for the owner, none when every follower is close enough. The companion goes to its
/// `errand` first.
pub fn follow(
    online: &mut Online,
    owner: i32,
    errand: Option<[f32; 3]>,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(player) = online.players.get_mut(&owner) else {
        return Ok(Vec::new());
    };
    let position = [player.x, player.y, player.z];
    let mut frames = Vec::new();
    for follower in &mut player.followers {
        let (goal, stop) = match errand {
            Some(place) if follower.kind() == FollowerKind::Companion => (place, ERRAND_RANGE),
            _ => (position, STOP_RANGE),
        };
        if let Some(frame) = follower.step(goal, stop)? {
            frames.push((follower.kind(), follower.id(), frame));
        }
    }
    // Viewers whose full mailbox refused the follower get another try.
    let mut missing = Vec::new();
    for (kind, id, frame) in &frames {
        for peer in online.players.values() {
            if peer.displayed_followers.get(&(owner, *kind)) == Some(id) {
                let _ = peer.mailbox.try_send(frame.clone());
            } else if peer.displayed.contains(&owner) {
                missing.push(peer.id);
            }
        }
    }
    for viewer in missing {
        online.sync_followers(viewer, owner, SUMMON)?;
    }
    Ok(frames.into_iter().map(|(_, _, frame)| frame).collect())
}

pub fn next_tick() -> Instant {
    Instant::now() + TICK
}
