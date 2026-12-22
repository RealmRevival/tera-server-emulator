// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::sync::OnceLock;
/// Per-class base stats (`combat/classes/stats.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassStats {
    pub power: f64,
    pub endurance: f64,
    pub attack_speed: f64,
    pub critical_factor: f64,
    pub critical_resist: f64,
    pub critical_power: f64,
    pub physical_critical_power: f64,
    pub magical_critical_power: f64,
    /// Critical chance multiplier when hit from the front, side and back.
    pub direction_adjust: [f64; 3],
    /// Resistance to weakening effects, periodic damage and stuns alike.
    pub abnormality_resist: f64,
    /// Impact and balance factor. Equipment does not change them.
    pub impact_factor: f64,
    pub balance_factor: f64,
}

pub(crate) fn classes() -> &'static [ClassStats] {
    static TABLE: OnceLock<Vec<ClassStats>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut classes = Vec::new();
        for row in rows(crate::tables::CLASS_STATS) {
            assert_eq!(row.get::<usize>(0), classes.len(), "class_stats.tsv order");
            classes.push(ClassStats {
                power: row.get(2),
                endurance: row.get(3),
                attack_speed: row.get(4),
                critical_factor: row.get(5),
                critical_resist: row.get(6),
                critical_power: row.get(7),
                physical_critical_power: row.get(8),
                magical_critical_power: row.get(9),
                direction_adjust: [row.get(10), row.get(11), row.get(12)],
                abnormality_resist: row.get(13),
                impact_factor: row.get(14),
                balance_factor: row.get(15),
            });
        }
        classes
    })
}

/// Base stats of a GF class ID; unknown classes use the Warrior row.
pub fn class_stats(class: i32) -> ClassStats {
    let classes = classes();
    usize::try_from(class)
        .ok()
        .and_then(|index| classes.get(index))
        .copied()
        .unwrap_or(classes[0])
}
