// SPDX-License-Identifier: AGPL-3.0-only

//! Scripted zone events restored from the historical `DungeonData_<zone>.xml` sheets: the
//! message, invincibility, spawn and kill steps that NPC AI and NPC health thresholds start.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::QuestNpc;

/// One event group of a zone (continent) and the tasks it runs in order.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DungeonEvent {
    pub zone_id: i32,
    pub trigger: DungeonEventTrigger,
    /// Whether the group may run again once it has run in a world space.
    #[serde(default, skip_serializing_if = "is_false")]
    pub repeat: bool,
    pub tasks: Vec<DungeonEventTask>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DungeonEventTrigger {
    /// Started by an NPC AI work (`dungeonEventGroup`) with this group ID.
    Group(u32),
    /// Started when an NPC's HP falls to `percent` or below; 0 is its death.
    NpcHp(NpcHpTrigger),
    /// Started when a `flag` task sets this name to a non-zero value.
    Flag(String),
    /// Started when all living NPCs spawned by this event territory are defeated.
    Eliminate(u32),
    /// Started when a named `timer` task expires.
    Timer(String),
    /// Started when the matching NPC leaves combat and resets.
    NpcReset(EventNpc),
    /// Started once when the world space initializes.
    Initialize,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NpcHpTrigger {
    pub npc: EventNpc,
    pub percent: f32,
}

/// A task and the time to wait after it before the next task runs (`next="time"`).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DungeonEventTask {
    pub action: DungeonEventAction,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wait_ms: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DungeonEventAction {
    Message(EventMessage),
    Abnormality(EventAbnormality),
    /// Spawns the NPCs of an event territory.
    Spawn(u32),
    /// Removes the NPCs of an event territory.
    Despawn(u32),
    KillNpc(EventNpc),
    ActionScript(EventActionScript),
    Flag(EventFlag),
    /// Starts a named timer that triggers matching `DungeonEventTrigger::Timer` groups.
    Timer(EventTimer),
    /// Enables or disables a group ID in this world space.
    EventState(EventStateToggle),
    /// Only waits (a leading `empty` task).
    Wait,
}

/// `huntingZoneId,templateId` of the NPCs a task acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventNpc {
    pub hunting_zone_id: u16,
    pub template_id: u32,
}

impl EventNpc {
    pub fn key(self) -> QuestNpc {
        QuestNpc {
            hunting_zone_id: self.hunting_zone_id,
            template_id: self.template_id,
        }
    }
}

/// A `message` task. Without `npc` every player of the space sees it center screen
/// (`S_DUNGEON_EVENT_MESSAGE` with the authored style); with `npc` it is that NPC's balloon.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventMessage {
    pub text: String,
    pub style: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub chat: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npc: Option<EventNpc>,
}

/// An `abnormality` task: begins (or with `remove`, ends) the abnormality on the matching NPCs,
/// or on every player of the space when `npc` is absent.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventAbnormality {
    pub id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npc: Option<EventNpc>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventActionScript {
    pub npc: EventNpc,
    pub script: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventFlag {
    pub name: String,
    pub value: i32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTimer {
    pub name: String,
    pub duration_ms: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventStateToggle {
    pub group_id: u32,
    pub enabled: bool,
}

/// The NPCs an event `spawn` or `despawn` task names through their territory.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTerritory {
    pub id: u32,
    pub npcs: Vec<EventTerritoryNpc>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTerritoryNpc {
    pub npc: EventNpc,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub heading: i16,
}

/// The loaded events, indexed for the runtime.
#[derive(Clone, Debug, Default)]
pub struct DungeonEvents {
    events: Vec<DungeonEvent>,
    by_zone: HashMap<i32, Vec<usize>>,
    territories: HashMap<u32, EventTerritory>,
}

impl DungeonEvents {
    /// Adds events and territories; an event replaces one of the same zone and trigger.
    pub fn extend(&mut self, events: Vec<DungeonEvent>, territories: Vec<EventTerritory>) {
        for event in events {
            let existing = self.by_zone.get(&event.zone_id).and_then(|indices| {
                indices
                    .iter()
                    .copied()
                    .find(|&index| self.events[index].trigger == event.trigger)
            });
            match existing {
                Some(index) => self.events[index] = event,
                None => {
                    self.by_zone
                        .entry(event.zone_id)
                        .or_default()
                        .push(self.events.len());
                    self.events.push(event);
                }
            }
        }
        for territory in territories {
            self.territories.insert(territory.id, territory);
        }
    }

    pub fn get(&self, index: usize) -> Option<&DungeonEvent> {
        self.events.get(index)
    }

    /// The events of a zone with their stable indices.
    pub fn in_zone(&self, zone_id: i32) -> impl Iterator<Item = (usize, &DungeonEvent)> {
        self.by_zone
            .get(&zone_id)
            .into_iter()
            .flatten()
            .map(|&index| (index, &self.events[index]))
    }

    pub fn has_zone(&self, zone_id: i32) -> bool {
        self.by_zone.contains_key(&zone_id)
    }

    pub fn territory(&self, id: u32) -> Option<&EventTerritory> {
        self.territories.get(&id)
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}
