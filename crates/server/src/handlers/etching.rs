// SPDX-License-Identifier: AGPL-3.0-only
//! Etchings (`EnchantSeal` items): using one on a piece of gear gives that gear more effects. The
//! client asks the player first, then sends an ordinary item use with the gear as its target.

use std::{io, sync::Arc};

use tera_database::{Container, EtchOutcome, Item};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{packets::S_ENCHANT_SCROLL_RESULT, wire::Packet};

use super::enchanting::may_work;
use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

/// Why `gear` does not take the etching `item`, if so.
fn refusal(catalog: &RuntimeCatalog, item: u32, gear: &Item) -> Option<&'static str> {
    let items = &catalog.items;
    if items.slot(gear.template) != items.etching_slot(item) {
        Some("SMT_CANNOT_USE_ENCHANTSCROLL")
    } else if gear.state.traits.unidentified != 0 {
        Some("SMT_CANNOT_USE_ENCHANTSCROLL_EQUIP_UNIDENTIFY")
    } else if items.wearers(item).level > items.wearers(gear.template).level {
        Some("SMT_CANNOT_USE_ENCHANTSCROLL_EQUIP_LEVEL")
    } else {
        None
    }
}

/// Puts the etching `item` on the gear `target`; `None` when it is no etching, or one whose
/// effects are not known.
pub(crate) async fn use_item(
    db: Database,
    catalog: &Arc<RuntimeCatalog>,
    visit: &mut Visit,
    (item, instance): (u32, Option<i64>),
    target: u64,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    if catalog.items.etching_slot(item).is_none()
        || tera_assets::etching_passivities(item).is_empty()
    {
        return Ok(None);
    }
    if !may_work(visit) {
        return system_message("SMT_CANT_USE_ITEM_NOW", &[]).map(Some);
    }
    let owner = visit.character().Id;
    let Ok(target) = i64::try_from(target) else {
        return Ok(Some(Vec::new()));
    };
    let gear = with_database(db.clone(), move |store| {
        store.item(owner, target).map_err(io::Error::other)
    })
    .await?;
    let usable = |gear: &Item| {
        let at = gear.position.container;
        matches!(at, Container::Inventory | Container::Equipment)
    };
    let Some(gear) = gear.filter(usable) else {
        return Ok(Some(Vec::new()));
    };
    let stacks = [
        StackRef::new(instance.unwrap_or(0), item),
        StackRef::new(gear.db_id, gear.template),
    ];
    let used = |stack| visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack);
    if stacks.into_iter().any(used) {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]).map(Some);
    }
    if let Some(message) = refusal(catalog, item, &gear) {
        return system_message(message, &[]).map(Some);
    }
    let time = catalog.etching_time(item);
    let kind = gear.template;
    let etched = with_database(db.clone(), move |store| {
        store
            .etch(owner, (item, instance), (kind, target), time)
            .map_err(io::Error::other)
    })
    .await?;
    if etched != EtchOutcome::Etched {
        return Ok(Some(Vec::new()));
    }
    let worn = gear.position.container == Container::Equipment;
    let mut frames = inventory::refresh_after_upgrade(db, catalog.clone(), visit, worn).await?;
    frames.push(
        S_ENCHANT_SCROLL_RESULT {
            Success: true,
            DbId: gear.db_id as u64,
            ItemId: gear.template,
        }
        .encode()?,
    );
    Ok(Some(frames))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What shops sell for tokens must do something, and so must every effect of a known etching.
    #[test]
    #[ignore = "reads the runtime catalog of the client"]
    fn every_etching_on_sale_works() {
        let path = std::env::var_os("TERA_TEST_CATALOG").map(std::path::PathBuf::from);
        let path = path.unwrap_or_else(|| "../../data/game_data".into());
        let catalog = RuntimeCatalog::from_cache(&path).unwrap();
        let is_etching = |item: u32| catalog.items.etching_slot(item).is_some();
        let sold: std::collections::BTreeSet<u32> = (0..1_000_000)
            .flat_map(tera_assets::token_offers)
            .map(|(good, _)| good)
            .filter(|&good| is_etching(good))
            .collect();
        assert!(sold.len() > 200, "{}", sold.len());
        for item in sold {
            assert!(!tera_assets::etching_passivities(item).is_empty(), "{item}");
        }

        // The factor 1 of some cooldowns does nothing in the client data either; the text of
        // those etchings does not name it.
        let neutral = [4010016, 4010021, 4010039, 4010221];
        let (mut known, mut timed) = (0, 0);
        for item in (0..1_000_000).filter(|&item| is_etching(item)) {
            let effects = tera_assets::etching_passivities(item);
            known += usize::from(!effects.is_empty());
            let level = catalog.items.wearers(item).level;
            assert!(
                effects.is_empty() || matches!(level, 60 | 65),
                "{item}: {level}"
            );
            timed += usize::from(!effects.is_empty() && catalog.etching_time(item).is_some());
            for &id in effects.iter().filter(|id| !neutral.contains(id)) {
                let ids = [id];
                let changes = catalog.passive_stat_effect(id, 70).is_some()
                    || catalog.passive_skill_costs(&ids, &[]).cooldown != 1.0
                    || catalog.passive_skill_threat_scale(&ids, &[]) != 1.0;
                assert!(changes, "{item}: passivity {id} does nothing");
            }
        }
        assert_eq!(known, 312);
        assert_eq!(catalog.items.wearers(20801).level, 60);
        assert!(timed > 30, "{timed}");
    }
}
