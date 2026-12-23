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

/// Whether the abnormality of passivity `id` grows with each hit that is not critical and goes
/// with the first that is (`combat/passivity_crit_stacks.tsv`).
pub fn stacks_until_critical(id: i32) -> bool {
    static TABLE: OnceLock<Vec<i32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::PASSIVITY_CRIT_STACKS)
                .map(|row| row.get(0))
                .collect()
        })
        .contains(&id)
}

/// The stat of its holder that passivity `id` draws on, and the share of it that joins its value
/// (`combat/passivity_stat_links.tsv`).
pub fn passivity_stat_link(id: i32) -> Option<(u16, f64)> {
    static TABLE: OnceLock<HashMap<i32, (u16, f64)>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::PASSIVITY_STAT_LINKS)
                .map(|row| (row.get(0), (row.get(1), row.get(2))))
                .collect()
        })
        .get(&id)
        .copied()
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
