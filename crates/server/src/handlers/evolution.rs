// SPDX-License-Identifier: AGPL-3.0-only
//! Equipment evolution (contract 89): gear at a required enchant turns into another item for
//! money and materials. Only certain evolutions are configured
//! (`progression/equipment_evolution.tsv`), so a request that passes its checks succeeds.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_assets::Evolution;
use tera_database::{Container, EvolveOutcome, Item, ItemEvolution};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};

use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(super) const CONTRACT: i32 = 89;
/// `S_RESULT_EVOLUTION` result of a success.
const SUCCESS: i32 = 1;
static NEXT_ID: AtomicI32 = AtomicI32::new(40_000);

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let owner = visit.character().Id;
    match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.evolution = Some(id);
            let contract = S_REQUEST_CONTRACT {
                SenderName: visit.character().Name.clone(),
                SenderId: visit.game_id(),
                Type: CONTRACT,
                Id: id,
                ..Default::default()
            };
            Ok(Some(vec![contract.encode()?]))
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if visit.contracts.evolution != Some(request.Id) {
                return Ok(Some(Vec::new()));
            }
            visit.contracts.evolution = None;
            let cancelled = S_CANCEL_CONTRACT {
                SenderId: visit.game_id(),
                Type: CONTRACT,
                Id: request.Id,
                ..Default::default()
            };
            Ok(Some(vec![cancelled.encode()?]))
        }
        opcode::C_REGISTER_EVOLUTION_ITEM => {
            let request = C_REGISTER_EVOLUTION_ITEM::decode(packet)?;
            if visit.contracts.evolution != Some(request.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let found = target(db, owner, request.DbId, request.ItemId).await?;
            let Some((item, evolution)) = found else {
                return system_message("SMT_INVALID_ENCHANT_ITEM", &[]).map(Some);
            };
            if let Some(refusal) = refusal(visit, &item) {
                return system_message(refusal, &[]).map(Some);
            }
            let level = |template| catalog.items.item_level(template).unwrap_or(0) as f32;
            let (before, after) = (level(item.template), level(evolution.result_id));
            let registered = S_REGISTER_EVOLUTION_ITEM {
                Materials: evolution
                    .materials
                    .iter()
                    .map(|&(id, amount)| EvolutionMaterial {
                        Id: id,
                        Amount: amount,
                    })
                    .collect(),
                Chances: [0, 6]
                    .map(|kind| EvolutionChance {
                        Type: kind,
                        Chance: 1.0,
                    })
                    .into(),
                ContractId: request.ContractId,
                DbId: request.DbId,
                ItemId: item.template,
                ResultItemId: evolution.result_id,
                ResultEnchant: evolution.result_enchant,
                Enchant: item.enchant,
                ItemLevel: before,
                ItemLevelMax: before,
                ResultItemLevel: after,
                ResultItemLevelMax: after,
                Price: evolution.price as u64,
                ..Default::default()
            };
            Ok(Some(vec![registered.encode()?]))
        }
        opcode::C_UNREGISTER_EVOLUTION_ITEM => {
            let request = C_UNREGISTER_EVOLUTION_ITEM::decode(packet)?;
            if visit.contracts.evolution != Some(request.ContractId) {
                return Ok(Some(Vec::new()));
            }
            let removed = S_UNREGISTER_EVOLUTION_ITEM {
                ContractId: request.ContractId,
                DbId: request.DbId,
                ItemId: request.ItemId as u32,
            };
            Ok(Some(vec![removed.encode()?]))
        }
        // Only starts the progress bar; the item changes on `C_REQUEST_EVOLUTION`.
        opcode::C_START_EVOLUTION => Ok(Some(Vec::new())),
        opcode::C_REQUEST_EVOLUTION => {
            let request = C_REQUEST_EVOLUTION::decode(packet)?;
            if visit.contracts.evolution != Some(request.ContractId) {
                return Ok(Some(Vec::new()));
            }
            evolve(db, catalog, visit, &request).await.map(Some)
        }
        _ => Ok(None),
    }
}

async fn evolve(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    request: &C_REQUEST_EVOLUTION,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let found = target(db.clone(), owner, request.DbId, request.ItemId).await?;
    let Some((item, evolution)) = found else {
        return system_message("SMT_INVALID_ENCHANT_ITEM", &[]);
    };
    if let Some(refusal) = refusal(visit, &item) {
        return system_message(refusal, &[]);
    }
    let (db_id, source, enchant) = (item.db_id, item.template, item.enchant);
    let outcome = with_database(db.clone(), move |store| {
        store
            .evolve_item(
                owner,
                db_id,
                &ItemEvolution {
                    item: source,
                    enchant,
                    result: evolution.result_id,
                    result_enchant: evolution.result_enchant,
                    price: evolution.price,
                    materials: &evolution.materials,
                },
            )
            .map_err(io::Error::other)
    })
    .await?;
    let refusal = match outcome {
        EvolveOutcome::Evolved => None,
        EvolveOutcome::BadItem => Some("SMT_INVALID_ENCHANT_ITEM"),
        EvolveOutcome::NoMoney => Some("SMT_NOT_ENOUGH_MONEY"),
        EvolveOutcome::NoMaterial => Some("SMT_NOT_ENOUGH_MATERIAL"),
    };
    if let Some(refusal) = refusal {
        return system_message(refusal, &[]);
    }
    let result = S_RESULT_EVOLUTION {
        ContractId: request.ContractId,
        Result: SUCCESS,
        DbId: request.DbId,
        ItemId: source,
        ResultItemId: evolution.result_id,
        ResultEnchant: evolution.result_enchant,
        ..Default::default()
    };
    let mut frames = vec![result.encode()?];
    let equipped = item.position.container == Container::Equipment;
    frames.extend(inventory::refresh_after_upgrade(db, catalog, visit, equipped).await?);
    Ok(frames)
}

/// What keeps an item with an evolution from it for now: a mail it is attached to, crystals in
/// its sockets, then damage. An unidentified item must be identified first (an emulator choice:
/// its new form might have nothing left to choose).
fn refusal(visit: &Visit, item: &Item) -> Option<&'static str> {
    let stack = StackRef::new(item.db_id, item.template);
    if visit.contracts.attached(stack) {
        Some("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT")
    } else if !item.state.crystals.is_empty() {
        Some("SMT_YOU_MUST_DETACH_CRYSTAL")
    } else if item.damaged {
        Some("SMT_DAMAGE_CANT_UPGRADE")
    } else if item.state.traits.unidentified > 0 {
        Some("SMT_CANT_ENCHANT_UNIDENTIFY_ITEM")
    } else {
        None
    }
}

/// The owned item a request names and its evolution, if it can evolve as it is now.
async fn target(
    db: Database,
    owner: i32,
    db_id: u64,
    template: i32,
) -> io::Result<Option<(Item, &'static Evolution)>> {
    let item = with_database(db, move |store| {
        store.item(owner, db_id as i64).map_err(io::Error::other)
    })
    .await?;
    Ok(item
        .filter(|item| item.template == template as u32 && item.position.container.is_carried())
        .and_then(|item| {
            tera_assets::evolution(item.template, item.enchant)
                .filter(|evolution| item.soulbound || !evolution.bound_only)
                .map(|evolution| (item, evolution))
        }))
}
