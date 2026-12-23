// SPDX-License-Identifier: AGPL-3.0-only
//! What the client data leaves out about passivities.

use std::{collections::HashMap, sync::OnceLock};

use crate::table::rows;

/// Milliseconds passivity `id` rests after it worked (`combat/passivity_cooldowns.tsv`); 0 for
/// one that always works.
pub fn passivity_cooldown(id: i32) -> u64 {
    static TABLE: OnceLock<HashMap<i32, u64>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::PASSIVITY_COOLDOWNS)
                .map(|row| (row.get(0), row.get(1)))
                .collect()
        })
        .get(&id)
        .copied()
        .unwrap_or(0)
}

/// Category of the skills whose cooldown passivity `id` shortens
/// (`combat/passivity_cooldown_targets.tsv`).
pub fn passivity_cooldown_target(id: i32) -> Option<i32> {
    static TABLE: OnceLock<HashMap<i32, i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::PASSIVITY_COOLDOWN_TARGETS)
                .map(|row| (row.get(0), row.get(1)))
                .collect()
        })
        .get(&id)
        .copied()
}
