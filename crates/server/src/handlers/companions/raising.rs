// SPDX-License-Identifier: AGPL-3.0-only
//! The window in which items give a pet experience (contract 99). The server keeps the list and
//! tells what would come of it; nothing leaves the bag before the player agrees.

use std::sync::atomic::{AtomicI32, Ordering};

use tera_database::{Change, ChangeOutcome, Container, Spent, grown};

use super::*;

pub(crate) const CONTRACT: i32 = 99;
/// The places of the window.
const PLACES: usize = 8;
static NEXT_ID: AtomicI32 = AtomicI32::new(120_000);

/// An open window, the pet it is about and the items in it.
pub(crate) struct Raising {
    pub(crate) id: i32,
    pet: i64,
    items: Vec<Spent>,
}

impl Raising {
    /// Whether the window lists this stack.
    pub(crate) fn lists(&self, stack: StackRef) -> bool {
        let mut items = self.items.iter();
        items.any(|spent| stack.overlaps(StackRef::new(spent.db_id, spent.item)))
    }
}

/// Opens and closes the window. `None` for other contracts.
pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            open(db, &catalog, visit, request.Data).await.map(Some)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if items(visit, request.Id).is_none() {
                return Ok(Some(Vec::new()));
            }
            Ok(Some(vec![close(visit, request.Id)?]))
        }
        _ => Ok(None),
    }
}

/// The items of the open window `id`.
fn items(visit: &mut Visit, id: i32) -> Option<&mut Vec<Spent>> {
    let open = visit.contracts.raising.as_mut();
    open.filter(|open| open.id == id)
        .map(|open| &mut open.items)
}

fn close(visit: &mut Visit, id: i32) -> io::Result<Vec<u8>> {
    visit.contracts.raising = None;
    crate::handlers::enchanting::cancelled(visit, CONTRACT, id)
}

/// The pet of the open window, or why it does not grow.
async fn pet(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &Visit,
    id: i64,
) -> io::Result<Result<Companion, &'static str>> {
    let owner = visit.character().Id;
    let pet = with_database(db, move |store| {
        let now = store.clock().now();
        store.companion(owner, id, now).map_err(io::Error::other)
    })
    .await?;
    let kind = pet
        .as_ref()
        .and_then(|pet| catalog.companions.get(pet.template));
    Ok(match (pet, kind) {
        (Some(_), Some(kind)) if kind.partner => Err("SMT_CANNOT_PET_LEVELUP_SELECT_PARTNER"),
        (Some(pet), Some(kind)) if pet.level >= kind.max_level => Err("SMT_PET_LEVELUP_MAX_LEVEL"),
        (Some(pet), Some(_)) if pet.expires_at > 0 => Err("SMT_CANNOT_SELECT_PET_PERIOD"),
        (Some(pet), Some(_)) => Ok(pet),
        _ => Err("SMT_PET_LEVELUP_NOT_EXIST_PET"),
    })
}

async fn open(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    data: Vec<u8>,
) -> io::Result<Vec<Vec<u8>>> {
    let Ok(id) = <[u8; 8]>::try_from(data.as_slice()).map(i64::from_le_bytes) else {
        return Ok(Vec::new());
    };
    if !crate::handlers::enchanting::may_work(visit) {
        return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
    }
    if let Err(refusal) = pet(db, catalog, visit, id).await? {
        return system_message(refusal, &[]);
    }
    let contract = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.raising = Some(Raising {
        id: contract,
        pet: id,
        items: Vec::new(),
    });
    let contract = S_REQUEST_CONTRACT {
        SenderName: visit.character().Name.clone(),
        SenderId: visit.game_id(),
        Type: CONTRACT,
        Id: contract,
        Data: data,
        ..Default::default()
    };
    Ok(vec![contract.encode()?])
}

fn gained(catalog: &RuntimeCatalog, items: &[Spent]) -> i64 {
    let all = &catalog.companions.growth.experience;
    let worth = |spent: &Spent| all.get(&spent.item).copied().unwrap_or_default();
    let worth = items
        .iter()
        .map(|spent| i64::from(worth(spent)) * i64::from(spent.amount));
    worth.sum()
}

/// Level and experience of `pet` after `gained` more.
fn after(catalog: &RuntimeCatalog, pet: &Companion, gained: i64) -> (i32, i32) {
    let kind = catalog.companions.get(pet.template);
    let most = kind.map_or(pet.level, |kind| kind.max_level);
    grown(pet.level, pet.exp, gained, &catalog.companions.levels, most)
}

/// What the items in the window would do.
async fn preview(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(open) = &visit.contracts.raising else {
        return Ok(Vec::new());
    };
    let (id, items) = (open.id, open.items.clone());
    let pet = match pet(db, catalog, visit, open.pet).await? {
        Ok(pet) => pet,
        Err(refusal) => {
            let mut frames = system_message(refusal, &[])?;
            frames.push(close(visit, id)?);
            return Ok(frames);
        }
    };
    let gained = gained(catalog, &items);
    let (level, exp) = after(catalog, &pet, gained);
    let entries = items.iter().map(|spent| PetLevelUpItem {
        DbId: spent.db_id as u64,
        Item: spent.item as i32,
        Amount: spent.amount as i32,
    });
    let update = S_CONTRACT_PET_LEVEL_UP_ITEM_LIST_UPDATE {
        Items: entries.collect(),
        ContractId: id,
        CompanionId: pet.id as u64,
        OldLevel: pet.level,
        Level: level,
        Gained: gained.try_into().unwrap_or(i32::MAX),
        Exp: exp,
    };
    Ok(vec![update.encode()?])
}

pub(super) async fn add(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_PET_LEVEL_UP_ITEM_ADD_TO_LIST,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(listed) = items(visit, request.ContractId).cloned() else {
        return Ok(Vec::new());
    };
    let container = match request.Pocket {
        0 => Container::Inventory,
        1 => Container::Pocket,
        _ => return Ok(Vec::new()),
    };
    let owner = visit.character().Id;
    let bag = with_database(db.clone(), move |store| {
        store.items(owner, container).map_err(io::Error::other)
    })
    .await?;
    let mut bag = bag.into_iter();
    let found =
        bag.find(|item| item.position.slot == request.Slot && item.template as i32 == request.Item);
    let (Some(item), Ok(wanted @ 1..)) = (found, u32::try_from(request.Amount)) else {
        return Ok(Vec::new());
    };
    let known = &catalog.companions.growth.experience;
    if !known.contains_key(&item.template) || !item.state.crystals.is_empty() {
        return system_message("SMT_CANNOT_PET_LEVELUP_SELECT_ITEM", &[]);
    }
    let stack = StackRef::new(item.db_id, item.template);
    // The window itself holds what it lists already.
    let itself = visit.contracts.raising.take();
    let held = visit.contracts.holds(stack);
    visit.contracts.raising = itself;
    if held || visit.online().lock().offers(owner, stack) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    let place = listed.iter().position(|spent| spent.db_id == item.db_id);
    if place.is_none() && listed.len() >= PLACES {
        return system_message("SMT_CANNOT_PET_LEVELUP_SELECT_ITEM_FULL", &[]);
    }
    if let Some(listed) = items(visit, request.ContractId) {
        match place {
            Some(place) => {
                let amount = listed[place].amount.saturating_add(wanted);
                listed[place].amount = amount.min(item.amount);
            }
            None => listed.push(Spent {
                db_id: item.db_id,
                item: item.template,
                amount: wanted.min(item.amount),
            }),
        }
    }
    preview(db, &catalog, visit).await
}

pub(super) async fn remove(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_PET_LEVEL_UP_ITEM_REMOVE_FROM_LIST,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(listed) = items(visit, request.ContractId) else {
        return Ok(Vec::new());
    };
    let less = u32::try_from(request.Amount).unwrap_or_default();
    for spent in listed.iter_mut() {
        if spent.db_id == request.DbId as i64 {
            spent.amount = spent.amount.saturating_sub(less);
        }
    }
    listed.retain(|spent| spent.amount > 0);
    preview(db, &catalog, visit).await
}

/// Uses up the items in the window. It closes with that.
pub(super) async fn consume(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: C_REQUEST_PET_CONSUME_EXP_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let id = request.ContractId;
    let open = visit.contracts.raising.as_ref();
    let Some(open) = open.filter(|open| open.id == id && !open.items.is_empty()) else {
        return Ok(Vec::new());
    };
    let (pet_id, spent) = (open.pet, open.items.clone());
    if !crate::handlers::enchanting::may_work(visit) {
        let mut frames = system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[])?;
        frames.push(close(visit, id)?);
        return Ok(frames);
    }
    let gained = gained(&catalog, &spent);
    let (owner, rules) = (visit.character().Id, catalog.clone());
    let (tell, result) = std::sync::mpsc::channel();
    let outcome = with_database(db.clone(), move |store| {
        let now = store.clock().now();
        let decide = |companions: &[Companion]| {
            let pet = &companions[0];
            let (level, exp) = after(&rules, pet, gained);
            let kind = rules.companions.get(pet.template);
            let grows = kind.is_some_and(|kind| !kind.partner && pet.level < kind.max_level);
            if !grows || pet.expires_at > 0 {
                return Err(());
            }
            let _ = tell.send((pet.clone(), level, exp));
            Ok(Change {
                spent,
                changed: vec![Companion {
                    level,
                    exp,
                    ..pet.clone()
                }],
                ..Default::default()
            })
        };
        let outcome = store.change_companions(owner, &[pet_id], now, decide);
        outcome.map_err(io::Error::other)
    })
    .await?;
    let refusal = match outcome {
        ChangeOutcome::Done(_) => None,
        ChangeOutcome::NoItem => Some("SMT_PET_LEVELUP_NOT_EXIST_ITEM"),
        ChangeOutcome::Away => Some("SMT_CANNOT_TARGET_ADVENTURING_SERVANT"),
        _ => Some("SMT_CANNOT_CONTINUE_CONTRACT"),
    };
    if let Some(refusal) = refusal {
        let mut frames = system_message(refusal, &[])?;
        frames.push(close(visit, id)?);
        return Ok(frames);
    }
    let (Ok((before, level, exp)), Ok(more)) = (result.try_recv(), i32::try_from(gained)) else {
        return Ok(vec![close(visit, id)?]);
    };
    let kind = catalog.companions.get(before.template);
    let name = kind.map_or_else(String::new, |kind| shown_name(&before, kind));
    let grew = S_REQUEST_PET_CONSUME_EXP_ITEM {
        Success: true,
        CompanionId: before.id as u64,
        OldLevel: before.level,
        Level: level,
        Gained: more,
        Exp: exp,
    };
    let mut frames = vec![grew.encode()?];
    let more = more.to_string();
    let words = [("ServantName", name.as_str()), ("exp", more.as_str())];
    frames.extend(system_message("SMT_PET_LEVELUP_COMPLETE", &words)?);
    if level > before.level {
        let level = level.to_string();
        let words = [("ServantName", name.as_str()), ("level", level.as_str())];
        frames.extend(system_message("SMT_PET_LEVELUP", &words)?);
    }
    if visit.companion_id() == Some(before.id as u64) {
        visit.change_companion(|actor| actor.Level = level);
    }
    frames.push(close(visit, id)?);
    frames.extend(growth::refresh(db, catalog, visit).await?);
    Ok(frames)
}
