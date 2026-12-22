// SPDX-License-Identifier: AGPL-3.0-only

use crate::table::rows;
use std::collections::HashMap;
use std::sync::OnceLock;
/// Milliseconds after `skill_id` spends stamina before the class pool regenerates again
/// (`combat/resources/recovery_delays.tsv`); 0 when the pool recovers at its next tick.
pub fn stamina_recovery_delay(template_id: u32, skill_id: u32) -> u32 {
    let class_id = (template_id % 100) as i32 - 1;
    static TABLE: OnceLock<HashMap<(i32, u32), u32>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::STAMINA_RECOVERY_DELAYS)
                .map(|row| ((row.get(0), row.get(1)), row.get(2)))
                .collect()
        })
        .get(&(class_id, skill_id))
        .copied()
        .unwrap_or(0)
}

/// Stamina rate of a hit that a `class` blocks (`combat/resources/block_costs.tsv`): the share of
/// the maximum it costs when the hit is as large as the block value.
pub fn block_cost_rate(class: i32, from_player: bool) -> f64 {
    static TABLE: OnceLock<HashMap<i32, [f64; 2]>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::BLOCK_COSTS)
                .map(|row| (row.get(0), [row.get(2), row.get(3)]))
                .collect()
        })
        .get(&class)
        .map_or(0.0, |rates| rates[usize::from(from_player)])
}

/// Class resource pool (`combat/resources/stamina.tsv`): Warrior and Lancer RE, Archer focus, and the
/// resources other classes build in combat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassResource {
    pub max: i32,
    /// Recovery tick in milliseconds.
    pub tick_ms: u64,
    /// Fraction of `max` recovered per tick; negative rates decay a resource built by skills.
    pub recovery_normal: f64,
    /// Rate while a recent spend still holds recovery back.
    pub recovery_low: f64,
    /// Abnormality held while the pool is full; 0 without one.
    pub full_abnormality: u32,
    /// Dying empties the pool.
    pub lost_on_death: bool,
}

impl ClassResource {
    /// Amount one tick restores, negative for resources that decay. `held` selects the rate
    /// while a recent spend holds recovery back.
    pub fn change_per_tick(&self, held: bool) -> i32 {
        let rate = if held {
            self.recovery_low
        } else {
            self.recovery_normal
        };
        (f64::from(self.max) * rate).round_ties_even() as i32
    }

    /// Whether ticks still change a pool holding `current`.
    pub fn ticks_at(&self, current: i32) -> bool {
        (self.recovery_normal > 0.0 && current < self.max)
            || (self.recovery_normal < 0.0 && current > 0)
    }

    /// Time between two changes: pools tick on the one-second character heartbeat, and
    /// `tick_ms` only sets a longer minimum.
    pub fn interval_ms(&self) -> u64 {
        self.tick_ms.max(1000)
    }

    /// Value of a fresh pool: full for regenerating resources, empty for generated ones.
    pub fn initial(&self) -> i32 {
        if self.recovery_normal > 0.0 {
            self.max
        } else {
            0
        }
    }
}

/// Resource pool of a class at a level. Classes without a `Stamina` entry, or below the level
/// that unlocks a dynamic maximum, have none.
pub fn class_resource(class: i32, level: i32) -> Option<ClassResource> {
    static TABLE: OnceLock<HashMap<i32, Vec<(i32, ClassResource)>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<i32, Vec<(i32, ClassResource)>> = HashMap::new();
        for row in rows(crate::tables::STAMINA) {
            table.entry(row.get(0)).or_default().push((
                row.get(2),
                ClassResource {
                    max: row.get(3),
                    tick_ms: row.get(4),
                    recovery_normal: row.get(5),
                    recovery_low: row.get(6),
                    full_abnormality: row.get(7),
                    lost_on_death: row.get::<i32>(8) != 0,
                },
            ));
        }
        for rows in table.values_mut() {
            rows.sort_by_key(|(from, _)| *from);
        }
        table
    });
    table
        .get(&class)?
        .iter()
        .rev()
        .find(|(from, _)| *from <= level)
        .map(|(_, resource)| *resource)
        .filter(|resource| resource.max > 0)
}

#[derive(Clone, Copy)]
pub struct ManaProfile {
    pub decays: bool,
    pub tick_cycle: u32,
    pub effect: i32,
    pub decay_ms: u32,
    pub decay_full_ms: u32,
}

pub fn mana_profile(class: i32) -> Option<ManaProfile> {
    static TABLE: OnceLock<HashMap<i32, ManaProfile>> = OnceLock::new();
    TABLE
        .get_or_init(|| {
            rows(crate::tables::MANA)
                .map(|row| {
                    let decays = match row.text(2) {
                        "TypeA" => false,
                        "TypeB" => true,
                        value => {
                            panic!("{}:{}: unknown management type {value}", row.name, row.line)
                        }
                    };
                    (
                        row.get(0),
                        ManaProfile {
                            decays,
                            tick_cycle: row.get::<u32>(3).max(1),
                            effect: row.get(4),
                            decay_ms: row.get(5),
                            decay_full_ms: row.get(6),
                        },
                    )
                })
                .collect()
        })
        .get(&class)
        .copied()
}
