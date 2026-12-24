// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

pub(super) fn apply_quest_items(
    tx: &impl WriteScope,
    owner: i32,
    changes: &[QuestItemChange],
) -> Result<bool> {
    for change in changes {
        let applied = match change.mode {
            QuestItemMode::Exact => apply_delta(tx, owner, change.item, change.amount)?,
            QuestItemMode::RestoreMissing { bound } => {
                restore_missing(tx, owner, change.item, change.amount, bound)?
            }
            QuestItemMode::Gift { quest } => {
                let first = tx.execute(
                    "INSERT OR IGNORE INTO quest_gifts (owner,quest_id,item_id) VALUES (?1,?2,?3)",
                    params![owner, quest, change.item],
                )? == 1;
                !first || apply_delta(tx, owner, change.item, change.amount)?
            }
            QuestItemMode::DiscardOwned => {
                discard_owned(tx, owner, change.item, change.amount.unsigned_abs())?
            }
        };
        if !applied {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn apply_effects(
    tx: &impl WriteScope,
    owner: i32,
    effects: &QuestEffects,
    now: i64,
) -> Result<bool> {
    if !apply_quest_items(tx, owner, &effects.items)? {
        return Ok(false);
    }
    if let Some(progression) = &effects.progression {
        crate::guilds::growth::member_level(tx, owner, progression.level, now)?;
    }
    if let Some(progression) = &effects.progression
        && (!(1..=70).contains(&progression.level)
            || progression.exp < 0
            || progression.hp < 0
            || progression.mp < 0
            || progression.money < 0
            || tx.execute(
                "UPDATE characters SET level=?2,exp=?3,hp=?4,mp=?5,money=?6 WHERE id=?1",
                params![
                    owner,
                    progression.level,
                    progression.exp,
                    progression.hp,
                    progression.mp,
                    progression.money
                ],
            )? != 1)
    {
        return Ok(false);
    }
    if let Some(travel) = &effects.travel
        && (travel.zone <= 0
            || !travel.xyz.iter().all(|value| value.abs() <= 1_000_000.0)
            || tx.execute(
                "UPDATE characters SET zone_id=?2,x=?3,y=?4,z=?5,heading=?6 WHERE id=?1",
                params![
                    owner,
                    travel.zone,
                    travel.xyz[0],
                    travel.xyz[1],
                    travel.xyz[2],
                    travel.heading
                ],
            )? != 1)
    {
        return Ok(false);
    }
    if let Some(ep) = &effects.ep {
        crate::ep::replace(tx, owner, ep)?;
    }
    if effects.polishing_exp > 0 {
        crate::polishing::add_exp(tx, owner, effects.polishing_exp)?;
    }
    Ok(true)
}
