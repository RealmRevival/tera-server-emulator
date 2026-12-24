// SPDX-License-Identifier: AGPL-3.0-only
//! What the client does not know of the objects players take in the air: what they give, how
//! several in a row pay, how fast the moves of their flight begin, and what missions with such
//! points send by mail.

use std::{collections::HashMap, sync::OnceLock};

use crate::table::rows;

/// What taking an object does, beside the points and the distance of the client's own rule
/// (`services/npc_interactions.tsv`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AirObject {
    /// It is gone for the one who took it alone, and comes back to it after the interval.
    /// Otherwise it is there for everybody until it is used up.
    pub for_each: bool,
    /// How often it can be taken at all; 0 is without end.
    pub uses: u32,
    /// The abnormality it gives; 0 for none.
    pub abnormality: u32,
    /// The energy for flying it gives, or takes.
    pub energy: f32,
    /// The row of [`interaction_combo`].
    pub combo: u32,
    /// How long it stays once it is used up.
    pub leaves_ms: u32,
}

/// How much more several objects in a row are worth (`services/interaction_combos.tsv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InteractionCombo {
    /// The next one counts for the same row within this time.
    pub chain_ms: u32,
    /// Up to so many there is nothing more.
    pub from: i64,
    /// For each one beyond that.
    pub step: i64,
    pub most: i64,
}

impl InteractionCombo {
    /// What the `count`th in a row is worth beside its own points.
    pub fn extra(&self, count: u32) -> i64 {
        (self.step * (i64::from(count) - self.from).max(0)).min(self.most)
    }
}

pub fn air_object(rule: u32) -> Option<&'static AirObject> {
    static TABLE: OnceLock<HashMap<u32, AirObject>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::NPC_INTERACTIONS);
        rows.map(|row| {
            let object = AirObject {
                for_each: row.text(1) == "each",
                uses: row.get(2),
                abnormality: row.get(3),
                energy: row.get(4),
                combo: row.get(5),
                leaves_ms: row.get(6),
            };
            (row.get(0), object)
        })
        .collect()
    });
    table.get(&rule)
}

pub fn interaction_combo(combo: u32) -> Option<&'static InteractionCombo> {
    static TABLE: OnceLock<HashMap<u32, InteractionCombo>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let rows = rows(crate::tables::INTERACTION_COMBOS);
        rows.map(|row| {
            let combo = InteractionCombo {
                chain_ms: row.get(1),
                from: row.get(2),
                step: row.get(3),
                most: row.get(4),
            };
            (row.get(0), combo)
        })
        .collect()
    });
    table.get(&combo)
}

/// The least and the highest speed with which a move of a flight begins, where that is not what
/// the move itself tells (`combat/npc/flight_starts.tsv`).
pub fn flight_start(flight: u32, step: usize) -> Option<[[f32; 3]; 2]> {
    type Starts = HashMap<(u32, usize), [[f32; 3]; 2]>;
    static TABLE: OnceLock<Starts> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let speed = |text: &str| -> [f32; 3] {
            let parts: Vec<f32> = text.split(',').filter_map(|it| it.parse().ok()).collect();
            parts
                .try_into()
                .unwrap_or_else(|_| panic!("flight_starts.tsv: {text} is no speed"))
        };
        let rows = rows(crate::tables::NPC_FLIGHT_STARTS);
        rows.map(|row| {
            let least = speed(row.text(2));
            let most = match row.text(3) {
                "-" => least,
                text => speed(text),
            };
            ((row.get(0), row.get(1)), [least, most])
        })
        .collect()
    });
    table.get(&(flight, step)).copied()
}

/// The item and its amount that `points` bring at the end of a mission with this `reward`
/// (`services/guardian_clear_rewards.tsv`), for a `roll` from 0 to 1: one good of the highest
/// row the points have reached.
pub fn guardian_clear_reward(reward: u32, points: i64, roll: f32) -> Option<(u32, u32)> {
    struct Good {
        reward: u32,
        points: i64,
        item: (u32, u32),
        weight: f32,
    }
    static TABLE: OnceLock<Vec<Good>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        rows(crate::tables::GUARDIAN_CLEAR_REWARDS)
            .map(|row| Good {
                reward: row.get(0),
                points: row.get(1),
                item: (row.get(2), row.get(3)),
                weight: row.get(4),
            })
            .collect()
    });
    let own = || table.iter().filter(|good| good.reward == reward);
    let reached = own().map(|good| good.points).filter(|&it| it <= points);
    let reached = reached.max()?;
    let goods = || own().filter(|good| good.points == reached);
    let mut left = roll * goods().map(|good| good.weight).sum::<f32>();
    let drawn = goods().find(|good| {
        left -= good.weight;
        left < 0.0
    });
    drawn.or_else(|| goods().next_back()).map(|good| good.item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_in_a_row_are_worth_more_up_to_a_limit() {
        let eggs = interaction_combo(air_object(100).unwrap().combo).unwrap();
        let extras = [1, 2, 3, 11, 12, 500].map(|count| eggs.extra(count));
        assert_eq!(extras, [0, 125, 250, 1_250, 1_250, 1_250]);
        assert_eq!(interaction_combo(2).unwrap().extra(40), 0);
    }

    #[test]
    fn the_mail_of_a_mission_depends_on_the_points() {
        let reward = |points, roll| guardian_clear_reward(70_030_201, points, roll);
        assert_eq!(reward(59_999, 0.5), None);
        assert_eq!(reward(60_000, 0.999), Some((99_977, 1)));
        assert_eq!(reward(149_999, 0.0), Some((99_977, 1)));
        assert_eq!(reward(150_000, 0.0), Some((99_977, 2)));
        assert_eq!(reward(900_000, 0.85), Some((99_977, 3)));
        assert_eq!(reward(900_000, 0.999), Some((98_281, 1)));
        assert_eq!(reward(900_000, 1.0), Some((98_281, 1)));
        assert_eq!(guardian_clear_reward(1, 900_000, 0.5), None);
    }

    #[test]
    fn falling_eggs_drift_and_the_rest_begins_as_the_table_says() {
        let [least, most] = flight_start(8, 0).unwrap();
        assert_eq!((least, most), ([-60.0, -60.0, -75.0], [60.0, 60.0, -75.0]));
        assert_eq!(flight_start(8, 1), None);
        let [least, most] = flight_start(62, 1).unwrap();
        assert_eq!(least, most);
    }
}
