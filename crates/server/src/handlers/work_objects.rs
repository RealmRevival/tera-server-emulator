// SPDX-License-Identifier: AGPL-3.0-only

mod visibility;
use visibility::reconcile_visibility;
mod sync;
pub use sync::sync;
mod interaction;
pub use interaction::{dispatch, on_movement, prepare_arrow, prepare_visual_npc};
mod completion;
pub use completion::tick;
mod outcomes;
use outcomes::apply_outcome;
#[cfg(test)]
use outcomes::select_outcome;

use std::{
    collections::HashSet,
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tera_database::{QuestEffects, QuestItemChange, QuestTravel};
use tera_datacenter::{QuestNpc, QuestPosition, QuestWorkObject, RuntimeCatalog, WorkOutcome};
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use crate::{
    dialog,
    fallbacks::{Fallback, TravelReason},
    handlers::interactions::within_reach,
    inventory,
    npcs::{WorldNpcs, dist_sq_2d},
    online::WorkEvent,
    persistence::{Database, with_database},
    quests::{self, journal},
    world::Visit,
};

/// How far from the NPC or quest arrow that stands in for a work object its work may start: the
/// talk range.
const VISUAL_NPC_RANGE: f32 = 350.0;
// Work object states: preparation starts only from 2 and moves to 1; a finished work leaves
// the object in 0, and a failed start or a reset returns it to 2. The client draws the
// interaction arrow and sends `C_PREPARE_WORKOBJECT` only for state 2.
const WORK_READY: u32 = 2;
const WORK_BUSY: u32 = 1;
const WORK_INACTIVE: u32 = 0;
static NEXT_WORK_ID: AtomicU64 = AtomicU64::new(0x0000_E000_0000_0001);

struct VisibleWork {
    game_id: u64,
    template: QuestWorkObject,
    position: QuestPosition,
    in_use: bool,
    available: bool,
}

struct ActivePrepare {
    game_id: u64,
    deadline: Instant,
    /// Where the user stood when preparation started; moving away cancels it.
    origin: [f32; 3],
}

struct PendingWorkTeleport {
    deadline: Instant,
    zone_id: i32,
    xyz: [f32; 3],
    heading: i16,
}

/// Departure length when the catalog has no `S1ActionScripts@playingTime` for the script;
/// the length shared by most authored travel scripts.
const DEFAULT_DEPARTURE_SCRIPT: Duration = Duration::from_millis(3000);

/// Movement tolerated during preparation before it counts as walking away (client jitter).
const PREPARE_MOVE_TOLERANCE: f32 = 10.0;

#[derive(Default)]
pub struct WorkObjects {
    visible: Vec<VisibleWork>,
    active: Option<ActivePrepare>,
    pending_teleport: Option<PendingWorkTeleport>,
    playing_movies: HashSet<(i32, i32)>,
    blocked_teleports: HashSet<(i32, i32)>,
}

impl WorkObjects {
    /// The quest transaction has already stored the destination. Only the
    /// visual transition is delayed while the client plays the script.
    /// `script_ms` is the script's authored playing time; zero uses the default length.
    pub(crate) fn schedule_departure(
        &mut self,
        script_ms: u64,
        zone_id: i32,
        xyz: [f32; 3],
        heading: i16,
    ) {
        let length = match script_ms {
            0 => DEFAULT_DEPARTURE_SCRIPT,
            ms => Duration::from_millis(ms),
        };
        self.pending_teleport = Some(PendingWorkTeleport {
            deadline: Instant::now() + length,
            zone_id,
            xyz,
            heading,
        });
    }

    pub fn departing(&self) -> bool {
        self.pending_teleport.is_some()
    }

    pub fn deadline(&self) -> Option<Instant> {
        match (
            self.active.as_ref().map(|a| a.deadline),
            self.pending_teleport.as_ref().map(|p| p.deadline),
        ) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn clear(&mut self) {
        self.visible.clear();
        self.active = None;
        self.pending_teleport = None;
        self.playing_movies.clear();
        self.blocked_teleports.clear();
    }
}

impl VisibleWork {
    /// Whether a player in `zone` at `xyz` may start this work. Only the start asks: walking away
    /// afterwards cancels the preparation on its own.
    fn in_range(&self, zone: i32, xyz: [f32; 3]) -> bool {
        let distance = if self.template.visual_npc.is_some() {
            VISUAL_NPC_RANGE
        } else if self.template.interaction_distance > 0.0 {
            self.template.interaction_distance
        } else {
            tera_assets::constant("interact_work_object_distance") as f32
        };
        self.near(zone, xyz, distance)
    }

    fn near(&self, zone: i32, xyz: [f32; 3], distance: f32) -> bool {
        let QuestPosition { zone_id, x, y, z } = self.position;
        zone == zone_id && within_reach(xyz, [x, y, z], distance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_outcome_weights_leave_unassigned_probability() {
        let outcomes = [0.25, 0.5].map(|probability| WorkOutcome {
            probability,
            spawns: Vec::new(),
            abnormalities: Vec::new(),
        });
        assert_eq!(select_outcome(&outcomes, 0.0).unwrap().probability, 0.25);
        assert_eq!(select_outcome(&outcomes, 0.25).unwrap().probability, 0.5);
        assert!(select_outcome(&outcomes, 0.75).is_none());
    }
}
