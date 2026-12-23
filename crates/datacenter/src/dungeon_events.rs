// SPDX-License-Identifier: AGPL-3.0-only

//! Scripted zone events (`assets/world/events/dungeon`): the
//! message, invincibility, spawn and kill steps that NPC AI and NPC health thresholds start.

use std::collections::{HashMap, HashSet};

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
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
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
    /// Started when a player of the space reaches a quest task (`questProgress`).
    QuestProgress(QuestStep),
    /// Started when a living player enters the territory; with `quest`, only while that
    /// player is at the quest task.
    EnterTerritory {
        territory: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        quest: Option<QuestStep>,
    },
    /// Started when a player leaves the territory.
    LeaveTerritory(u32),
    /// Started when a matching NPC enters combat or caution (`npcState`).
    NpcState { npc: EventNpc, state: EventNpcState },
    /// Started when a named kill counter (`killCount` task) reaches `value`.
    KillCount { name: String, value: u32 },
    /// Started when a player opens a conversation with a matching NPC (`talkNpc`).
    TalkNpc(EventNpc),
    /// Started when a player finishes using a work object of this template (`workObject`).
    WorkObject(u32),
    /// Started when every player of the space is dead (`annihilated`).
    Annihilated,
    /// Started when the number of players inside the territory enters `min..=max`
    /// (`userCountInTerritory`).
    UserCountInTerritory { territory: u32, min: u32, max: u32 },
    /// Started when the number of players in the space becomes `value`
    /// (`userCountInDungeon`).
    UserCountInDungeon(u32),
    /// Started when a named event gauge comes to satisfy the comparison (`eventGage`).
    EventGauge {
        name: String,
        compare: GaugeCompare,
        value: i32,
    },
}

/// The name an event gauge is kept under: AI expressions lose their whitespace, so gauges
/// are matched without it.
pub fn gauge_key(name: &str) -> String {
    name.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// How an `eventGage` group compares its gauge with its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GaugeCompare {
    Equal,
    Greater,
    Less,
}

impl GaugeCompare {
    pub fn holds(self, gauge: i32, value: i32) -> bool {
        match self {
            Self::Equal => gauge == value,
            Self::Greater => gauge > value,
            Self::Less => gauge < value,
        }
    }
}

/// What an `eventGage` task does to its gauge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GaugeAction {
    /// Creates the gauge at zero with its maximum.
    Start,
    /// Sets the value.
    Change,
    /// Adds the value, up to the maximum.
    Plus,
    /// Subtracts the value, down to zero.
    Minus,
}

/// An `eventGage` task. With `ui` the players of the space see the gauge
/// (`S_DUNGEON_EVENT_GAGE`) under the authored text.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventGaugeChange {
    pub name: String,
    pub action: GaugeAction,
    #[serde(default)]
    pub value: i32,
    /// `maxValue` of a start task (100 when absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ui: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

/// A quest and one of its tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestStep {
    pub quest: i32,
    pub task: i32,
}

/// NPC states an `npcState` group waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EventNpcState {
    Caution,
    Combat,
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
    /// Kills the living NPCs an event territory spawned, optionally of one template.
    KillInTerritory(EventTerritoryKill),
    /// Starts or stops a named kill counter (`killCount`).
    KillCount(EventKillCount),
    /// Turns the AI of NPCs on or off (`turnAi`): an NPC without AI neither notices nor
    /// attacks anyone.
    TurnAi(EventTurnAi),
    /// Plays a movie for every player of the space (`playMovie`).
    PlayMovie(u32),
    /// Credits the dungeon-event task of a quest for every player of the space
    /// (`updateQuest`).
    UpdateQuest(QuestStep),
    /// Changes a named event gauge (`eventGage`).
    EventGauge(EventGaugeChange),
    /// Switches the AI of matching NPCs to another pattern list (`changePatternList`).
    ChangePatternList(EventPatternList),
    /// Turns a territory's abnormality on or off (`turnAbnormalityTerritory`): while on,
    /// players inside it carry the territory's `Attribute@abnormality`.
    AbnormalityTerritory(EventTerritoryToggle),
    /// Sets or releases the territory's camera zoom (`cameraSet`, `S_DUNGEON_CAMERA_SET`).
    CameraSet(EventTerritoryToggle),
    /// Starts or stops an event sound (`soundOn`, `soundOff`, `S_PLAY_EVENT_SOUND`).
    Sound(EventSound),
    /// Opens the door with this ID (`dynamicGeo`).
    DynamicGeo(u32),
    /// Calls the shuttle with this ID (`Shuttle` with `action="move"`).
    Shuttle(u32),
    /// Moves the players of the space (`setPos` with a position, same zone; `teleport` to
    /// another continent).
    MovePlayers(EventMove),
    /// Only waits (a leading `empty` task).
    Wait,
}

/// Where a `setPos` or `teleport` step sends the players; `zone` is absent for the space's
/// own zone.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventMove {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<i32>,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub heading: i16,
    /// `aliveOnly`: dead players stay.
    #[serde(default, skip_serializing_if = "is_false")]
    pub alive_only: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTerritoryToggle {
    pub territory: u32,
    pub on: bool,
}

/// An event sound: `kind` 0 is background music, 1 a sound effect and 2 additional music.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventSound {
    pub id: u32,
    pub kind: u32,
    pub on: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventPatternList {
    pub npc: EventNpc,
    pub list: u32,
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

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTerritoryKill {
    pub territory: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventKillCount {
    /// Counter name; the unnamed counter is the empty name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// `false` stops counting.
    pub start: bool,
    /// NPCs whose deaths count; empty counts every NPC of the space.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub npcs: Vec<EventNpc>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTurnAi {
    /// The event territory whose spawned NPCs change.
    pub territory: u32,
    /// Only NPCs of this template, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_id: Option<u32>,
    pub on: bool,
}

/// The NPCs an event `spawn` or `despawn` task names through their territory, and the fence a
/// territory trigger watches.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTerritory {
    pub id: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub npcs: Vec<EventTerritoryNpc>,
    /// Ground outline (`Fence` x, y), when a territory trigger needs it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fence: Vec<[f32; 2]>,
    #[serde(default)]
    pub min_z: f32,
    #[serde(default)]
    pub max_z: f32,
    /// `Territory@type != "normal"` (e.g. `"quest"`): spawned only by dungeon events, never
    /// pre-spawned statically when a zone space initializes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub event_only: bool,
    /// `Attribute@abnormality`: what a `turnAbnormalityTerritory` step gives players inside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abnormality: Option<u32>,
    /// `DungeonTrigger@cameraCurrentZoom` and `cameraMaxZoom`, for `cameraSet`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<[u32; 2]>,
}

impl EventTerritory {
    /// The NPCs it has in a dungeon with these `hunting_zones`. Dungeons of several difficulties
    /// share a territory, each with NPCs of its own. If none belongs there, they are those of
    /// the first one listed.
    pub fn npcs_of(&self, hunting_zones: &[u16]) -> impl Iterator<Item = &EventTerritoryNpc> {
        let own = move |row: &EventTerritoryNpc| hunting_zones.contains(&row.npc.hunting_zone_id);
        let known = self.npcs.iter().any(own);
        let first = self.npcs.first().map(|row| row.npc.hunting_zone_id);
        self.npcs.iter().filter(move |row| {
            if known {
                own(row)
            } else {
                Some(row.npc.hunting_zone_id) == first
            }
        })
    }

    /// Whether `xyz` lies inside the fence and its vertical bounds.
    pub fn contains(&self, xyz: [f32; 3]) -> bool {
        self.fence.len() >= 3
            && (self.min_z..=self.max_z).contains(&xyz[2])
            && crate::territory::fence_contains(self.fence.iter().map(|[x, y]| (*x, *y)), xyz)
    }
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
    /// Adds events and territories. An event replaces one of the same zone and trigger that an
    /// earlier call added, once; events of one call that share a trigger all stay grouped.
    pub fn extend(&mut self, events: Vec<DungeonEvent>, territories: Vec<EventTerritory>) {
        let earlier = self.events.len();
        let mut replaced = HashSet::new();
        for event in events {
            let existing = self.by_zone.get(&event.zone_id).and_then(|indices| {
                indices.iter().copied().find(|&index| {
                    index < earlier
                        && !replaced.contains(&index)
                        && self.events[index].trigger == event.trigger
                })
            });
            if let Some(index) = existing {
                replaced.insert(index);
            }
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

    /// NPC placements belonging to `event_only` territories spawned by dungeon events in `zone`.
    pub fn event_only_npcs(&self, zone: i32) -> Vec<EventTerritoryNpc> {
        let mut seen = HashSet::new();
        let mut npcs = Vec::new();
        for (_, event) in self.in_zone(zone) {
            for task in &event.tasks {
                if let DungeonEventAction::Spawn(territory) = task.action
                    && seen.insert(territory)
                    && let Some(row) = self.territories.get(&territory)
                    && row.event_only
                {
                    npcs.extend_from_slice(&row.npcs);
                }
            }
        }
        npcs
    }

    /// The NPCs players can meet in `zone`, given those `placed` there: also all that events
    /// bring, as far as something can start them. Quests start none, since not everybody has
    /// them.
    pub fn npcs_met(
        &self,
        zone: i32,
        hunting_zones: &[u16],
        placed: HashSet<QuestNpc>,
    ) -> HashSet<QuestNpc> {
        let mut met = placed;
        let (mut brought, mut named) = (HashSet::new(), HashSet::new());
        let mut asleep: Vec<&DungeonEvent> = self.in_zone(zone).map(|(_, event)| event).collect();
        loop {
            let (started, rest): (Vec<_>, Vec<_>) =
                asleep.into_iter().partition(|event| match &event.trigger {
                    DungeonEventTrigger::NpcHp(NpcHpTrigger { npc, .. })
                    | DungeonEventTrigger::NpcReset(npc)
                    | DungeonEventTrigger::NpcState { npc, .. }
                    | DungeonEventTrigger::TalkNpc(npc) => met.contains(&npc.key()),
                    DungeonEventTrigger::Group(_) | DungeonEventTrigger::KillCount { .. } => {
                        !met.is_empty()
                    }
                    DungeonEventTrigger::Eliminate(territory) => brought.contains(territory),
                    DungeonEventTrigger::Flag(name) | DungeonEventTrigger::Timer(name) => {
                        named.contains(name.as_str())
                    }
                    DungeonEventTrigger::QuestProgress(_)
                    | DungeonEventTrigger::EnterTerritory { quest: Some(_), .. } => false,
                    _ => true,
                });
            if started.is_empty() {
                return met;
            }
            for task in started.iter().flat_map(|event| &event.tasks) {
                match &task.action {
                    DungeonEventAction::Spawn(territory) => {
                        brought.insert(*territory);
                        let npcs = self.territory(*territory).into_iter();
                        let npcs = npcs.flat_map(|territory| territory.npcs_of(hunting_zones));
                        met.extend(npcs.map(|row| row.npc.key()));
                    }
                    DungeonEventAction::Flag(EventFlag { name, .. })
                    | DungeonEventAction::Timer(EventTimer { name, .. }) => {
                        named.insert(name.as_str());
                    }
                    _ => {}
                }
            }
            asleep = rest;
        }
    }

    /// The fenced territories some trigger of `zone_id` watches.
    pub fn watched_territories(&self, zone_id: i32) -> impl Iterator<Item = &EventTerritory> {
        let mut ids: Vec<u32> = self
            .in_zone(zone_id)
            .flat_map(|(_, event)| {
                let trigger = match event.trigger {
                    DungeonEventTrigger::EnterTerritory { territory, .. }
                    | DungeonEventTrigger::LeaveTerritory(territory)
                    | DungeonEventTrigger::UserCountInTerritory { territory, .. } => {
                        Some(territory)
                    }
                    _ => None,
                };
                let steps = event.tasks.iter().filter_map(|task| match task.action {
                    DungeonEventAction::AbnormalityTerritory(toggle) => Some(toggle.territory),
                    _ => None,
                });
                trigger.into_iter().chain(steps)
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids.into_iter()
            .filter_map(|id| self.territories.get(&id))
            .filter(|territory| territory.fence.len() >= 3)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_territory_has_the_npcs_of_the_difficulty() {
        let row = |hunting_zone_id| {
            format!(
                r#"{{"npc":{{"huntingZoneId":{hunting_zone_id},"templateId":109}},
                     "x":0.0,"y":0.0,"z":0.0,"heading":0}}"#
            )
        };
        let rows = [454, 754, 3011].map(row).join(",");
        let territory: EventTerritory =
            serde_json::from_str(&format!(r#"{{"id":1,"npcs":[{rows}]}}"#)).unwrap();
        let of = |zones: &[u16]| -> Vec<u16> {
            let npcs = territory.npcs_of(zones);
            npcs.map(|row| row.npc.hunting_zone_id).collect()
        };
        assert_eq!(of(&[754, 9]), [754]);
        assert_eq!(of(&[9]), [454], "never two at once");
        assert_eq!(of(&[]), [454]);
    }

    #[test]
    fn only_events_that_something_starts_bring_npcs() {
        let npc = |template| EventNpc {
            hunting_zone_id: 447,
            template_id: template,
        };
        let spawn = |trigger, territory, flag: &str| DungeonEvent {
            zone_id: 9047,
            trigger,
            repeat: false,
            tasks: [
                DungeonEventAction::Spawn(territory),
                DungeonEventAction::Flag(EventFlag {
                    name: flag.into(),
                    value: 1,
                }),
            ]
            .map(|action| DungeonEventTask { action, wait_ms: 0 })
            .into(),
        };
        let territory = |id| EventTerritory {
            id,
            npcs: vec![EventTerritoryNpc {
                npc: npc(id),
                x: 0.0,
                y: 0.0,
                z: 0.0,
                heading: 0,
            }],
            fence: Vec::new(),
            min_z: 0.0,
            max_z: 0.0,
            event_only: true,
            abnormality: None,
            camera: None,
        };
        // Talking to 200 brings 1, whose death brings 2, whose flag brings the boss 3.
        let chain = vec![
            spawn(DungeonEventTrigger::Flag("won".into()), 3, "over"),
            spawn(DungeonEventTrigger::Eliminate(1), 2, "won"),
            spawn(DungeonEventTrigger::TalkNpc(npc(200)), 1, "begun"),
        ];
        let mut events = DungeonEvents::default();
        events.extend(chain, [1, 2, 3].map(territory).into());
        let met = |placed: &[u32]| {
            let placed = placed.iter().map(|&template| npc(template).key());
            let met = events.npcs_met(9047, &[447], placed.collect());
            let mut met: Vec<u32> = met.iter().map(|npc| npc.template_id).collect();
            met.sort_unstable();
            met
        };
        assert_eq!(met(&[200]), [1, 2, 3, 200]);
        assert!(met(&[]).is_empty(), "nobody to talk to");
        assert_eq!(met(&[7]), [7]);
    }
}
