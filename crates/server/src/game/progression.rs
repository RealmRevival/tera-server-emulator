// SPDX-License-Identifier: AGPL-3.0-only
use std::{io, sync::Arc};

use crate::{
    persistence::{Database, with_database},
    vitals::Vitals,
    world::Visit,
};
use tera_database::CharacterProgression;
use tera_datacenter::RuntimeCatalog;

/// Gives a character the experience of something it has done, as `source` names it with its
/// zone and ID in the ledger.
pub(crate) async fn earn(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (source, zone, id): (&str, u16, i64),
    experience: i64,
) -> io::Result<Vec<Vec<u8>>> {
    if experience <= 0 {
        return Ok(Vec::new());
    }
    let (owner, class) = (visit.character().Id, visit.character().Class);
    let level = visit.character().Level;
    let earned = with_database(db.clone(), move |store| {
        let Some(current) = store.progression(owner).map_err(io::Error::other)? else {
            return Ok(None);
        };
        let next = calculate_progression(current, experience, 0, class);
        let saved = store.save_progression(owner, next);
        saved.map_err(io::Error::other).map(|_| Some(next))
    });
    let Some(progression) = earned.await? else {
        return Ok(Vec::new());
    };
    record(owner, source, zone, id, experience, progression);
    let mut frames = visit.apply_progression(progression, experience)?;
    if visit.character().Level > level {
        frames.extend(crate::quests::journal::skills(db, catalog, visit).await?);
    }
    Ok(frames)
}

pub(crate) fn calculate_progression(
    current: CharacterProgression,
    gained_exp: i64,
    money_delta: i64,
    class: i32,
) -> CharacterProgression {
    let old_level = current.level;
    let mut level = old_level;
    let mut exp = current.exp;
    let max_level = tera_assets::max_level();
    if gained_exp > 0 && level < max_level {
        exp = exp.saturating_add(gained_exp);
        while level < max_level {
            let Some(threshold) = tera_assets::exp_to_next(level.max(1)) else {
                break;
            };
            if exp < threshold {
                break;
            }
            exp -= threshold;
            level += 1;
        }
        if level == max_level {
            exp = 0;
        }
    }
    let vitals = if level > old_level {
        Vitals::from_saved(class, level, 0, i32::MAX)
    } else {
        Vitals::from_saved(class, level, current.hp, current.mp)
    };
    CharacterProgression {
        level,
        exp,
        hp: vitals.hp,
        mp: vitals.mp,
        money: current.money.saturating_add(money_delta).max(0),
    }
}

static LEDGER: std::sync::OnceLock<parking_lot::Mutex<std::io::LineWriter<std::fs::File>>> =
    std::sync::OnceLock::new();

pub fn enable_ledger() -> std::io::Result<()> {
    use std::io::Write;
    if let Some(path) = std::env::var_os("TERA_XP_TRACE_PATH") {
        let mut out = std::io::LineWriter::new(std::fs::File::create(path)?);
        writeln!(
            out,
            "character\tsource\tzone\tid\taward\tlevel\texp\ttotal\tremaining"
        )?;
        let _ = LEDGER.set(parking_lot::Mutex::new(out));
    }
    Ok(())
}

/// Only call after a successful database write. Never block gameplay on a trace error.
pub fn record(
    owner: i32,
    source: &str,
    zone: u16,
    id: i64,
    award: i64,
    state: CharacterProgression,
) {
    use std::io::Write;
    let Some(out) = LEDGER.get() else { return };
    let total = tera_assets::cumulative_exp(state.level, state.exp);
    let remaining = tera_assets::exp_to_next(state.level)
        .unwrap_or_default()
        .saturating_sub(state.exp)
        .max(0);
    if let Err(error) = writeln!(
        out.lock(),
        "{owner}\t{source}\t{zone}\t{id}\t{award}\t{}\t{}\t{total}\t{remaining}",
        state.level,
        state.exp
    ) {
        tracing::warn!(%error, "Cannot write XP ledger");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepstone_kill_and_quest_ledger() {
        // Replay the observed order of awards with recovered base kill values.
        // These totals describe the current model, not verified GF level targets.
        let kill =
            |zone, id, shape, level| tera_assets::monster_exp(zone, id, shape, level).unwrap();
        let mut state = CharacterProgression {
            level: 1,
            exp: 0,
            money: 0,
            hp: 100,
            mp: 50,
        };
        for amount in [
            198,
            kill(599, 124, 301600, 1),
            480,
            kill(827, 5017, 300930, 1),
            1165,
            kill(827, 5019, 300933, 2),
            1507,
            3100,
            1104,
            kill(828, 5006, 301750, 4),
            kill(828, 5011, 300740, 4),
            kill(828, 5000, 300722, 5),
        ] {
            state = calculate_progression(state, amount, 0, 0);
        }
        assert_eq!(
            (
                state.level,
                tera_assets::cumulative_exp(state.level, state.exp)
            ),
            (5, 11662)
        );
        assert_eq!(tera_assets::cumulative_exp(6, 0) - 11662, 338);
        state = calculate_progression(state, 7892, 0, 0);
        assert_eq!(
            (
                state.level,
                tera_assets::cumulative_exp(state.level, state.exp)
            ),
            (7, 19554)
        );
        assert_eq!(state.exp, 19554 - tera_assets::cumulative_exp(7, 0));
    }

    #[test]
    fn experience_crosses_exact_and_multiple_thresholds() {
        let first = tera_assets::exp_to_next(1).unwrap();
        let second = tera_assets::exp_to_next(2).unwrap();
        for (gained, level, exp) in [
            (first - 1, 1, first - 1),
            (first, 2, 0),
            (first + second + 3, 3, 3),
        ] {
            let current = CharacterProgression {
                level: 1,
                exp: 0,
                money: 10,
                hp: 100,
                mp: 50,
            };
            let next = calculate_progression(current, gained, 5, 0);
            assert_eq!((next.level, next.exp, next.money), (level, exp, 15));
            let expected = if level == 1 {
                (100, 50)
            } else {
                tera_database::class_max_vitals(0, level)
            };
            assert_eq!((next.hp, next.mp), expected);
        }
    }
}
