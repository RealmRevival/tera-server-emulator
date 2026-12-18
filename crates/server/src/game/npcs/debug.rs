// SPDX-License-Identifier: AGPL-3.0-only
use parking_lot::Mutex;

use std::collections::HashSet;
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
