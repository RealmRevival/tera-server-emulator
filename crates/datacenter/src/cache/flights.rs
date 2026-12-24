// SPDX-License-Identifier: AGPL-3.0-only

//! What hangs or flies in the air for players to pass through or to shoot at: the rules of the
//! client for doing so (`NpcInteractionData`) and the ways such objects fly (`FlyObjectData`).

use serde::{Deserialize, Serialize};

/// What a player has to do in the air to take an object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum FlightNeed {
    /// Nothing: it can stand on the ground.
    #[default]
    None,
    /// To fly.
    Flying,
    /// To fly and to move.
    Moving,
}

/// A rule by which players take what an NPC has to give in passing.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcInteraction {
    pub id: u32,
    pub points: i64,
    pub distance: f32,
    /// How long it takes until the player can do it again.
    pub interval_ms: u32,
    /// The abnormality the player needs for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<u32>,
    /// Only for those who take part in the Guardian Legion mission.
    pub in_mission: bool,
    pub flight: FlightNeed,
}

/// The way an object flies: its moves one after the other, and then again if it `repeats`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct NpcFlight {
    pub id: u32,
    pub repeats: bool,
    pub moves: Vec<FlightMove>,
}

/// So many seconds with a speed that changes by `accel` a second up to `limit`, along each axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct FlightMove {
    pub accel: [f32; 3],
    pub limit: [f32; 3],
    pub seconds: f32,
}

/// Where an object is on its way.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlightPosition {
    /// The move it is at, and for how many seconds.
    pub index: usize,
    pub seconds: f32,
    /// How far it is from where the way began.
    pub offset: [f32; 3],
}

impl FlightMove {
    /// The speed it begins with where the server's data names no other: without a change it is
    /// the limit, and else it starts from rest.
    pub fn own_start(&self) -> [f32; 3] {
        std::array::from_fn(|axis| match self.accel[axis] {
            0.0 => self.limit[axis],
            _ => 0.0,
        })
    }

    /// How far it goes in `seconds` when it begins with the speed `start`.
    fn way(&self, start: [f32; 3], seconds: f32) -> [f32; 3] {
        std::array::from_fn(|axis| {
            let (accel, limit, start) = (self.accel[axis], self.limit[axis], start[axis]);
            if accel == 0.0 {
                return start * seconds;
            }
            let gains = ((limit - start) / accel).clamp(0.0, seconds);
            (start + accel * gains / 2.0) * gains + limit * (seconds - gains)
        })
    }
}

impl NpcFlight {
    /// How long it takes once.
    pub fn seconds(&self) -> f32 {
        self.moves.iter().map(|step| step.seconds).sum()
    }

    /// Where it is `seconds` after it began, if its moves start with the speeds `starts`. At the
    /// end it stays.
    pub fn stage(&self, starts: &[[f32; 3]], seconds: f32) -> FlightPosition {
        let mut stage = FlightPosition {
            seconds,
            ..Default::default()
        };
        for (index, step) in self.moves.iter().enumerate() {
            stage.index = index;
            let start = starts.get(index).copied().unwrap_or_default();
            let way = step.way(start, stage.seconds.min(step.seconds));
            stage.offset = std::array::from_fn(|axis| stage.offset[axis] + way[axis]);
            if stage.seconds < step.seconds || index + 1 == self.moves.len() {
                stage.seconds = stage.seconds.min(step.seconds);
                break;
            }
            stage.seconds -= step.seconds;
        }
        stage
    }
}

impl super::RuntimeCatalog {
    pub fn npc_interaction(&self, rule: u32) -> Option<&NpcInteraction> {
        self.npc_interactions.get(&rule)
    }

    pub fn npc_flight(&self, id: u32) -> Option<&NpcFlight> {
        self.npc_flights.get(&id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_object_gains_speed_up_to_its_limit_and_ends_where_the_next_move_begins() {
        let flight = NpcFlight {
            id: 1,
            repeats: true,
            moves: vec![
                FlightMove {
                    accel: [100.0, 0.0, 0.0],
                    limit: [200.0, 0.0, -75.0],
                    seconds: 4.0,
                },
                FlightMove {
                    accel: [-100.0, 0.0, 0.0],
                    limit: [0.0; 3],
                    seconds: 3.0,
                },
            ],
        };
        let starts = [flight.moves[0].own_start(), [200.0, 0.0, 0.0]];
        assert_eq!(starts[0], [0.0, 0.0, -75.0]);
        let at = |seconds| {
            let stage = flight.stage(&starts, seconds);
            (stage.index, stage.seconds, stage.offset)
        };
        assert_eq!(at(1.0), (0, 1.0, [50.0, 0.0, -75.0]));
        assert_eq!(at(3.0), (0, 3.0, [400.0, 0.0, -225.0]));
        // It slows down to rest within two seconds and stays there for the third.
        assert_eq!(at(5.0), (1, 1.0, [750.0, 0.0, -300.0]));
        assert_eq!(at(6.5), (1, 2.5, [800.0, 0.0, -300.0]));
        assert_eq!(at(60.0), (1, 3.0, [800.0, 0.0, -300.0]));
        assert_eq!(flight.seconds(), 7.0);
        assert_eq!(NpcFlight::default().stage(&[], 5.0).offset, [0.0; 3]);
    }
}
