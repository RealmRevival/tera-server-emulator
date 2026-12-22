// SPDX-License-Identifier: AGPL-3.0-only
//! Repair (contract 95) of gear a failed enchant damaged, for money and materials
//! (`progression/repair.tsv`). Every repair with a known cost succeeds, so there is no failure
//! and no bonus for one.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_assets::RepairCost;
use tera_database::{Container, Item, ItemCondition, Store};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, sysmsg, wire::Packet};

use super::enchanting::{
    ItemContract, SUCCESS_MOTION, can_evolve, cancelled, item_level, item_link, may_open, may_work,
    missing_cost, opened, owned, play, show,
};
use crate::{
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(super) const CONTRACT: i32 = 95;
static NEXT_ID: AtomicI32 = AtomicI32::new(90_000);

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let current = visit.contracts.repair;
    let open = |id| current.filter(|contract| contract.id == id);
    match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            if !may_open(visit) {
                return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]).map(Some);
            }
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            visit.contracts.repair = Some(ItemContract { id, item: None });
            opened(visit, CONTRACT, id).map(Some)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if open(request.Id).is_none() {
                return Ok(Some(Vec::new()));
            }
            visit.contracts.repair = None;
            Ok(Some(vec![cancelled(visit, CONTRACT, request.Id)?]))
        }
        opcode::C_REGISTER_REPAIR_ITEM => {
            let request = C_REGISTER_REPAIR_ITEM::decode(packet)?;
            let Some(contract) = open(request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            register(db, catalog, visit, contract, &request)
                .await
                .map(Some)
        }
        opcode::C_UNREGISTER_REPAIR_ITEM => {
            let request = C_UNREGISTER_REPAIR_ITEM::decode(packet)?;
            let Some(contract) = open(request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            visit.contracts.repair = Some(ItemContract {
                item: None,
                ..contract
            });
            let item = (request.DbId, request.ItemId as u32);
            Ok(Some(vec![unregistered(contract.id, item)?]))
        }
        // Only starts the progress bar; the repair is `C_REQUEST_REPAIR_ITEM`.
        opcode::C_START_REPAIR_ITEM => Ok(Some(Vec::new())),
        opcode::C_REQUEST_REPAIR_ITEM => {
            let request = C_REQUEST_REPAIR_ITEM::decode(packet)?;
            let listed = Some((request.DbId, request.ItemId as u32));
            let Some(contract) = open(request.ContractId).filter(|open| open.item == listed) else {
                return Ok(Some(Vec::new()));
            };
            repair(db, catalog, visit, contract.id, &request)
                .await
                .map(Some)
        }
        _ => Ok(None),
    }
}

/// Takes an item out of the window without a repair.
fn unregistered(id: i32, (db_id, template): (u64, u32)) -> io::Result<Vec<u8>> {
    S_UNREGISTER_REPAIR_ITEM {
        ContractId: id,
        DbId: db_id,
        ItemId: template,
        ..Default::default()
    }
    .encode()
}

/// What repairing `item` costs, if it is damaged and the cost is known.
fn cost(catalog: &RuntimeCatalog, item: &Item) -> Option<&'static RepairCost> {
    let row = catalog.items.repair_row(item.template)?;
    tera_assets::repair_cost(row, item.enchant).filter(|_| item.damaged)
}

async fn register(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    contract: ItemContract,
    request: &C_REGISTER_REPAIR_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (db_id, template) = (request.DbId, request.ItemId);
    let item = with_database(db, move |store| owned(store, owner, db_id, template)).await?;
    let Some(item) = item.filter(|_| contract.item.is_none_or(|(listed, _)| listed != db_id))
    else {
        return system_message("SMT_INVALID_ENCHANT_ITEM", &[]);
    };
    if visit
        .contracts
        .attached(StackRef::new(item.db_id, item.template))
    {
        return system_message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT", &[]);
    }
    if item.position.container == Container::Equipment {
        return system_message("SMT_CANT_ENCHANTER_EQUIPPED_ITEM", &[]);
    }
    let Some(cost) = cost(&catalog, &item) else {
        return system_message("SMT_INVALID_ENCHANT_ITEM", &[]);
    };
    let limit = catalog
        .items
        .enchant_row(item.template)
        .map_or(item.enchant, |(_, limit)| limit);
    let mut frames = Vec::new();
    if let Some(before) = contract.item {
        frames.push(unregistered(contract.id, before)?);
    }
    visit.contracts.repair = Some(ItemContract {
        item: Some((db_id, item.template)),
        ..contract
    });
    let shown = S_REGISTER_REPAIR_ITEM {
        Materials: cost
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
        ContractId: contract.id,
        DbId: db_id,
        ItemId: item.template,
        Enchant: item.enchant,
        ItemLevel: item_level(&catalog, item.template, item.enchant),
        ItemLevelMax: item_level(&catalog, item.template, limit),
        Price: cost.price,
        ..Default::default()
    };
    frames.push(shown.encode()?);
    Ok(frames)
}

/// Repairs the item and returns it as it was, or the message that refuses it.
fn mend(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    (db_id, template): (u64, i32),
) -> io::Result<Result<Item, String>> {
    let refused = |name| Ok(Err(sysmsg::format(name, &[])));
    let Some(item) = owned(store, owner, db_id, template)? else {
        return refused("SMT_INVALID_ENCHANT_ITEM");
    };
    let Some(cost) = cost(catalog, &item) else {
        return refused("SMT_INVALID_ENCHANT_ITEM");
    };
    if let Some(refusal) = missing_cost(store, owner, cost.price, &cost.materials)? {
        return Ok(Err(refusal));
    }
    if item.position.container == Container::Equipment {
        return refused("SMT_CANT_ENCHANTER_EQUIPPED_ITEM");
    }
    let whole = ItemCondition {
        damaged: false,
        ..item.condition()
    };
    if !store
        .work_on_item(owner, &item, whole, cost.price, &cost.materials)
        .map_err(io::Error::other)?
    {
        return refused("SMT_INVALID_ENCHANT_ITEM");
    }
    Ok(Ok(item))
}

async fn repair(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    id: i32,
    request: &C_REQUEST_REPAIR_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    // Unlike a refused enchant, a refused repair leaves the window and its item as they are.
    if !may_work(visit) {
        return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
    }
    let owner = visit.character().Id;
    let (rules, named) = (catalog.clone(), (request.DbId, request.ItemId));
    let result = with_database(db.clone(), move |store| mend(store, &rules, owner, named)).await?;
    let item = match result {
        Ok(item) => item,
        Err(refusal) => return Ok(vec![show(refusal)?]),
    };
    visit.contracts.repair = Some(ItemContract { id, item: None });
    let mut frames = inventory::initial(db, catalog.clone(), visit).await?;
    let name = item_link(&item, 0);
    frames.extend(system_message(
        "SMT_REPAIR_SUCCESS",
        &[("ItemName", &name)],
    )?);
    frames.push(play(visit, SUCCESS_MOTION)?);
    let repaired = S_RESULT_REPAIR_ITEM {
        ContractId: id,
        Success: true,
        DbId: request.DbId,
        ItemId: item.template,
    };
    frames.push(repaired.encode()?);
    let left = S_UNREGISTER_REPAIR_ITEM {
        ContractId: id,
        DbId: request.DbId,
        ItemId: item.template,
        CanEvolve: can_evolve(&item),
        CanEnchant: catalog
            .items
            .enchant_row(item.template)
            .is_some_and(|(_, limit)| item.enchant < limit),
    };
    frames.push(left.encode()?);
    Ok(frames)
}
