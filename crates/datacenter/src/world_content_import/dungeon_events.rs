// SPDX-License-Identifier: AGPL-3.0-only

//! Imports the scripted zone events (`DungeonData_<zone>.xml`) that NPC AI works and NPC
//! health thresholds start, and the territories their spawn steps name.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use roxmltree::Node;
use serde_json::{Value, json};

use super::{children, files, integer, number, packed_heading, xml, xml_text};
use crate::{
    DungeonEvent, DungeonEventAction, DungeonEventTask, DungeonEventTrigger, EventAbnormality,
    EventActionScript, EventFlag, EventGaugeChange, EventKillCount, EventMessage, EventNpc,
    EventNpcState, EventStateToggle, EventTerritoryKill, EventTimer, EventTurnAi, GaugeAction,
    GaugeCompare, NpcHpTrigger, QuestNpc, QuestStep, RuntimeCatalog,
    runtime_extraction::read_position,
};

/// Most copies of one territory row an event spawns.
const MAX_SPAWN_COUNT: i32 = 16;

#[derive(Default, serde::Serialize)]
pub struct EventReport {
    pub events: usize,
    pub tasks: usize,
    pub territories: usize,
    /// Task types skipped because the emulator does not model them, with their count.
    pub unsupported_tasks: BTreeMap<String, usize>,
    /// Group types skipped because the emulator does not model their trigger.
    pub unsupported_triggers: BTreeMap<String, usize>,
    /// `questProgress` events left out because a hand-authored instance stage plays them.
    pub authored_quest_events: usize,
}

/// The quest and task an `Event` row names, if any.
fn quest_step(event: Option<Node<'_, '_>>) -> Option<QuestStep> {
    let event = event?;
    let quest = integer(event, "questId");
    let task = integer(event, "taskId");
    (quest > 0 && task > 0).then_some(QuestStep { quest, task })
}

/// `huntingZoneId,territoryId` of a territory trigger.
fn trigger_territory(text: Option<&str>) -> Option<u32> {
    let (_, id) = text?.split_once(',')?;
    id.trim().parse().ok().filter(|id| *id > 0)
}

/// Imports the events of every zone. `authored_quests` are quests whose instance stages are
/// hand-authored in the world corrections; their `questProgress` events would play twice.
pub(super) fn import(
    directory: &Path,
    catalog: &RuntimeCatalog,
    authored_quests: &BTreeSet<i32>,
    ai_fences: &BTreeSet<u32>,
    report: &mut EventReport,
) -> io::Result<(Vec<Value>, Vec<Value>)> {
    let mut events = Vec::new();
    let mut territory_ids = BTreeSet::new();
    // Fences NPC AI tests (`IsNpcInTerritory`) besides the ones triggers watch.
    let mut fenced = ai_fences.clone();
    for (zone, path) in files(directory, "DungeonData_")? {
        let text = xml_text(&path)?;
        let doc = xml(&text, &path)?;
        for group in doc
            .root_element()
            .descendants()
            .filter(|row| row.has_tag_name("EventGroup"))
        {
            let mut triggers = Vec::new();
            if let Ok(id) = u32::try_from(integer(group, "id"))
                && id > 0
            {
                triggers.push(DungeonEventTrigger::Group(id));
            }
            let first_event = children(group, "Event").next();
            let kind = group
                .attribute("type")
                .unwrap_or_default()
                .to_ascii_lowercase();
            match kind.as_str() {
                "questprogress" => {
                    if let Some(step) = quest_step(first_event) {
                        if authored_quests.contains(&step.quest) {
                            report.authored_quest_events += 1;
                            continue;
                        }
                        triggers.push(DungeonEventTrigger::QuestProgress(step));
                    }
                }
                "enterterritory" => {
                    if let Some(territory) = trigger_territory(group.attribute("uniqueId")) {
                        fenced.insert(territory);
                        triggers.push(DungeonEventTrigger::EnterTerritory {
                            territory,
                            quest: quest_step(first_event),
                        });
                    }
                }
                "leaveterritory" => {
                    if let Some(territory) = trigger_territory(group.attribute("uniqueId")) {
                        fenced.insert(territory);
                        triggers.push(DungeonEventTrigger::LeaveTerritory(territory));
                    }
                }
                "npcstate" => {
                    let state = match group
                        .attribute("value")
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "combat" => Some(EventNpcState::Combat),
                        "caution" => Some(EventNpcState::Caution),
                        _ => None,
                    };
                    if let (Some(npc), Some(state)) =
                        (event_npc(group.attribute("uniqueId")), state)
                    {
                        triggers.push(DungeonEventTrigger::NpcState { npc, state });
                    }
                }
                "killcount" => {
                    if let Ok(value) = u32::try_from(integer(group, "value")) {
                        triggers.push(DungeonEventTrigger::KillCount {
                            name: group
                                .attribute("killCountName")
                                .unwrap_or_default()
                                .to_owned(),
                            value,
                        });
                    }
                }
                "npchp" => {
                    if let (Some(npc), Some(percent)) = (
                        event_npc(group.attribute("uniqueId")),
                        number(group.attribute("value")),
                    ) {
                        triggers.push(DungeonEventTrigger::NpcHp(NpcHpTrigger {
                            npc,
                            percent: percent.clamp(0.0, 100.0),
                        }));
                    }
                }
                "flag" => {
                    if let Some(name) = group.attribute("name").filter(|name| !name.is_empty()) {
                        triggers.push(DungeonEventTrigger::Flag(name.to_owned()));
                    }
                }
                // The repeating form differs only by being authored with `repeat`.
                "eliminate" | "eliminaterepeatly" => {
                    let id = integer(group, "territoryId").max(integer(group, "value"));
                    if let Ok(id) = u32::try_from(id)
                        && id > 0
                    {
                        triggers.push(DungeonEventTrigger::Eliminate(id));
                    }
                }
                "timer" => {
                    if let Some(name) = group
                        .attribute("name")
                        .or_else(|| group.attribute("value"))
                        .filter(|name| !name.is_empty())
                    {
                        triggers.push(DungeonEventTrigger::Timer(name.to_owned()));
                    }
                }
                "npcreset" => {
                    if let Some(npc) = event_npc(group.attribute("uniqueId")) {
                        triggers.push(DungeonEventTrigger::NpcReset(npc));
                    }
                }
                "initialize" => {
                    triggers.push(DungeonEventTrigger::Initialize);
                }
                "talknpc" => {
                    if let Some(npc) = event_npc(group.attribute("uniqueId")) {
                        triggers.push(DungeonEventTrigger::TalkNpc(npc));
                    }
                }
                "workobject" => {
                    if let Some(id) = trigger_territory(group.attribute("uniqueId")) {
                        triggers.push(DungeonEventTrigger::WorkObject(id));
                    }
                }
                "annihilated" => triggers.push(DungeonEventTrigger::Annihilated),
                "usercountinterritory" => {
                    if let Some(territory) = trigger_territory(group.attribute("uniqueId")) {
                        let value = u32::try_from(integer(group, "value")).unwrap_or(0);
                        let bound = |name| {
                            group
                                .attribute(name)
                                .and_then(|text| text.trim().parse::<u32>().ok())
                        };
                        let (min, max) = match (bound("min"), bound("max")) {
                            (Some(min), Some(max)) => (min, max),
                            _ => (value, value),
                        };
                        if max > 0 && min <= max {
                            fenced.insert(territory);
                            triggers.push(DungeonEventTrigger::UserCountInTerritory {
                                territory,
                                min,
                                max,
                            });
                        }
                    }
                }
                "usercountindungeon" => {
                    if let Ok(value) = u32::try_from(integer(group, "value"))
                        && value > 0
                    {
                        triggers.push(DungeonEventTrigger::UserCountInDungeon(value));
                    }
                }
                "eventgage" => {
                    let compare = match group
                        .attribute("comparison")
                        .unwrap_or("none")
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "none" => Some(GaugeCompare::Equal),
                        "gt" => Some(GaugeCompare::Greater),
                        "lt" => Some(GaugeCompare::Less),
                        // `ggt` and `glt` compare with a second gauge (`cName`).
                        _ => None,
                    };
                    match (group.attribute("eventName"), compare) {
                        (Some(name), Some(compare)) if !name.is_empty() => {
                            triggers.push(DungeonEventTrigger::EventGauge {
                                name: name.to_owned(),
                                compare,
                                value: integer(group, "value"),
                            });
                        }
                        _ => {
                            *report
                                .unsupported_triggers
                                .entry("eventgage(cName)".to_owned())
                                .or_default() += 1;
                        }
                    }
                }
                "none" => {}
                other => {
                    *report
                        .unsupported_triggers
                        .entry(other.to_owned())
                        .or_default() += 1;
                }
            }
            if triggers.is_empty() {
                continue;
            }
            let tasks = read_tasks(group, catalog, &mut territory_ids, &mut fenced, report);
            if !tasks
                .iter()
                .any(|task| !matches!(task.action, DungeonEventAction::Wait))
            {
                continue;
            }
            let repeat = group
                .attribute("repeat")
                .is_some_and(|value| value.eq_ignore_ascii_case("true"));
            for trigger in triggers {
                report.events += 1;
                report.tasks += tasks.len();
                events.push(serde_json::to_value(DungeonEvent {
                    zone_id: zone,
                    trigger,
                    repeat,
                    tasks: tasks.clone(),
                })?);
            }
        }
    }
    let territories = import_territories(directory, catalog, &territory_ids, &fenced)?;
    report.territories = territories.len();
    Ok((events, territories))
}

/// The group's tasks in order. A task the emulator does not model is dropped, but the time it
/// waits is kept on the task before it.
fn read_tasks(
    group: Node<'_, '_>,
    catalog: &RuntimeCatalog,
    territories: &mut BTreeSet<u32>,
    fenced: &mut BTreeSet<u32>,
    report: &mut EventReport,
) -> Vec<DungeonEventTask> {
    let mut tasks: Vec<DungeonEventTask> = Vec::new();
    let rows = children(group, "Event")
        .flat_map(|event| children(event, "EventTaskGroup"))
        .flat_map(|list| children(list, "EventTask"));
    for row in rows {
        let wait_ms = match row.attribute("next") {
            Some("time") => (number(row.attribute("nextValue")).unwrap_or(0.0).max(0.0) * 1000.0)
                .round()
                .min(3_600_000.0) as u32,
            _ => 0,
        };
        let kind = row
            .attribute("type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let action = match kind.as_str() {
            "empty" => None,
            "message" => message(row),
            "abnormality" => abnormality(row, catalog),
            "spawn" | "despawn" => territory(row).map(|id| {
                territories.insert(id);
                if kind == "spawn" {
                    DungeonEventAction::Spawn(id)
                } else {
                    DungeonEventAction::Despawn(id)
                }
            }),
            "killnpc" => event_npc(row.attribute("targetNpcId")).map(DungeonEventAction::KillNpc),
            "doactionscript" => event_npc(row.attribute("targetNpcId")).and_then(|npc| {
                let script = u32::try_from(integer(row, "actionScriptId")).ok()?;
                (script > 0).then_some(DungeonEventAction::ActionScript(EventActionScript {
                    npc,
                    script,
                }))
            }),
            "flag" => row
                .attribute("name")
                .filter(|name| !name.is_empty())
                .map(|name| {
                    DungeonEventAction::Flag(EventFlag {
                        name: name.to_owned(),
                        value: integer(row, "value"),
                    })
                }),
            "timer" => row
                .attribute("name")
                .filter(|name| !name.is_empty())
                .map(|name| {
                    let secs = number(row.attribute("value")).unwrap_or(0.0).max(0.0);
                    let duration_ms = (secs * 1000.0).round().min(3_600_000.0) as u32;
                    DungeonEventAction::Timer(EventTimer {
                        name: name.to_owned(),
                        duration_ms,
                    })
                }),
            "killinterritory" => territory(row).map(|territory| {
                DungeonEventAction::KillInTerritory(EventTerritoryKill {
                    territory,
                    template_id: u32::try_from(integer(row, "targetTemplateId"))
                        .ok()
                        .filter(|id| *id > 0),
                })
            }),
            "killcount" => {
                let zone = u16::try_from(integer(row, "huntingZoneId")).unwrap_or(0);
                let npcs = row
                    .attribute("npcTemplateId")
                    .unwrap_or_default()
                    .split(',')
                    .filter_map(|id| id.trim().parse::<u32>().ok())
                    .filter(|_| zone > 0)
                    .map(|template_id| EventNpc {
                        hunting_zone_id: zone,
                        template_id,
                    })
                    .collect();
                match row.attribute("action").unwrap_or_default() {
                    "start" | "stop" => Some(DungeonEventAction::KillCount(EventKillCount {
                        name: row
                            .attribute("killCountName")
                            .unwrap_or_default()
                            .to_owned(),
                        start: row.attribute("action") == Some("start"),
                        npcs,
                    })),
                    _ => None,
                }
            }
            "turnai" => territory(row).map(|territory| {
                DungeonEventAction::TurnAi(EventTurnAi {
                    territory,
                    template_id: u32::try_from(integer(row, "templateId"))
                        .ok()
                        .filter(|id| *id > 0),
                    on: row
                        .attribute("turn")
                        .is_some_and(|turn| turn.eq_ignore_ascii_case("on")),
                })
            }),
            "updatequest" => quest_step(Some(row)).map(DungeonEventAction::UpdateQuest),
            "eventgage" => event_gauge(row),
            "dynamicgeo" => u32::try_from(integer(row, "objectId"))
                .ok()
                .filter(|id| *id > 0)
                .map(DungeonEventAction::DynamicGeo),
            "shuttle"
                if row
                    .attribute("action")
                    .is_some_and(|action| action.eq_ignore_ascii_case("move")) =>
            {
                u32::try_from(integer(row, "objectId"))
                    .ok()
                    .filter(|id| *id > 0)
                    .map(DungeonEventAction::Shuttle)
            }
            "turnabnormalityterritory" | "cameraset" => territory(row).map(|territory| {
                fenced.insert(territory);
                let toggle = crate::EventTerritoryToggle {
                    territory,
                    on: row
                        .attribute("turn")
                        .is_some_and(|turn| turn.eq_ignore_ascii_case("on")),
                };
                if kind == "cameraset" {
                    DungeonEventAction::CameraSet(toggle)
                } else {
                    DungeonEventAction::AbnormalityTerritory(toggle)
                }
            }),
            "setpos" => children(row, "Pos")
                .next()
                .and_then(|pos| read_position(&mut pos.attribute("value")?.split(',')))
                .filter(|_| {
                    row.attribute("target")
                        .is_none_or(|target| target == "player")
                })
                .map(|[x, y, z]| {
                    DungeonEventAction::MovePlayers(crate::EventMove {
                        zone: None,
                        x,
                        y,
                        z,
                        heading: packed_heading(number(row.attribute("dir")).unwrap_or(0.0)),
                        alive_only: row
                            .attribute("aliveOnly")
                            .is_some_and(|value| value.eq_ignore_ascii_case("true")),
                    })
                }),
            "teleport" => row
                .attribute("pos")
                .and_then(|pos| read_position(&mut pos.split(',')))
                .zip(Some(integer(row, "continentId")).filter(|id| *id > 0))
                .map(|([x, y, z], zone)| {
                    DungeonEventAction::MovePlayers(crate::EventMove {
                        zone: Some(zone),
                        x,
                        y,
                        z,
                        heading: packed_heading(number(row.attribute("dir")).unwrap_or(0.0)),
                        alive_only: false,
                    })
                }),
            "soundon" | "soundoff" => {
                let kind_id = match row
                    .attribute("soundType")
                    .unwrap_or("effectSound")
                    .trim()
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "bgm" => Some(0),
                    "effectsound" => Some(1),
                    "additionalbgm" => Some(2),
                    _ => None,
                };
                let id = u32::try_from(integer(row, "soundId")).unwrap_or(0);
                kind_id.map(|sound_kind| {
                    DungeonEventAction::Sound(crate::EventSound {
                        id,
                        kind: sound_kind,
                        on: kind == "soundon",
                    })
                })
            }
            "changepatternlist" => event_npc(row.attribute("targetNpcId")).and_then(|npc| {
                let list = u32::try_from(integer(row, "patternListId")).ok()?;
                (list > 0).then_some(DungeonEventAction::ChangePatternList(
                    crate::EventPatternList { npc, list },
                ))
            }),
            "playmovie" => u32::try_from(integer(row, "id"))
                .ok()
                .filter(|id| *id > 0)
                .map(DungeonEventAction::PlayMovie),
            "eventstate" => {
                let id = integer(row, "targetEventGroupId").max(integer(row, "id"));
                let enabled = row
                    .attribute("state")
                    .or_else(|| row.attribute("enable"))
                    .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
                u32::try_from(id).ok().filter(|&id| id > 0).map(|group_id| {
                    DungeonEventAction::EventState(EventStateToggle { group_id, enabled })
                })
            }
            _ => {
                *report.unsupported_tasks.entry(kind.clone()).or_default() += 1;
                None
            }
        };
        match (action, tasks.last_mut()) {
            (Some(action), _) => tasks.push(DungeonEventTask { action, wait_ms }),
            (None, Some(previous)) => previous.wait_ms = previous.wait_ms.saturating_add(wait_ms),
            (None, None) if wait_ms > 0 => tasks.push(DungeonEventTask {
                action: DungeonEventAction::Wait,
                wait_ms,
            }),
            (None, None) => {}
        }
    }
    tasks
}

/// The historical server's event message styles as `S_DUNGEON_EVENT_MESSAGE`
/// types.
fn message_style(style: &str) -> Option<u32> {
    Some(match style.to_ascii_lowercase().as_str() {
        "default" => 31,
        "alert" => 32,
        "countdown" => 41,
        "combat" => 42,
        "speechbubble" => 43,
        _ => return None,
    })
}

fn message(row: Node<'_, '_>) -> Option<DungeonEventAction> {
    let text = row.attribute("string").filter(|text| !text.is_empty())?;
    Some(DungeonEventAction::Message(EventMessage {
        text: text.to_owned(),
        style: message_style(row.attribute("style").unwrap_or("default"))?,
        chat: row
            .attribute("chat")
            .is_some_and(|value| value.eq_ignore_ascii_case("true")),
        npc: event_npc(row.attribute("targetNpcId")),
    }))
}

/// Abnormalities on named NPCs or on every player. Random, class and aggro targets need
/// target selection the emulator does not model.
fn abnormality(row: Node<'_, '_>, catalog: &RuntimeCatalog) -> Option<DungeonEventAction> {
    let id = u32::try_from(integer(row, "abnormalityId")).ok()?;
    catalog.abnormality_duration(id)?;
    let npc = match row.attribute("target").unwrap_or_default() {
        "npc" if row.attribute("territoryId").is_none() => {
            Some(event_npc(row.attribute("targetNpcId"))?)
        }
        "player" => None,
        _ => return None,
    };
    Some(DungeonEventAction::Abnormality(EventAbnormality {
        id,
        npc,
        remove: row
            .attribute("turn")
            .is_some_and(|value| value.eq_ignore_ascii_case("off")),
    }))
}

/// An `eventGage` task: start, change, plus or minus on a named gauge.
fn event_gauge(row: Node<'_, '_>) -> Option<DungeonEventAction> {
    let name = row.attribute("name").filter(|name| !name.is_empty())?;
    let action = match row.attribute("action")?.to_ascii_lowercase().as_str() {
        "start" => GaugeAction::Start,
        "change" => GaugeAction::Change,
        "plus" => GaugeAction::Plus,
        "minus" => GaugeAction::Minus,
        _ => return None,
    };
    Some(DungeonEventAction::EventGauge(EventGaugeChange {
        name: name.to_owned(),
        action,
        value: integer(row, "value"),
        max: row
            .attribute("maxValue")
            .and_then(|max| max.trim().parse::<i32>().ok())
            .filter(|max| *max > 0),
        ui: row
            .attribute("uiOn")
            .is_some_and(|on| on.eq_ignore_ascii_case("true")),
        text: row.attribute("string").unwrap_or_default().to_owned(),
    }))
}

fn territory(row: Node<'_, '_>) -> Option<u32> {
    u32::try_from(integer(row, "territoryId"))
        .ok()
        .filter(|id| *id > 0)
}

/// `huntingZoneId,templateId`.
fn event_npc(text: Option<&str>) -> Option<EventNpc> {
    let (zone, template) = text?.split_once(',')?;
    let hunting_zone_id = zone.trim().parse().ok()?;
    let template_id = template.trim().parse().ok()?;
    (hunting_zone_id > 0 && template_id > 0).then_some(EventNpc {
        hunting_zone_id,
        template_id,
    })
}

/// The NPC rows of the territories spawn steps name, restricted to templates the GF client
/// knows, and the fences of the territories triggers watch. Like the historical section
/// bounds, a fence spans from its lowest point minus `subtractMinZ` to its highest plus
/// `addMaxZ`.
fn import_territories(
    directory: &Path,
    catalog: &RuntimeCatalog,
    wanted: &BTreeSet<u32>,
    fenced: &BTreeSet<u32>,
) -> io::Result<Vec<Value>> {
    let mut found: BTreeMap<u32, Vec<Value>> = BTreeMap::new();
    let mut fences: BTreeMap<u32, Value> = BTreeMap::new();
    let mut event_only: BTreeSet<u32> = BTreeSet::new();
    for (zone, path) in files(directory, "TerritoryData_")? {
        let Ok(hunting_zone_id) = u16::try_from(zone) else {
            continue;
        };
        let text = xml_text(&path)?;
        let doc = xml(&text, &path)?;
        for territory in doc
            .descendants()
            .filter(|row| row.has_tag_name("Territory"))
        {
            let Some(id) = u32::try_from(integer(territory, "id"))
                .ok()
                .filter(|id| wanted.contains(id) || fenced.contains(id))
            else {
                continue;
            };
            if fenced.contains(&id) {
                let points: Vec<[f32; 3]> = children(territory, "Fence")
                    .filter_map(|fence| read_position(&mut fence.attribute("pos")?.split(',')))
                    .collect();
                let abnormality = children(territory, "Attribute")
                    .next()
                    .and_then(|row| u32::try_from(integer(row, "abnormality")).ok())
                    .filter(|id| *id > 0 && catalog.abnormality_duration(*id).is_some());
                let camera = children(territory, "DungeonTrigger")
                    .next()
                    .and_then(|row| {
                        let zoom = |name| u32::try_from(integer(row, name)).ok();
                        let (current, max) = (zoom("cameraCurrentZoom")?, zoom("cameraMaxZoom")?);
                        (current > 0 || max > 0).then_some([current, max])
                    });
                if points.len() >= 3 {
                    let low = points.iter().map(|p| p[2]).fold(f32::INFINITY, f32::min);
                    let high = points
                        .iter()
                        .map(|p| p[2])
                        .fold(f32::NEG_INFINITY, f32::max);
                    let mut fence = json!({
                        "fence": points.iter().map(|p| [p[0], p[1]]).collect::<Vec<_>>(),
                        "minZ": low - number(territory.attribute("subtractMinZ")).unwrap_or(0.0),
                        "maxZ": high + number(territory.attribute("addMaxZ")).unwrap_or(0.0),
                    });
                    if let Some(abnormality) = abnormality {
                        fence["abnormality"] = json!(abnormality);
                    }
                    if let Some(camera) = camera {
                        fence["camera"] = json!(camera);
                    }
                    fences.insert(id, fence);
                }
            }
            if !wanted.contains(&id) {
                continue;
            }
            if territory
                .attribute("type")
                .is_some_and(|kind| !kind.is_empty() && !kind.eq_ignore_ascii_case("normal"))
            {
                event_only.insert(id);
            }
            let rows = found.entry(id).or_default();
            for row in children(territory, "Npc") {
                let Ok(template_id) = u32::try_from(integer(row, "npcTemplateId")) else {
                    continue;
                };
                let key = QuestNpc {
                    hunting_zone_id,
                    template_id,
                };
                if catalog.combat.npc(key).is_none() {
                    continue;
                }
                let Some([x, y, z]) = row
                    .attribute("pos")
                    .and_then(|pos| read_position(&mut pos.split(',')))
                else {
                    continue;
                };
                let z = z + number(row.attribute("offsetZ")).unwrap_or(0.0);
                let heading = packed_heading(number(row.attribute("dir")).unwrap_or(0.0));
                for _ in 0..integer(row, "spawnCount").clamp(1, MAX_SPAWN_COUNT) {
                    rows.push(json!({
                        "npc": {"huntingZoneId": hunting_zone_id, "templateId": template_id},
                        "x": x,
                        "y": y,
                        "z": z,
                        "heading": heading,
                    }));
                }
            }
        }
    }
    let with_fence: BTreeSet<u32> = fences.keys().copied().collect();
    for id in &with_fence {
        found.entry(*id).or_default();
    }
    Ok(found
        .into_iter()
        .filter(|(id, npcs)| !npcs.is_empty() || with_fence.contains(id))
        .map(|(id, npcs)| {
            let mut row = json!({"id": id});
            if !npcs.is_empty() {
                row["npcs"] = Value::Array(npcs);
            }
            if event_only.contains(&id) {
                row["eventOnly"] = json!(true);
            }
            if let Some(Value::Object(fence)) = fences.remove(&id) {
                for (key, value) in fence {
                    row[key] = value;
                }
            }
            row
        })
        .collect())
}
