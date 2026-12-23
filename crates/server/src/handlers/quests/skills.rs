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
/// only the highest rank of each active skill family, and the passivities of skill polishing. The
/// notices of locked skill categories and the ends of those learned for some days follow it.
pub async fn skills(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let current = current_skills(db.clone(), &catalog, visit).await?;
    let polishing = visit.polishing_passives().iter();
    let list = |(id, active): (u64, bool)| SkillListEntry {
        Id: id,
        Active: active,
    };
    let list = S_SKILL_LIST {
        Skills: current
            .iter()
            .copied()
            .chain(polishing.map(|&id| (id as u64, false)))
            .map(list)
            .collect(),
    };
    let mut frames = vec![list.encode()?];
    visit.startable = Some(Startable::of(&catalog, visit, &current));
    frames.extend(crate::inventory::lifetimes::skill_periods(db.clone(), visit).await?);
    frames.extend(visit.locked_category_notices()?);
    let owner = visit.character().Id;
    let learned = with_database(db, move |store| {
        store.learned_skills(owner).map_err(io::Error::other)
    })
    .await?;
    frames.extend(visit.update_learned(learned)?);
    Ok(frames)
}

/// The skills a character may start, kept from the last skill list.
pub struct Startable {
    /// The level they belong to: a new one may grant more.
    level: i32,
    /// `None` when the catalog does not know what the class learns.
    pub(crate) skills: Option<HashSet<u32>>,
    /// The active skills the character has learned, at their current ranks.
    pub learned: Vec<u32>,
}

impl Startable {
    fn of(catalog: &RuntimeCatalog, visit: &Visit, current: &[(u64, bool)]) -> Self {
        let character = visit.character();
        let active = current.iter().filter(|(_, active)| *active);
        let learned: Vec<_> = active
            .filter_map(|&(id, _)| u32::try_from(id).ok())
            .collect();
        Self {
            level: character.Level,
            skills: catalog.knows_active_skills(character.Class).then(|| {
                catalog.combat.startable_skills(
                    visit.template_id(),
                    learned.iter().copied().chain(visit.unlocked_skills()),
                )
            }),
            learned,
        }
    }
}

/// Whether the character may start `skill`: one it learned at its current rank, or one that
/// such a skill leads to.
pub(crate) async fn may_start(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    skill: u32,
) -> io::Result<bool> {
    let level = visit.character().Level;
    if visit
        .startable
        .as_ref()
        .is_none_or(|known| known.level != level)
    {
        let current = current_skills(db, catalog, visit).await?;
        visit.startable = Some(Startable::of(catalog, visit, &current));
    }
    let known = visit.startable.as_ref().and_then(|it| it.skills.as_ref());
    Ok(known.is_none_or(|skills| skills.contains(&skill)))
}

/// Granted and learned skills, each active one at its highest rank, and whether it is active.
pub(crate) async fn current_skills(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &Visit,
) -> io::Result<Vec<(u64, bool)>> {
    let character = visit.character();
    let owner = character.Id;
    let (class, race, gender) = (character.Class, character.Race, character.Gender);
    let skills = catalog.granted_skills(class, character.Level, visit.template_id(), race, gender);
    let catalog = catalog.clone();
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
        Ok(tera_datacenter::current_ranks(combined))
    })
    .await
}

/// Those of `lessons` the character has had: recipes, and skills of that rank or a higher one.
pub(crate) async fn known_lessons(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &Visit,
    mut lessons: Vec<u32>,
) -> io::Result<Vec<u32>> {
    let skills = current_skills(db.clone(), catalog, visit).await?;
    let owner = visit.character().Id;
    let recipes = with_database(db, move |store| {
        store.recipes(owner).map_err(io::Error::other)
    })
    .await?;
    let knows = |lesson: u32, (id, active): (u64, bool)| {
        let id = crate::combat::skill_template(id);
        let rank = |id: u32| tera_datacenter::skill_rank_key(u64::from(id));
        id == lesson || active && id > lesson && rank(id) == rank(lesson)
    };
    lessons.retain(|&lesson| {
        recipes.iter().any(|known| known.id as u32 == lesson)
            || skills.iter().any(|&skill| knows(lesson, skill))
    });
    Ok(lessons)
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
    frames.extend(crate::handlers::glyphs::settle(db.clone(), &catalog, visit).await?);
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
