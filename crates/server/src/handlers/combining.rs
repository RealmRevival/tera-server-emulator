// SPDX-License-Identifier: AGPL-3.0-only
//! Combining items outside of quests: the recipe that a start item names (`ItemMixData`). It
//! begins with a right-click on that item, or by dropping a material on it, and runs through the
//! contract of [`super::consumables`].

use std::{io, sync::Arc};

use tera_database::{Combined, Container, Item};
use tera_datacenter::{ItemMix, RuntimeCatalog};

use super::{
    boxes::is_free,
    consumables::{Work, prepare},
    dismantling::play,
};
use crate::{
    damage::{Roll, SplitMix},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

/// Whether the character may combine now; otherwise what it is told.
fn refusal(
    catalog: &RuntimeCatalog,
    visit: &Visit,
    item: u32,
    mix: &ItemMix,
) -> Option<&'static str> {
    // What a quest wants used would be missing at its step.
    if !is_free(visit) || catalog.is_used_by_quests(item) {
        return Some("SMT_CANT_ITEMMIX_NOW_QUEST_TASK");
    }
    if !crate::item_sections::allows(visit, item) {
        return Some("SMT_CANT_USE_ITEM_MISS_AREA");
    }
    let (owner, players) = (visit.character().Id, visit.online().lock());
    let mut kinds = mix.materials.iter().map(|&(kind, _)| kind).chain([item]);
    // Materials come from any stack of a kind.
    let used = kinds.any(|kind| {
        let stack = StackRef::new(0, kind);
        visit.contracts.holds(stack) || players.offers(owner, stack)
    });
    used.then_some("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT")
}

/// Begins to combine `times` with `item`, in one go; `None` when it starts no recipe.
pub(crate) async fn begin(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (item, instance): (u32, Option<i64>),
    times: u32,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let Some(mix) = catalog.items.mix(item) else {
        return Ok(None);
    };
    let busy = visit.contracts.pending_recipe.is_some() || visit.contracts.crafting.is_some();
    if busy || visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    if let Some(message) = refusal(catalog, visit, item, mix) {
        return system_message(message, &[]).map(Some);
    }
    let owner = visit.character().Id;
    let bag = with_database(db, move |store| {
        store
            .items(owner, Container::Inventory)
            .map_err(io::Error::other)
    })
    .await?;
    let start = bag.iter().find(|held| {
        held.template == item && instance.is_none_or(|instance| instance == held.db_id)
    });
    let Some(start) = start else {
        return Ok(Some(Vec::new()));
    };
    let enough = mix.takes(item).into_iter().all(|(kind, amount)| {
        let plain = |held: &&Item| held.enchant == 0 && held.state.crystals.is_empty();
        let held = bag.iter().filter(|held| held.template == kind);
        let held = held.filter(|held| kind == item || plain(held));
        held.map(|held| u64::from(held.amount)).sum::<u64>() >= u64::from(amount) * u64::from(times)
    });
    if !enough {
        return system_message("SMT_ITEM_MIX_NEED_METERIAL", &[]).map(Some);
    }
    let work = Work {
        item,
        item_instance: start.db_id,
        times,
        task: None,
        motion: mix.social,
        duration_ms: mix.duration_ms,
    };
    prepare(visit, work, true).map(Some)
}

/// Combines at the end of the time, each time with a draw of its own; whether any worked, and
/// what follows. Everything is checked
/// again: the player may have done anything meanwhile.
pub(super) async fn finish(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (item, instance): (u32, i64),
    times: u32,
) -> io::Result<(bool, Vec<Vec<u8>>)> {
    let Some(mix) = catalog.items.mix(item) else {
        return Ok((false, Vec::new()));
    };
    if let Some(message) = refusal(&catalog, visit, item, mix) {
        return Ok((false, system_message(message, &[])?));
    }
    let owner = visit.character().Id;
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let worked = (0..times).filter(|_| rng.unit() < mix.chance).count() as u32;
    let made = |of: Option<(u32, u32)>, times: u32| -> Option<Vec<(u32, u32)>> {
        let goods = of.filter(|_| times > 0).into_iter();
        goods
            .map(|(good, amount)| Some((good, amount.checked_mul(times)?)))
            .collect()
    };
    let both = |results: u32, failures: u32| {
        let results = made(Some(mix.result), results)?;
        Some([results, made(mix.failure, failures)?].concat())
    };
    // Whatever may come out has to fit: of several draws the results and what failures leave.
    let outcomes: Option<Vec<_>> = match (mix.chance < 1.0, times) {
        (false, _) => [both(times, 0)].into_iter().collect(),
        (true, 1) => [both(1, 0), both(0, 1)].into_iter().collect(),
        (true, _) => [both(times, times)].into_iter().collect(),
    };
    // The one that was used goes first, further ones from any stack.
    let further = mix.uses_start.then_some((item, times - 1));
    let materials = made_of(&mix.materials, times);
    let (Some(outcomes), Some(goods), Some(mut materials)) =
        (outcomes, both(worked, times - worked), materials)
    else {
        return Ok((false, Vec::new()));
    };
    materials.extend(further.filter(|&(_, amount)| amount > 0));
    let succeeded = worked > 0;
    let tool = mix.uses_start.then_some((item, instance));
    let given = goods.clone();
    let combined = with_database(db.clone(), move |store| {
        store
            .combine(owner, tool, &materials, &given, &outcomes)
            .map_err(io::Error::other)
    })
    .await?;
    match combined {
        Combined::Missing => Ok((false, system_message("SMT_ITEM_MIX_NEED_METERIAL", &[])?)),
        Combined::Full => Ok((false, system_message("SMT_INVEN_FULL", &[])?)),
        Combined::Done => {
            let name = &visit.character().Name;
            let mut frames = goods
                .iter()
                .map(|&(good, amount)| {
                    crate::combat::loot::loot_item_popup(&catalog, name, good, amount as i32)
                })
                .collect::<io::Result<Vec<_>>>()?;
            frames.extend(inventory::initial(db, catalog.clone(), visit).await?);
            let message = if succeeded {
                "SMT_ITEM_MIX_SUCCESS"
            } else {
                "SMT_ITEM_MIX_FAILED"
            };
            frames.extend(system_message(message, &[])?);
            let motion = mix.ends[usize::from(!succeeded)];
            if motion != 0 {
                frames.push(play(visit, motion)?);
            }
            Ok((succeeded, frames))
        }
    }
}

/// `materials` for combining `times`; `None` beyond what can be counted.
fn made_of(materials: &[(u32, u32)], times: u32) -> Option<Vec<(u32, u32)>> {
    let all = materials.iter();
    all.map(|&(kind, amount)| Some((kind, amount.checked_mul(times)?)))
        .collect()
}
