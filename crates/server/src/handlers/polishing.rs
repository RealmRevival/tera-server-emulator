// SPDX-License-Identifier: AGPL-3.0-only
//! Skill polishing, "skill advancement" in the client: experience gives points, points pay for the
//! levels of a skill, and other skills get one of three options (contracts 97 and 98).

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_assets::{PolishingSource, effects::AbnormalityEffectType, skill_polishing_progress};
use tera_database::{OwnedPolishing, PolishingOutcome, PolishingPurchase, PolishingState};
use tera_datacenter::{PolishingEffect, RuntimeCatalog, SkillPolishing};
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    persistence::{Database, with_database},
    quests::skills,
    social::system_message,
    world::{StackRef, Visit},
};

const UNLOCK_CONTRACT: i32 = 97;
const UPGRADE_CONTRACT: i32 = 98;
static NEXT_ID: AtomicI32 = AtomicI32::new(60_000);

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let frames = match code {
        opcode::C_REQUEST_CONTRACT => {
            let kind = C_REQUEST_CONTRACT::decode(packet)?.Type;
            if !matches!(kind, UNLOCK_CONTRACT | UPGRADE_CONTRACT) {
                return Ok(None);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.polishing = Some((kind, id));
            let contract = S_REQUEST_CONTRACT {
                SenderName: visit.character().Name.clone(),
                SenderId: visit.game_id(),
                Type: kind,
                Id: id,
                ..Default::default()
            };
            vec![contract.encode()?]
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if !matches!(request.Type, UNLOCK_CONTRACT | UPGRADE_CONTRACT) {
                return Ok(None);
            }
            if visit.contracts.polishing == Some((request.Type, request.Id)) {
                cancel_contract(visit)?
            } else {
                Vec::new()
            }
        }
        opcode::C_RQ_SKILL_POLISHING_UPGRADE_LEVEL => {
            let request = C_RQ_SKILL_POLISHING_UPGRADE_LEVEL::decode(packet)?;
            let wanted = (request.Polishing, request.Effect, request.Material);
            buy(db, catalog, visit, UPGRADE_CONTRACT, wanted).await?
        }
        opcode::C_RQ_SKILL_POLISHING_UNLOCK_OPTION => {
            let request = C_RQ_SKILL_POLISHING_UNLOCK_OPTION::decode(packet)?;
            let wanted = (request.Polishing, request.Effect, request.Material);
            buy(db, catalog, visit, UNLOCK_CONTRACT, wanted).await?
        }
        opcode::C_RQ_SKILL_POLISHING_CHANGE_OPTION => {
            let request = C_RQ_SKILL_POLISHING_CHANGE_OPTION::decode(packet)?;
            change_option(db, catalog, visit, &request).await?
        }
        _ => return Ok(None),
    };
    Ok(Some(frames))
}

/// What the character has, for the window: also asked for before it stands in the world.
pub(crate) fn state(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    code: u16,
) -> io::Result<Vec<Vec<u8>>> {
    let state = visit.polishing();
    Ok(match code {
        opcode::C_RQ_SKILL_POLISHING_LIST => vec![list(catalog, state).encode()?],
        opcode::C_RQ_SKILL_POLISHING_EXP_INFO => vec![exp_info(catalog, state).encode()?],
        _ => Vec::new(),
    })
}

/// Ends the open polishing contract, if any.
fn cancel_contract(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let Some((kind, id)) = visit.contracts.polishing.take() else {
        return Ok(Vec::new());
    };
    Ok(vec![super::enchanting::cancelled(visit, kind, id)?])
}

fn list(catalog: &RuntimeCatalog, state: &PolishingState) -> S_RP_SKILL_POLISHING_LIST {
    let mut list = S_RP_SKILL_POLISHING_LIST::default();
    for owned in &state.owned {
        let Some(polishing) = catalog.skill_polishing(owned.polishing) else {
            continue;
        };
        if polishing.option {
            list.Options.push(SkillPolishingOption {
                Polishing: owned.polishing,
                Effect: owned.effect,
                Active: owned.active,
            });
        } else {
            list.Levels.push(SkillPolishingLevel {
                Polishing: owned.polishing,
                Effect: owned.effect,
            });
        }
    }
    list
}

fn exp_info(catalog: &RuntimeCatalog, state: &PolishingState) -> S_RP_SKILL_POLISHING_EXP_INFO {
    let progress = skill_polishing_progress(state.exp);
    S_RP_SKILL_POLISHING_EXP_INFO {
        PointsLeft: progress.points - spent_points(catalog, state),
        PointsEarned: progress.points,
        Level: progress.level,
        Exp: progress.exp,
        PreviousLevelExp: progress.from,
        NextLevelExp: progress.to,
    }
}

/// The points in the levels and options of `state`. A level contains the ones before it.
fn spent_points(catalog: &RuntimeCatalog, state: &PolishingState) -> i32 {
    let spent = |owned: &OwnedPolishing| -> Option<i32> {
        let polishing = catalog.skill_polishing(owned.polishing)?;
        let effect = polishing.effect(owned.effect)?;
        if polishing.option {
            return Some(effect.points);
        }
        let reached = polishing
            .effects
            .iter()
            .filter(|below| below.level <= effect.level);
        Some(reached.map(|below| below.points).sum())
    };
    state.owned.iter().filter_map(spent).sum()
}

/// Whether `state` leaves room for `effect`: enough points, and it is the next level or an option
/// not unlocked yet.
fn affordable(
    catalog: &RuntimeCatalog,
    state: &PolishingState,
    polishing: &SkillPolishing,
    effect: &PolishingEffect,
) -> bool {
    let next = if polishing.option {
        !state.owns(polishing.id, effect.id)
    } else {
        let current = state
            .active(polishing.id)
            .and_then(|id| polishing.effect(id))
            .map_or(0, |current| current.level);
        effect.level == current + 1
    };
    let earned = skill_polishing_progress(state.exp).points;
    next && earned - spent_points(catalog, state) >= effect.points
}

/// Money and items of `effect`: the listed price, or a scroll with or without the materials.
fn cost(
    polishing: &SkillPolishing,
    effect: &PolishingEffect,
    material: i32,
) -> Option<(i64, Vec<(u32, u32)>)> {
    let scroll = |needs_materials| {
        let mut scrolls = polishing.scrolls.iter();
        let scroll = scrolls.find(|scroll| scroll.needs_materials == needs_materials)?;
        Some((scroll.item_id, 1))
    };
    let mut items: Vec<(u32, u32)> = effect
        .items
        .iter()
        .map(|item| (item.item_id, item.amount.max(0) as u32))
        .collect();
    match material {
        1 => Some((effect.money, items)),
        2 => {
            items.push(scroll(true)?);
            Some((0, items))
        }
        3 => Some((0, vec![scroll(false)?])),
        _ => None,
    }
}

/// Buys the next level or an option. What the character may not have or cannot pay ends the
/// contract; the client does not offer it.
async fn buy(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    contract: i32,
    (id, wanted, material): (i32, i32, i32),
) -> io::Result<Vec<Vec<u8>>> {
    let open = visit.contracts.polishing;
    if open.is_none_or(|(kind, _)| kind != contract) {
        return Ok(Vec::new());
    }
    let option = contract == UNLOCK_CONTRACT;
    let Some((polishing, effect)) = open_polishing(&db, &catalog, visit, id)
        .await?
        .filter(|polishing| polishing.option == option)
        .and_then(|polishing| Some((polishing, polishing.effect(wanted)?)))
    else {
        return cancel_contract(visit);
    };
    if option && let Some(mut frames) = option_locked(&catalog, visit, polishing, Some(wanted))? {
        frames.extend(cancel_contract(visit)?);
        return Ok(frames);
    }
    let Some((price, materials)) = cost(polishing, effect, material) else {
        return cancel_contract(visit);
    };
    // Copies come from any stack, so what a letter holds blocks all of them.
    let attached = |&(item, _): &(u32, u32)| visit.contracts.attached(StackRef::new(0, item));
    if materials.iter().any(attached) {
        return cancel_contract(visit);
    }
    let owner = visit.character().Id;
    let (polishing, effect) = (polishing.clone(), effect.clone());
    let cat = catalog.clone();
    let outcome = with_database(db.clone(), move |store| {
        let purchase = PolishingPurchase {
            polishing: id,
            effect: wanted,
            option,
            price,
            materials: &materials,
        };
        store
            .buy_polishing(owner, &purchase, |state| {
                affordable(&cat, state, &polishing, &effect)
            })
            .map_err(io::Error::other)
    })
    .await?;
    if outcome != PolishingOutcome::Bought {
        return cancel_contract(visit);
    }
    let answer = if option {
        S_RP_SKILL_POLISHING_UNLOCK_OPTION {
            Polishing: id,
            Effect: wanted,
        }
        .encode()?
    } else {
        S_RP_SKILL_POLISHING_UPGRADE_LEVEL {
            Polishing: id,
            Effect: wanted,
        }
        .encode()?
    };
    let mut frames = vec![answer];
    frames.extend(changed(db.clone(), catalog.clone(), visit).await?);
    frames.push(exp_info(&catalog, visit.polishing()).encode()?);
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(frames)
}

/// The polishing `id` when the character may work on it: of its class, at its level, and with a
/// skill of its category learned.
async fn open_polishing<'a>(
    db: &Database,
    catalog: &'a Arc<RuntimeCatalog>,
    visit: &Visit,
    id: i32,
) -> io::Result<Option<&'a SkillPolishing>> {
    let character = visit.character();
    let Some(polishing) = catalog.skill_polishing(id).filter(|polishing| {
        polishing.character_class == character.Class && polishing.required_level <= character.Level
    }) else {
        return Ok(None);
    };
    let template = visit.template_id();
    let learned = skills::current_skills(db.clone(), catalog, visit).await?;
    let known = learned.into_iter().any(|(skill, _)| {
        u32::try_from(skill)
            .ok()
            .and_then(|skill| catalog.combat.player_skill(template, skill))
            .is_some_and(|skill| skill.categories.contains(&polishing.skill_category))
    });
    Ok(known.then_some(polishing))
}

/// Why the options of `polishing` cannot change to `wanted` now: in combat, while a skill that
/// either option replaces or brings cools down, or, without a message because the client shows its
/// own, while an abnormality of a listed kind runs.
fn option_locked(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    polishing: &SkillPolishing,
    wanted: Option<i32>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if visit.combat.in_combat() {
        return system_message("SMT_SKILL_POLISHING_OPTION_CHANGE_FAIL_ON_BATTLE", &[]).map(Some);
    }
    let held = visit.running_abnormalities().any(|(id, ..)| {
        let kind = catalog.abnormality_stats(id).kind;
        polishing.abnormality_kinds.contains(&kind)
    });
    if held {
        return Ok(Some(Vec::new()));
    }
    let cooling = visit
        .polishing()
        .active(polishing.id)
        .into_iter()
        .chain(wanted)
        .filter_map(|id| polishing.effect(id))
        .flat_map(|effect| &effect.passivities)
        .flat_map(|&passivity| catalog.replaced_skills(passivity))
        .any(|skill| visit.skill_cooling(skill));
    if cooling {
        return system_message("SMT_CANT_DOING_SKILLCOOLTIME_NOTCHANGE_OPTION", &[]).map(Some);
    }
    Ok(None)
}

/// Turns an unlocked option on or the active one off. It costs nothing.
async fn change_option(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: &C_RQ_SKILL_POLISHING_CHANGE_OPTION,
) -> io::Result<Vec<Vec<u8>>> {
    let (id, effect, on) = (request.Polishing, request.Effect, request.Active);
    let class = visit.character().Class;
    let Some(polishing) = catalog
        .skill_polishing(id)
        .filter(|polishing| polishing.option && polishing.character_class == class)
    else {
        return Ok(Vec::new());
    };
    if let Some(frames) = option_locked(&catalog, visit, polishing, on.then_some(effect))? {
        return Ok(frames);
    }
    let owner = visit.character().Id;
    let switched = with_database(db.clone(), move |store| {
        store
            .switch_polishing_option(owner, id, effect, on)
            .map_err(io::Error::other)
    })
    .await?;
    if !switched {
        return Ok(Vec::new());
    }
    let answer = S_RP_SKILL_POLISHING_CHANGE_OPTION {
        Polishing: id,
        Effect: effect,
    };
    let mut frames = vec![answer.encode()?];
    frames.extend(changed(db, catalog, visit).await?);
    Ok(frames)
}

/// New passivities work at once: the stats and the skill list go out again.
async fn changed(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    visit.refresh_stat_inputs().await?;
    let mut frames = vec![visit.build_stat_update().encode()?];
    frames.extend(skills::skills(db, catalog, visit).await?);
    Ok(frames)
}

/// Shows skill polishing experience already written to the database. The client announces the
/// experience and the points itself.
pub(crate) async fn gained(
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let before = skill_polishing_progress(visit.polishing().exp).level;
    visit.refresh_stat_inputs().await?;
    let info = exp_info(catalog, visit.polishing());
    let mut frames = vec![info.encode()?];
    if info.Level > before {
        let notice = S_NOTIFY_USER_SKILL_POLISHING_LEVEL_UP {
            GameId: visit.game_id(),
        }
        .encode()?;
        visit.broadcast_space_except(&notice);
        frames.push(notice);
    }
    Ok(frames)
}

/// Gives `amount` experience that somebody picked up, with the boosts of the player.
pub(crate) async fn found(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    amount: i64,
) -> io::Result<Vec<Vec<u8>>> {
    let amount = visit.boosted(amount, AbnormalityEffectType::PolishingExp);
    gain(db, catalog, visit, amount).await
}

/// Gives `amount` experience.
pub(crate) async fn gain(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    amount: i64,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    with_database(db, move |store| {
        store
            .add_polishing_exp(owner, amount)
            .map_err(io::Error::other)
    })
    .await?;
    gained(catalog, visit).await
}

/// Uses an experience item from the bag; `None` when `item` is not one.
pub(crate) async fn use_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(gives) = tera_assets::skill_polishing_item(item)
        .filter(|gives| gives.source == PolishingSource::Use)
    else {
        return Ok(None);
    };
    if visit.vitals().hp <= 0 || visit.character().Level < gives.level {
        return Ok(Some(Vec::new()));
    }
    let owner = visit.character().Id;
    let used = with_database(db.clone(), move |store| {
        store
            .use_polishing_item(owner, item, instance, gives.exp)
            .map_err(io::Error::other)
    })
    .await?;
    if used.is_none() {
        return Ok(Some(Vec::new()));
    }
    let mut frames = gained(&catalog, visit).await?;
    frames.extend(inventory::initial(db, catalog, visit).await?);
    Ok(Some(frames))
}
