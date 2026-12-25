// SPDX-License-Identifier: AGPL-3.0-only

//! Scripted zone events (`assets/world/events/dungeon`): the
//! message, invincibility, spawn and kill steps that NPC AI and NPC health thresholds start.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::QuestNpc;

/// How far the floor may lie above or below the vertical bounds of a territory, which often end
/// right on it. An emulator choice.
pub const FLOOR_DRIFT: f32 = 50.0;
/// Two places this far apart in height are on different storeys. An emulator choice.
const STOREY: f32 = 200.0;
/// How far outside its fence the client's map may show an NPC of a territory. An emulator choice:
/// the only ones outside stand 250 away, and the nearest of another territory more than 350.
const FENCE_DRIFT: f32 = 300.0;

mod missions;
pub use missions::{
    FieldMission, GuideChange, MissionBring, MissionGuide, MissionHealth, MissionPlace,
    MissionPoint, MissionPointToggle, MissionSchedule, NpcHealthLoss, NpcSkillOrder,
};

/// One event group of a zone (continent) and the tasks it runs in order.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DungeonEvent {
    pub zone_id: i32,
    pub trigger: DungeonEventTrigger,
    /// It ends when the NPC of its trigger fights (`stopWhenCombat`) or dies (`stopWhenDeath`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub ends_in_combat: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ends_on_death: bool,
    /// Whether the group may run again once it has run in a world space.
    #[serde(default, skip_serializing_if = "is_false")]
    pub repeat: bool,
    /// Chances of its alternatives (`EventTaskGroup@probability`), of which a start picks one.
    /// Without any, every task runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chances: Vec<f32>,
    pub tasks: Vec<DungeonEventTask>,
}

impl DungeonEvent {
    /// The alternative a `roll` from 0 to 1 picks.
    pub fn choose(&self, roll: f32) -> u16 {
        let mut reached = 0.0;
        let picked = self.chances.iter().position(|chance| {
            reached += chance;
            roll < reached
        });
        picked.unwrap_or(self.chances.len().saturating_sub(1)) as u16
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum DungeonEventTrigger {
    /// Started by an NPC AI work (`dungeonEventGroup`) with this group ID.
    Group(u32),
    /// Started when an NPC's HP falls to `percent` or below; 0 is its death.
    NpcHp(NpcHpTrigger),
    /// Started when a `flag` task sets this name to a non-zero value. Several names, divided
    /// by commas, all have to be set.
    Flag(String),
    /// Started when the last living NPC of this event territory dies.
    Eliminate(u32),
    /// Started when the last living NPC of these event territories dies, whatever the order
    /// (`eliminate` with several territories).
    EliminateAll(Vec<u32>),
    /// Started each time the last living NPC of this event territory dies
    /// (`eliminateRepeatly`).
    EliminateRepeatedly(u32),
    /// Started when a named timer passes a second.
    Timer(EventTimerPoint),
    /// Started when the matching NPC leaves combat and resets.
    NpcReset(EventNpc),
    /// Started once when the world space initializes.
    Initialize,
    /// Started when a player of the space reaches a quest task (`questProgress`).
    QuestProgress(QuestStep),
    /// Started when a living player enters the territory; with `quest`, only while that
    /// player is at the quest task. In a mission it may wait for an `npc` instead.
    EnterTerritory {
        territory: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        npc: Option<EventNpc>,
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
    /// Started when a stage of a part breaks (`npcPartBreak`).
    NpcPartBreak(EventNpcPart),
    /// Started when every player of the space is dead (`annihilated`).
    Annihilated,
    /// Started when the number of players inside the territory enters `min..=max`
    /// (`userCountInTerritory`).
    UserCountInTerritory { territory: u32, min: u32, max: u32 },
    /// Started when the number of players in the space becomes `value`
    /// (`userCountInDungeon`).
    UserCountInDungeon(u32),
    /// Started when so many seconds of a mission are left (`progressTimer`).
    MissionTimer(u32),
    /// Started when the progress of a mission reaches so many percent (`progress`).
    MissionProgress(u32),
    /// Started when the number of those who take part in a mission becomes one of
    /// `min..=max` (`userCountInEvent`).
    MissionMembers { min: u32, max: u32 },
    /// Started when the time of a mission is up (`beforeEndEvent`).
    MissionEnd,
    /// Started each time a player takes what an NPC of this interaction rule has to give, while
    /// the flag is set (`npcInteraction`).
    NpcInteraction { rule: u32, flag: String },
    /// Started each time players have taken the last that one of these NPCs had to give, while
    /// the flag is set (`npcDespawn`).
    NpcGone { npc: EventNpc, flag: String },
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
    /// The alternative it belongs to, of those of [`DungeonEvent::chances`].
    #[serde(default, skip_serializing_if = "is_first")]
    pub choice: u16,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wait_ms: u32,
    /// The next task waits until the last NPC of each of these territories has died
    /// (`next="complete"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wait_cleared: Vec<u32>,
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
    /// Starts, stops or sets a named timer (`DungeonEventTrigger::Timer`).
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
    /// Gives matching NPCs another AI (`npcAi`).
    NpcAi(EventNpcAi),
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
    /// Shows, hides or completes guides of a mission (`guide`).
    Guide(MissionGuide),
    /// Turns a way to earn points in a mission on or off (`point`).
    MissionPoint(MissionPointToggle),
    /// Adds to the progress of a mission, whose whole is 100,000 (`progress`).
    MissionProgress(i32),
    /// Sets the progress of a mission (`progress` with `change`).
    MissionProgressTo(i32),
    /// Takes a share of their HP from the matching NPCs (`changeHp`).
    LoseHealth(NpcHealthLoss),
    /// Lets an NPC of the scene let go of another one (`dynamicSpawn`).
    Bring(MissionBring),
    /// Lets the progress of a mission follow the lost health of an NPC from now on, or leaves it
    /// as it is (`progressType`).
    MissionHealth(MissionHealth),
    /// Where the map leads to a mission from now on (`changePos` of `start`).
    MissionStart(MissionPlace),
    /// The same with several places, for one at random: x, y, z and the heading.
    MissionStarts(Vec<[f32; 4]>),
    /// Where the dead of a mission get up from now on (`changePos` of `revive`).
    MissionRevive(MissionPlace),
    /// The same with several places, for one at random: x, y, z and the heading.
    MissionRevives(Vec<[f32; 4]>),
    /// Shows those who take part in a mission a line of the client's dialogue sheet
    /// (`eventDialog`).
    Dialog(i32),
    /// Lets the matching NPCs use a skill at once, whatever they do (`aiCombatWork`).
    NpcSkill(NpcSkillOrder),
    /// Shows a goal on the map with the trail to it (`guideOn`).
    Goal(EventGoal),
    /// Takes the goal with this ID away (`guideOff`).
    GoalOff(u32),
    /// Turns the cameras toward an NPC, or back (`lookAtNpc`).
    LookAt(EventLook),
    /// Gives an NPC other animations for standing and running (`changeNpcAnim`).
    NpcPose(EventNpcPose),
    /// Gives an NPC another of its bodies (`changeNpcCylinder`).
    NpcBody(EventNpcBody),
    /// Shows another background of the map (`visibleBG`).
    Background(u32),
    /// Plays a named scene of the map (`consoleEvent`).
    Scene(EventScene),
    /// Opens a stage of a breakable part, or closes it (`activeNpcPartBreak`).
    PartOpen(EventPartOpen),
    /// Breaks an open part (`npcPartBreak`).
    PartBreak(EventNpcPart),
    /// Only waits (a leading `empty` task).
    Wait,
}

/// A stage of a breakable part.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
pub struct EventNpcPart {
    pub npc: EventNpc,
    pub part: u32,
    pub stage: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct EventPartOpen {
    pub at: EventNpcPart,
    pub on: bool,
}

/// A goal; the client has its text, listed like the name of an NPC.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct EventGoal {
    pub id: u32,
    pub text: EventNpc,
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct EventLook {
    pub npc: EventNpc,
    pub on: bool,
    /// `followOnce`: a short look instead of one that lasts until it is turned off.
    #[serde(default, skip_serializing_if = "is_false")]
    pub once: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EventNpcPose {
    pub npc: EventNpc,
    pub idle: String,
    pub run: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct EventNpcBody {
    pub npc: EventNpc,
    pub cylinder: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EventScene {
    pub name: String,
    pub on: bool,
    /// `overlapConsoleEvent` of the dungeon: the scene joins those that play.
    #[serde(default, skip_serializing_if = "is_false")]
    pub overlap: bool,
}

/// The AI an `npcAi` step gives to NPCs; 0 is the one they begin with.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct EventNpcAi {
    pub npc: EventNpc,
    pub ai: u32,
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
/// or on every player of the space when `npc` is absent. A step of a mission reaches those who
/// take part.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventAbnormality {
    pub id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npc: Option<EventNpc>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub remove: bool,
    /// `aliveOnly`: dead players do not get it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub alive_only: bool,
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
    /// The timer without a name is the empty name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub action: EventTimerAction,
    /// Counts up (`direction="forward"`) or down from now on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<bool>,
    /// The second it is set to; without one it keeps what it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<i32>,
    /// The players do not see it (`timerUiOff`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EventTimerAction {
    Start,
    Stop,
    /// Sets the second and leaves it running or stopped.
    Change,
    /// Adds seconds, or takes them off.
    Add,
}

/// A second of a named timer (`timerName`, `value`).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTimerPoint {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub value: u32,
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
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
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
    /// Places its randomly placed NPCs take, one each (`RandomSpawn@fixedPos`); without any,
    /// they stand anywhere inside the fence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spots: Vec<[f32; 3]>,
    /// The dungeons in which its NPCs stand from the start, if events name the territory or
    /// wait for one of its NPCs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placed_in: Vec<i32>,
    /// The least distance between randomly placed NPCs (`randomPosMinDist`).
    #[serde(default, skip_serializing_if = "is_none_distance")]
    pub spacing: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<EventRoute>,
    /// Its randomly placed NPCs hang at any height within its bounds (`absoluteFenceZ`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub in_air: bool,
}

/// The way the NPC of a place walks, once and up to its end (`PatrolList` of the type `oneway`).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRoute {
    /// The place, counted from 0 in the order of the territory's `npcs`.
    pub place: u16,
    pub points: Vec<[f32; 3]>,
}

impl EventTerritory {
    /// The way of the NPC of `place`; none for one that stays.
    pub fn route(&self, place: &EventTerritoryNpc) -> &[[f32; 3]] {
        let at = self.npcs.iter().position(|row| row == place);
        let mut routes = self.routes.iter();
        let own = routes.find(|route| Some(usize::from(route.place)) == at);
        own.map_or(&[], |route| &route.points)
    }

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

    /// The place in `rows` that a `roll` from 0 to 1 draws; `None` where nobody is drawn.
    pub fn draw(rows: &[&EventTerritoryNpc], roll: f32) -> Option<usize> {
        let mut sum = 0.0;
        rows.iter().position(|row| {
            sum += row.chance.unwrap_or(0.0);
            roll < sum
        })
    }

    /// Whether a placed NPC is the one of `row`: the same template within `distance` of its
    /// place, or anywhere inside the fence if that place is random. The client's map has whole
    /// heights, so one that stands on the lower bound may lie just below it.
    pub fn stands_at(
        &self,
        row: &EventTerritoryNpc,
        npc: QuestNpc,
        xyz: [f32; 3],
        distance: f32,
    ) -> bool {
        row.npc.key() == npc
            && ((row.x - xyz[0]).hypot(row.y - xyz[1]) <= distance
                && (row.z - xyz[2]).abs() <= STOREY
                || (row.random || row.formation) && self.is_level(xyz) && self.surrounds(xyz))
    }

    /// Whether an NPC of the client's map is one of this territory's: it stands at a place of
    /// its kind, or right beside the fence.
    pub fn owns(&self, npc: QuestNpc, xyz: [f32; 3]) -> bool {
        self.npcs.iter().any(|row| {
            self.stands_at(row, npc, xyz, 100.0)
                || (row.random || row.formation)
                    && row.npc.key() == npc
                    && self.is_level(xyz)
                    && crate::territory::fence_distance(&self.fence, xyz) <= FENCE_DRIFT
        })
    }

    /// Whether `xyz` lies inside the fence and its vertical bounds.
    pub fn contains(&self, xyz: [f32; 3]) -> bool {
        (self.min_z..=self.max_z).contains(&xyz[2]) && self.surrounds(xyz)
    }

    fn surrounds(&self, xyz: [f32; 3]) -> bool {
        self.fence.len() >= 3
            && crate::territory::fence_contains(self.fence.iter().map(|[x, y]| (*x, *y)), xyz)
    }

    /// Whether `xyz` is on the floor of the territory, give or take [`FLOOR_DRIFT`].
    fn is_level(&self, xyz: [f32; 3]) -> bool {
        (self.min_z - FLOOR_DRIFT..=self.max_z + FLOOR_DRIFT).contains(&xyz[2])
    }
}

/// One place of a territory (`Npc`), of the territory itself or of a `Party` in it. A spawn step
/// fills every place: no party is chosen over another, and all members come at once.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTerritoryNpc {
    pub npc: EventNpc,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    #[serde(default)]
    pub heading: i16,
    /// How many of it live at once (`spawnCount`).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub count: u16,
    /// Stands at a random place of the territory (`randomPos`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub random: bool,
    /// Its party (`Party@id`), unique in its hunting zone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party: Option<u32>,
    /// The party comes to a random place of the territory in formation
    /// (`randomFormationSpawn`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub formation: bool,
    /// The chance that it is the one NPC that stands in a territory which draws
    /// (`randomSpawnProb`); what the chances leave to one is that nobody does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chance: Option<f32>,
    /// The rule by which players take what it has to give in passing (`interactionRuleId`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub interaction: u32,
    /// The way it flies (`flyMoveSequenceId`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub flight: u32,
    /// When it comes back after its death; without it, only another spawn step brings it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub respawn: Option<EventRespawn>,
}

impl EventTerritoryNpc {
    pub fn xyz(&self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

/// `respawnTime` and `respawnRandomTime`, or those of the party.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EventRespawn {
    pub after_ms: u32,
    /// The time varies by up to this much either way.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub spread_ms: u32,
    /// The whole party comes back once its last member is dead (`partySpawn`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub party: bool,
}

impl EventRespawn {
    /// The time until the respawn for a `roll` from 0 to 1.
    pub fn delay_ms(self, roll: f64) -> u64 {
        let spread = f64::from(self.spread_ms);
        let ms = f64::from(self.after_ms) - spread + 2.0 * spread * roll;
        ms.max(0.0) as u64
    }
}

/// The loaded events, indexed for the runtime.
#[derive(Clone, Debug, Default)]
pub struct DungeonEvents {
    events: Vec<DungeonEvent>,
    by_zone: HashMap<i32, Vec<usize>>,
    territories: HashMap<u32, EventTerritory>,
    /// Territories by the dungeons of [`EventTerritory::placed_in`].
    placed: HashMap<i32, Vec<u32>>,
    /// The missions, whose events are in `events` but in no zone: they run only with theirs.
    missions: Vec<FieldMission>,
    by_mission: Vec<std::ops::Range<usize>>,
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
            for &zone in &territory.placed_in {
                self.placed.entry(zone).or_default().push(territory.id);
            }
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

    /// The zones of [`Self::has_zone`].
    pub fn zones(&self) -> impl Iterator<Item = i32> {
        let placed = self.placed.keys();
        let placed = placed.filter(|zone| !self.by_zone.contains_key(zone));
        self.by_zone.keys().chain(placed).copied()
    }

    /// Whether the zone is a dungeon with events, or with NPCs that stand there from the start.
    pub fn has_zone(&self, zone_id: i32) -> bool {
        self.by_zone.contains_key(&zone_id) || self.placed.contains_key(&zone_id)
    }

    pub fn territory(&self, id: u32) -> Option<&EventTerritory> {
        self.territories.get(&id)
    }

    /// The territories in which `npc` has a place.
    pub fn territories_of(&self, npc: QuestNpc) -> impl Iterator<Item = u32> {
        let all = self.territories.values();
        let its = all.filter(move |one| one.npcs.iter().any(|row| row.npc.key() == npc));
        its.map(|territory| territory.id)
    }

    /// Every place authored for NPCs of these hunting zones, and the spots of their territories:
    /// points known to have ground.
    pub fn authored_places(&self, hunting_zones: &[u16]) -> impl Iterator<Item = [f32; 3]> {
        self.territories.values().flat_map(move |territory| {
            let own =
                move |row: &&EventTerritoryNpc| hunting_zones.contains(&row.npc.hunting_zone_id);
            let spots = territory.npcs.iter().any(|row| own(&row));
            let spots = spots.then_some(territory.spots.iter().copied());
            let places = territory.npcs.iter().filter(own).map(|row| row.xyz());
            let placed = places.filter(|[x, y, _]| (*x, *y) != (0.0, 0.0));
            placed.chain(spots.into_iter().flatten())
        })
    }

    /// The territories of `zone` whose NPCs stand there from the start.
    pub fn placed_territories(&self, zone: i32) -> &[u32] {
        self.placed.get(&zone).map_or(&[], Vec::as_slice)
    }

    /// Everybody who stands in a dungeon from the start, with the dungeon.
    pub fn standing_npcs(&self) -> impl Iterator<Item = (i32, QuestNpc)> {
        self.placed.iter().flat_map(move |(&zone, territories)| {
            let territories = territories.iter().filter_map(|&id| self.territory(id));
            let rows = territories.flat_map(|territory| &territory.npcs);
            rows.map(move |row| (zone, row.npc.key()))
        })
    }

    /// The territories of `zone` whose NPCs only its spawn steps bring.
    pub fn event_only_territories(&self, zone: i32) -> Vec<&EventTerritory> {
        let mut seen = std::collections::HashSet::new();
        self.in_zone(zone)
            .flat_map(|(_, event)| &event.tasks)
            .filter_map(|task| match task.action {
                DungeonEventAction::Spawn(id) if seen.insert(id) => self.territories.get(&id),
                _ => None,
            })
            .filter(|territory| territory.event_only)
            .collect()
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
        let npcs_of = |territory: u32| {
            let rows = self.territory(territory).into_iter();
            let rows = rows.flat_map(|territory| territory.npcs_of(hunting_zones));
            rows.map(|row| row.npc.key())
        };
        let mut brought: HashSet<u32> = self.placed_territories(zone).iter().copied().collect();
        met.extend(brought.iter().flat_map(|&territory| npcs_of(territory)));
        let mut named = HashSet::new();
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
                    DungeonEventTrigger::Eliminate(territory)
                    | DungeonEventTrigger::EliminateRepeatedly(territory) => {
                        brought.contains(territory)
                    }
                    DungeonEventTrigger::EliminateAll(territories) => {
                        territories.iter().all(|it| brought.contains(it))
                    }
                    DungeonEventTrigger::Flag(names) => {
                        names.split(',').all(|name| named.contains(name.trim()))
                    }
                    DungeonEventTrigger::Timer(point) => named.contains(point.name.trim()),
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
                        met.extend(npcs_of(*territory));
                    }
                    DungeonEventAction::Flag(EventFlag { name, value }) if *value != 0 => {
                        named.insert(name.trim());
                    }
                    DungeonEventAction::Timer(EventTimer { name, action, .. })
                        if *action != EventTimerAction::Stop =>
                    {
                        named.insert(name.trim());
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

fn is_first(value: &u16) -> bool {
    *value == 0
}

fn is_none_distance(value: &f32) -> bool {
    *value == 0.0
}

fn one() -> u16 {
    1
}

fn is_one(value: &u16) -> bool {
    *value == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_npc_just_below_its_territory_belongs_to_it() {
        let territory: EventTerritory = serde_json::from_str(
            r#"{"id": 1, "minZ": 2482.8127, "maxZ": 2738.9,
                "fence": [[0.0, 0.0], [900.0, 0.0], [900.0, 900.0], [0.0, 900.0]],
                "npcs": [
                    {"npc": {"huntingZoneId": 2, "templateId": 7}, "x": 0.0, "y": 0.0, "z": 0.0,
                        "random": true},
                    {"npc": {"huntingZoneId": 2, "templateId": 8}, "x": 400.0, "y": 400.0,
                        "z": 2490.0}]}"#,
        )
        .unwrap();
        let npc = |template_id| QuestNpc {
            hunting_zone_id: 2,
            template_id,
        };
        let floor = [400.0, 400.0, 2482.0];
        assert!(territory.stands_at(&territory.npcs[0], npc(7), floor, 50.0));
        // Players still have to be inside.
        assert!(!territory.contains(floor));
        for (template, xyz, owned) in [
            (7, floor, true),
            (7, [-250.0, 400.0, 2482.0], true),
            (7, [-350.0, 400.0, 2482.0], false),
            (7, [400.0, 400.0, 2400.0], false),
            (8, floor, true),
            (8, [600.0, 400.0, 2482.0], false),
            // The storey above.
            (8, [400.0, 400.0, 2890.0], false),
            (9, floor, false),
        ] {
            assert_eq!(
                territory.owns(npc(template), xyz),
                owned,
                "{template} {xyz:?}"
            );
        }
    }

    #[test]
    #[ignore = "requires a local GF catalog"]
    fn no_monster_of_the_client_map_stands_beside_its_filled_territory() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/game_data")
        });
        let mut catalog = crate::RuntimeCatalog::load(&path).unwrap();
        catalog.load_embedded_world_content().unwrap();
        let events = catalog.combat.dungeon_events();
        let (mut taken_over, mut doubles) = (0, Vec::<String>::new());
        for &zone in events.placed.keys() {
            let standing: Vec<_> = catalog.combat.standing_spawns(zone).collect();
            taken_over += catalog.combat.spawns(zone).len() - standing.len();
            for id in events.placed_territories(zone) {
                let territory = events.territory(*id).unwrap();
                let (low, high) = (territory.min_z - 5.0, territory.max_z + 5.0);
                for row in &territory.npcs {
                    doubles.extend(
                        standing
                            .iter()
                            .filter(|spawn| {
                                let [x, y, z] = spawn.xyz;
                                spawn.npc == row.npc.key()
                                    && if row.random || row.formation {
                                        let fence = territory.fence.iter().map(|[x, y]| (*x, *y));
                                        (low..=high).contains(&z)
                                            && crate::territory::fence_contains(fence, spawn.xyz)
                                    } else {
                                        (row.x - x).hypot(row.y - y) <= 100.0
                                            && (row.z - z).abs() <= 100.0
                                    }
                            })
                            .map(|spawn| {
                                format!("{zone}: {} {:?}", spawn.npc.template_id, spawn.xyz)
                            }),
                    );
                }
            }
        }
        println!("{taken_over} of the client's map come with their territories");
        assert!(doubles.is_empty(), "{doubles:?}");
        assert!(taken_over > 1_000);
        // Dark Imps, 250 outside their fence, and Lokian Darkweavers that events bring.
        for (zone, template) in [(3001, 2001), (3002, 12)] {
            let key = QuestNpc {
                hunting_zone_id: zone as u16,
                template_id: template,
            };
            assert!(
                !catalog
                    .combat
                    .standing_spawns(zone)
                    .any(|spawn| spawn.npc == key)
            );
        }
    }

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
        let mut events = DungeonEvents::default();
        let spawn = |trigger: &str, territory: u32, flag: &str| -> DungeonEvent {
            serde_json::from_str(&format!(
                r#"{{"zoneId": 9047, "trigger": {trigger}, "tasks": [
                    {{"action": {{"spawn": {territory}}}}},
                    {{"action": {{"flag": {{"name": "{flag}", "value": 1}}}}}}]}}"#
            ))
            .unwrap()
        };
        let territory = |id: u32, more: &str| -> EventTerritory {
            serde_json::from_str(&format!(
                r#"{{"id": {id}{more}, "npcs": [{{"npc": {{"huntingZoneId": 447,
                    "templateId": {id}}}, "x": 0.0, "y": 0.0, "z": 0.0}}]}}"#
            ))
            .unwrap()
        };
        // Talking to 200 brings 1. The deaths of 1 and of 4, which stands there anyway, bring 2.
        // Two flags together bring the boss 3; nobody sets "never", so 5 stays away.
        let talk = r#"{"talkNpc": {"huntingZoneId": 447, "templateId": 200}}"#;
        let chain = vec![
            spawn(r#"{"flag": "won, begun"}"#, 3, "over"),
            spawn(r#"{"eliminateAll": [1, 4]}"#, 2, "won"),
            spawn(talk, 1, "begun"),
            spawn(r#"{"flag": "won,never"}"#, 5, "x"),
        ];
        let mut territories: Vec<_> = [1, 2, 3, 5].map(|id| territory(id, "")).into();
        territories.push(territory(4, r#", "placedIn": [9047]"#));
        events.extend(chain, territories);
        let met = |placed: &[u32]| {
            let placed = placed.iter().map(|&template_id| QuestNpc {
                hunting_zone_id: 447,
                template_id,
            });
            let met = events.npcs_met(9047, &[447], placed.collect());
            let mut met: Vec<u32> = met.iter().map(|npc| npc.template_id).collect();
            met.sort_unstable();
            met
        };
        assert_eq!(met(&[200]), [1, 2, 3, 4, 200]);
        assert_eq!(met(&[]), [4], "nobody to talk to");
        assert_eq!(met(&[7]), [4, 7]);
    }

    #[test]
    fn respawn_times_vary_around_the_middle_and_never_go_below_zero() {
        let respawn = |after_ms, spread_ms| EventRespawn {
            after_ms,
            spread_ms,
            party: false,
        };
        let steady = respawn(90_000, 0);
        assert_eq!(
            (steady.delay_ms(0.0), steady.delay_ms(0.9)),
            (90_000, 90_000)
        );
        let varied = respawn(10_000, 5_000);
        let times = [0.0, 0.5, 1.0].map(|roll| varied.delay_ms(roll));
        assert_eq!(times, [5_000, 10_000, 15_000]);
        assert_eq!(respawn(1_000, 5_000).delay_ms(0.0), 0);
    }

    #[test]
    fn a_roll_picks_an_alternative_by_its_chance() {
        let event = |chances: &str| -> DungeonEvent {
            serde_json::from_str(&format!(
                r#"{{"zoneId":1,"trigger":"initialize","tasks":[],"chances":{chances}}}"#
            ))
            .unwrap()
        };
        let three = event("[0.33, 0.33, 0.34]");
        let picks = [0.0, 0.32, 0.34, 0.65, 0.67, 0.999].map(|roll| three.choose(roll));
        assert_eq!(picks, [0, 0, 1, 1, 2, 2]);
        // Chances that do not add up to one leave the rest to the last.
        assert_eq!(event("[0.2, 0.2]").choose(0.9), 1);
        assert_eq!(event("[]").choose(0.9), 0);
    }
}
