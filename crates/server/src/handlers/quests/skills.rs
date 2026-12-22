// SPDX-License-Identifier: AGPL-3.0-only
//! Player skill list synchronization (`S_SKILL_LIST`) and manual skill learning
//! (`C_SKILL_LEARN_REQUEST` -> `S_SKILL_LEARN_RESULT`).

use std::{collections::HashSet, io, sync::Arc};

use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::*, wire::Packet};

use crate::{
    persistence::{Database, with_database},
    world::Visit,
};

/// Builds `S_SKILL_LIST` combining level-granted skills with manually learned skills, keeping
/// only the highest rank of each active skill family. The notices of locked skill categories
/// follow it.
pub async fn skills(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let character = visit.character();
    let owner = character.Id;
    let (class, race, gender) = (character.Class, character.Race, character.Gender);
    let locked = visit.locked_category_notices()?;
    let skills = catalog.granted_skills(class, character.Level, visit.template_id(), race, gender);
    with_database(db, move |db| {
        let mut present: HashSet<_> = skills.iter().map(|&(id, _)| id).collect();
        let learned = db.learned_skills(owner).map_err(io::Error::other)?;
        let combined: Vec<_> = skills
            .into_iter()
            .chain(
                learned
                    .into_iter()
                    .filter(|&id| present.insert(id))
                    .map(|id| (id, catalog.skill_is_active(class, race, gender, id))),
            )
            .collect();
        let skills = tera_datacenter::current_ranks(combined)
            .into_iter()
            .map(|(id, active)| SkillListEntry {
                Id: id,
                Active: active,
            })
            .collect();
        let mut frames = vec![S_SKILL_LIST { Skills: skills }.encode()?];
        frames.extend(locked);
        Ok(frames)
    })
    .await
}

/// Handles `C_SKILL_LEARN_REQUEST`: validates level, prerequisite rank, and gold cost, persists
/// the learned skill, broadcasts `S_SKILL_LEARN_RESULT` followed by skill list, inventory, and
/// crest refreshes, and credits any quest condition task waiting for the skill.
pub(super) async fn learn_skill(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    packet: &[u8],
) -> io::Result<Vec<Vec<u8>>> {
    let Ok(request) = C_SKILL_LEARN_REQUEST::decode(packet) else {
        return Ok(Vec::new());
    };
    if request.Id == 0 {
        return Ok(Vec::new());
    }
    let owner = visit.character().Id;
    let skill_id = u64::from(request.Id);
    let character = visit.character();
    let (class, level, race, gender, template) = (
        character.Class,
        character.Level,
        character.Race,
        character.Gender,
        visit.template_id(),
    );
    let (cost, prev_skill_id) = if catalog.has_class_skills() {
        let Some(entry) = catalog.skill_learn_entry(class, race, gender, skill_id) else {
            return Ok(vec![
                S_SKILL_LEARN_RESULT {
                    Success: false,
                    ..Default::default()
                }
                .encode()?,
            ]);
        };
        if entry.required_level > level {
            return Ok(vec![
                S_SKILL_LEARN_RESULT {
                    Success: false,
                    ..Default::default()
                }
                .encode()?,
            ]);
        }
        (i64::from(entry.cost), entry.prev_skill_id)
    } else {
        (0, 0)
    };
    let granted: HashSet<u64> = if prev_skill_id != 0 {
        catalog
            .granted_skills(class, level, template, race, gender)
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    } else {
        HashSet::new()
    };
    let unlocked = with_database(db.clone(), move |db| {
        if prev_skill_id != 0 && !granted.contains(&prev_skill_id) {
            let learned = db.learned_skills(owner).map_err(io::Error::other)?;
            if !learned.contains(&prev_skill_id) {
                return Ok(false);
            }
        }
        db.learn_skill_with_cost(owner, skill_id, cost)
            .map_err(io::Error::other)
    })
    .await?;
    if !unlocked {
        return Ok(vec![
            S_SKILL_LEARN_RESULT {
                Success: false,
                ..Default::default()
            }
            .encode()?,
        ]);
    }
    // A manual purchase announces the rank before refreshing skills, inventory and glyphs.
    let mut frames = vec![
        S_SKILL_LEARN_RESULT {
            Success: true,
            OldSkill: u32::try_from(prev_skill_id).unwrap_or(0),
            NewSkill: request.Id,
            ..Default::default()
        }
        .encode()?,
    ];
    frames.extend(skills(db.clone(), catalog.clone(), visit).await?);
    frames.extend(crate::inventory::initial(db.clone(), catalog.clone(), visit).await?);
    frames.push(crate::services::crest_info(db.clone(), owner).await?);
    // Condition tasks waiting for this skill complete when it is learned.
    let learned = crate::combat::skill_template(u64::from(request.Id));
    frames.extend(
        crate::quests::credit_objectives(db, catalog, visit, move |_, task| {
            task.learned_skill_credits(learned)
        })
        .await?,
    );
    Ok(frames)
}
