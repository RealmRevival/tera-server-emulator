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
    EventActionScript, EventFlag, EventMessage, EventNpc, EventStateToggle, EventTimer,
    NpcHpTrigger, QuestNpc, RuntimeCatalog, runtime_extraction::read_position,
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
}

pub(super) fn import(
    directory: &Path,
    catalog: &RuntimeCatalog,
    report: &mut EventReport,
) -> io::Result<(Vec<Value>, Vec<Value>)> {
    let mut events = Vec::new();
    let mut territory_ids = BTreeSet::new();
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
            match group
                .attribute("type")
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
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
                "eliminate" => {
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
                _ => {}
            }
            if triggers.is_empty() {
                continue;
            }
            let tasks = read_tasks(group, catalog, &mut territory_ids, report);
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
    let territories = import_territories(directory, catalog, &territory_ids)?;
    report.territories = territories.len();
    Ok((events, territories))
}

/// The group's tasks in order. A task the emulator does not model is dropped, but the time it
/// waits is kept on the task before it.
fn read_tasks(
    group: Node<'_, '_>,
    catalog: &RuntimeCatalog,
    territories: &mut BTreeSet<u32>,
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

/// The NPC rows of the named territories, restricted to templates the GF client knows.
fn import_territories(
    directory: &Path,
    catalog: &RuntimeCatalog,
    wanted: &BTreeSet<u32>,
) -> io::Result<Vec<Value>> {
    let mut found: BTreeMap<u32, Vec<Value>> = BTreeMap::new();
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
                .filter(|id| wanted.contains(id))
            else {
                continue;
            };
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
    Ok(found
        .into_iter()
        .filter(|(_, npcs)| !npcs.is_empty())
        .map(|(id, npcs)| json!({"id": id, "npcs": npcs}))
        .collect())
}
