// SPDX-License-Identifier: AGPL-3.0-only
//! Frightened monsters (effect 232): they drop what they do and run, first away from whoever
//! scared them, then this way and that, until the fear is over.

use super::*;
use crate::{
    damage::Roll,
    game::{
        reactions::CUT_BY_REACTION,
        terrain::{ground_below, walk_reachable},
    },
};

/// How long a creature waits that finds no way where it turns.
const NO_WAY: Duration = Duration::from_secs(1);
/// It turns at most so many times; then it stands until the fear is over.
const MOST_LEGS: u32 = 31;
/// What the client is told of a fear that is over.
const FEAR_OVER: i32 = 17;

/// One straight run.
#[derive(Clone, Copy)]
struct Leg {
    start: [f32; 3],
    end: [f32; 3],
    began: Instant,
    lasts: Duration,
}

impl Leg {
    fn at(&self, now: Instant) -> [f32; 3] {
        let gone = now.saturating_duration_since(self.began).as_secs_f32();
        let share = (gone / self.lasts.as_secs_f32().max(0.001)).min(1.0);
        std::array::from_fn(|i| self.start[i] + (self.end[i] - self.start[i]) * share)
    }
}

/// The flight of a frightened creature.
pub(in crate::game::npcs) struct Fear {
    /// Who scared it.
    by: u64,
    /// How far it runs before it turns.
    length: f32,
    /// The number of its flight, which the packets name.
    id: i32,
    legs: u32,
    leg: Option<Leg>,
}

impl Fear {
    pub(in crate::game::npcs) fn new(by: u64, length: f32) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        // The client keeps the numbers of its own movements apart from these.
        let id = 0x0c00_0000 | (NEXT_ID.fetch_add(1, Ordering::Relaxed) & 0x03ff_ffff) as i32;
        Self {
            by,
            length,
            id: -id,
            legs: 0,
            leg: None,
        }
    }
}

impl SpawnedNpc {
    /// Lets a stun, fear or petrification that has begun break off what the NPC does.
    pub(super) fn drop_everything(&mut self, online: &Online, now: Instant) {
        if let Some(end) = self.interrupt(now, CUT_BY_REACTION) {
            self.broadcast(online, &end);
            self.next_attack_at = None;
        }
        self.combat_ai.moving = None;
        self.combat_ai.following = None;
        self.combat_ai.patience.walking_since = None;
        self.stop_moving(online);
    }

    /// Lets a frightened NPC run on, or ends its flight when the fear is over.
    pub(super) fn run_scared(
        &mut self,
        online: &Online,
        npc_index: &fights::NpcIndex,
        now: Instant,
    ) {
        if !self.effects.frightened {
            if let Some(fear) = self.fear.take() {
                self.stop_running_scared(online, &fear);
            }
            return;
        }
        let Some(mut fear) = self.fear.take() else {
            return;
        };
        if let Some(leg) = fear.leg {
            self.xyz = leg.at(now);
        }
        let over = |leg: Leg| now >= leg.began + leg.lasts;
        if fear.leg.is_none_or(over) && fear.legs < MOST_LEGS {
            self.turn_and_run(online, npc_index, &mut fear, now);
        }
        self.fear = Some(fear);
    }

    fn turn_and_run(
        &mut self,
        online: &Online,
        npc_index: &fights::NpcIndex,
        fear: &mut Fear,
        now: Instant,
    ) {
        let speed = self.run_speed();
        // What cannot walk stands there and does nothing.
        if self.is_rooted() || speed <= 0 {
            return;
        }
        let source = crate::online::character_id(fear.by)
            .and_then(|id| online.players.get(&id))
            .map(|player| [player.x, player.y, player.z])
            .or_else(|| npc_index.get(&fear.by).map(|npc| npc.xyz));
        let away = source.filter(|&from| fear.legs == 0 && dist_sq_2d(from, self.xyz) > 1.0);
        let heading = away.map_or_else(
            || (self.wander_rng.unit() * 65_536.0) as u16 as i16,
            |from| heading_toward(from, self.xyz),
        );
        let way = f32::from(heading) * (std::f32::consts::PI / 32_768.0);
        let goal = [
            self.xyz[0] + way.cos() * fear.length,
            self.xyz[1] + way.sin() * fear.length,
            self.xyz[2],
        ];
        let zone = self.space.zone_id();
        let mut end = walk_reachable(zone, self.xyz, goal, true).end;
        end[2] = ground_below(zone, end).unwrap_or(end[2]);
        let distance = dist_sq_2d(self.xyz, end).sqrt();
        let lasts = if distance < 1.0 {
            NO_WAY
        } else {
            Duration::from_secs_f32(distance / f32::from(speed))
        };
        self.heading = heading;
        fear.legs += 1;
        fear.leg = Some(Leg {
            start: self.xyz,
            end,
            began: now,
            lasts,
        });
        let stage = S_FEARMOVE_STAGE {
            GameId: self.game_id,
            MoveId: fear.id,
            X: self.xyz[0],
            Y: self.xyz[1],
            Z: self.xyz[2],
            Heading: heading,
            Speed: speed,
            DestX: end[0],
            DestY: end[1],
            DestZ: end[2],
            Type: 0,
        };
        if let Ok(stage) = stage.encode() {
            self.broadcast(online, &stage);
        }
    }

    fn stop_running_scared(&mut self, online: &Online, fear: &Fear) {
        if fear.leg.is_none() {
            return;
        }
        let end = S_FEARMOVE_END {
            GameId: self.game_id,
            MoveId: fear.id,
            X: self.xyz[0],
            Y: self.xyz[1],
            Z: self.xyz[2],
            Heading: self.heading,
            Speed: self.run_speed(),
            Reason: FEAR_OVER,
            Type: 0,
        };
        if let Ok(end) = end.encode() {
            self.broadcast(online, &end);
        }
    }
}
