// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::HashMap;
use std::sync::OnceLock;
/// Named combat constant (`combat/constants.tsv`).
pub fn constant(key: &str) -> f64 {
    static TABLE: OnceLock<HashMap<&'static str, f64>> = OnceLock::new();
    *TABLE
        .get_or_init(|| {
            rows(crate::tables::CONSTANTS)
                .map(|row| (row.text(0), row.get(1)))
                .collect()
        })
        .get(key)
        .unwrap_or_else(|| panic!("combat/constants.tsv lacks {key}"))
}

/// Level-gap adjustment (`combat/level_adjust.tsv`): per-level PvE rate and cap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelAdjust {
    pub pve: f64,
    pub pve_max: f64,
}

/// `kind` is `damage` or `critical`; `enemy` is `strong`, `strong_light_party`,
/// `strong_solo` or `weak`.
pub fn level_adjust(kind: &str, enemy: &str) -> LevelAdjust {
    static TABLE: OnceLock<HashMap<(&'static str, &'static str), LevelAdjust>> = OnceLock::new();
    *TABLE
        .get_or_init(|| {
            rows(crate::tables::LEVEL_ADJUST)
                .map(|row| {
                    (
                        (row.text(0), row.text(1)),
                        LevelAdjust {
                            pve: row.get(2),
                            pve_max: row.get(3),
                        },
                    )
                })
                .collect()
        })
        .get(&(kind, enemy))
        .unwrap_or_else(|| panic!("combat/level_adjust.tsv lacks {kind}/{enemy}"))
}
