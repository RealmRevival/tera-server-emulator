// SPDX-License-Identifier: AGPL-3.0-only
//! What noctenium does to skills (`combat/skills/noctenium*.tsv`).

use crate::table::rows;
use std::{collections::HashMap, sync::OnceLock};

/// A bonus of noctenium. The numbers are those of the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NocteniumEffect {
    /// The skill plays faster: a multiplier. All others are shares on top.
    Speed = 3,
    Damage = 4,
    Healing = 5,
    Aggro = 6,
    /// Its effects last longer.
    Duration = 7,
    /// More from charging beyond the full charge. Nothing uses it yet.
    Overcharge = 13,
}

impl NocteniumEffect {
    fn of(id: u32) -> Option<Self> {
        Some(match id {
            3 => Self::Speed,
            4 => Self::Damage,
            5 => Self::Healing,
            6 => Self::Aggro,
            7 => Self::Duration,
            13 => Self::Overcharge,
            _ => return None,
        })
    }
}

/// What noctenium does to one skill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NocteniumBonus {
    pub effect: NocteniumEffect,
    pub rate: f64,
    /// How many infusions each use takes.
    pub cost: u32,
}

/// What noctenium does to `skill` of the character `template`.
pub fn noctenium(template: u32, skill: u32) -> &'static [NocteniumBonus] {
    static TABLE: OnceLock<HashMap<(u32, u32), Vec<NocteniumBonus>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut table: HashMap<_, Vec<_>> = HashMap::new();
        for row in rows(crate::tables::NOCTENIUM) {
            let Some(effect) = NocteniumEffect::of(row.get(2)) else {
                continue;
            };
            let bonus = NocteniumBonus {
                effect,
                rate: row.get(3),
                cost: row.get(1),
            };
            for skill in row.text(4).split(',') {
                let skill: u32 = skill.parse().unwrap();
                table.entry((row.get(0), skill)).or_default().push(bonus);
            }
        }
        table
    });
    table
        .get(&(template % 100, skill))
        .map_or(&[], Vec::as_slice)
}

/// What `variation` of an elixir makes of the rate of `effect`; 1 without one.
pub fn noctenium_variation(variation: u32, effect: NocteniumEffect) -> f64 {
    static TABLE: OnceLock<HashMap<(u32, u32), f64>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::NOCTENIUM_VARIATIONS);
        rows.map(|row| ((row.get(0), row.get(1)), row.get(2)))
            .collect()
    });
    let known = table.get(&(variation, effect as u32));
    known.copied().unwrap_or(1.0)
}

/// An infusion: the item that its skills take, and the abnormality while it is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InfusionItem {
    pub item: u32,
    pub abnormality: u32,
}

fn infusions() -> &'static [InfusionItem] {
    static TABLE: OnceLock<Vec<InfusionItem>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let rows = rows(crate::tables::NOCTENIUM_INFUSIONS);
        rows.map(|row| InfusionItem {
            item: row.get(0),
            abnormality: row.get(1),
        })
        .collect()
    })
}

pub fn infusion_of_item(item: u32) -> Option<InfusionItem> {
    infusions().iter().copied().find(|it| it.item == item)
}

pub fn infusion_of_abnormality(abnormality: u32) -> Option<InfusionItem> {
    let mut all = infusions().iter().copied();
    all.find(|it| it.abnormality == abnormality)
}
