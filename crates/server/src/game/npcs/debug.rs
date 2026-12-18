// SPDX-License-Identifier: AGPL-3.0-only
use parking_lot::Mutex;

use std::collections::{HashMap, HashSet};
use tera_datacenter::QuestNpc;

/// NPC templates that never acquire a target by perception, so a desktop session can observe
/// them idle. Set with `TERA_DEBUG_PASSIVE_NPCS` (`zone:template,...`).
fn passive_set() -> &'static Mutex<HashSet<(u16, u32)>> {
    static PASSIVE: std::sync::OnceLock<Mutex<HashSet<(u16, u32)>>> = std::sync::OnceLock::new();
    PASSIVE.get_or_init(|| {
        Mutex::new(
            std::env::var("TERA_DEBUG_PASSIVE_NPCS")
                .unwrap_or_default()
                .split(',')
                .filter_map(parse_npc_key)
                .collect(),
        )
    })
}

fn parse_npc_key(entry: &str) -> Option<(u16, u32)> {
    let (zone, template) = entry.trim().split_once(':')?;
    Some((zone.parse().ok()?, template.parse().ok()?))
}

pub(super) fn debug_passive(key: QuestNpc) -> bool {
    passive_set()
        .lock()
        .contains(&(key.hunting_zone_id, key.template_id))
}

/// Characters monsters do not notice outside combat (`invisible`).
fn invisible_set() -> &'static Mutex<HashSet<i32>> {
    static INVISIBLE: std::sync::OnceLock<Mutex<HashSet<i32>>> = std::sync::OnceLock::new();
    INVISIBLE.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Turns a character's GM invisibility on or off.
pub fn set_invisible(char_id: i32, on: bool) {
    let mut set = invisible_set().lock();
    if on {
        set.insert(char_id);
    } else {
        set.remove(&char_id);
    }
}

pub(super) fn is_invisible(char_id: i32) -> bool {
    invisible_set().lock().contains(&char_id)
}

/// Characters whose natural HP (`.0`) or MP (`.1`) recovery is off (`nonrecovery_hp`/`_mp`).
fn no_recovery() -> &'static Mutex<HashMap<i32, (bool, bool)>> {
    static OFF: std::sync::OnceLock<Mutex<HashMap<i32, (bool, bool)>>> = std::sync::OnceLock::new();
    OFF.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Turns a character's natural HP or MP recovery off (`on`) or back on.
pub fn set_no_recovery(char_id: i32, mp: bool, on: bool) {
    let mut map = no_recovery().lock();
    let entry = map.entry(char_id).or_default();
    if mp {
        entry.1 = on;
    } else {
        entry.0 = on;
    }
}

/// Whether natural HP and MP recovery is off for a character.
pub(super) fn recovery_off(char_id: i32) -> (bool, bool) {
    no_recovery()
        .lock()
        .get(&char_id)
        .copied()
        .unwrap_or_default()
}
