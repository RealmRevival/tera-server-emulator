// SPDX-License-Identifier: AGPL-3.0-only
//! Crafting mythic gear (contract 104): a heroic piece and a core become a mythic piece, for
//! money and materials (`progression/mythic_crafts.tsv`). It always works. The level, the options
//! and the binding stay; the etching and lines from other pieces go, as the window says.

use tera_assets::{MythicCraft, mythic_craft};

use super::*;
use crate::handlers::enchanting::{PROGRESS_MOTION, SUCCESS_MOTION, missing_cost, play, show};

pub(crate) const CRAFT: i32 = 104;

pub(super) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let frames = match code {
        opcode::C_MYTHICCRAFT_REGISTER_TARGET_ITEM => {
            let request = C_MYTHICCRAFT_REGISTER_TARGET_ITEM::decode(packet)?;
            let Some(open) = window(visit, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            let named = (request.DbId, request.ItemId);
            register_target(db, &catalog, visit, open, named).await?
        }
        opcode::C_MYTHICCRAFT_REGISTER_MATERIAL_ITEM => {
            let request = C_MYTHICCRAFT_REGISTER_MATERIAL_ITEM::decode(packet)?;
            let Some(open) = window(visit, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            let named = (request.DbId, request.ItemId);
            register_core(db, visit, open, named).await?
        }
        opcode::C_MYTHICCRAFT_UNREGISTER_TARGET_ITEM => {
            let request = C_MYTHICCRAFT_UNREGISTER_TARGET_ITEM::decode(packet)?;
            match window(visit, request.ContractId) {
                Some(open) if names(open.item, request.DbId, request.ItemId) => {
                    empty(visit, open, true)?
                }
                _ => Vec::new(),
            }
        }
        opcode::C_MYTHICCRAFT_UNREGISTER_MATERIAL_ITEM => {
            let request = C_MYTHICCRAFT_UNREGISTER_MATERIAL_ITEM::decode(packet)?;
            match window(visit, request.ContractId) {
                Some(open) if names(open.material, request.DbId, request.ItemId) => {
                    empty(visit, open, false)?
                }
                _ => Vec::new(),
            }
        }
        // Only starts the bar; the client asks for the craft when it is over.
        opcode::C_START_MYTHICCRAFT => {
            let request = C_START_MYTHICCRAFT::decode(packet)?;
            match window(visit, request.ContractId) {
                Some(open) if open.item.is_some() && open.material.is_some() => {
                    vec![play(visit, PROGRESS_MOTION)?]
                }
                _ => Vec::new(),
            }
        }
        opcode::C_REQUEST_MYTHICCRAFT => {
            let request = C_REQUEST_MYTHICCRAFT::decode(packet)?;
            let Some(open) = window(visit, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            craft(db, catalog, visit, open).await?
        }
        _ => return Ok(None),
    };
    Ok(Some(frames))
}

fn window(visit: &Visit, id: i32) -> Option<GearContract> {
    let open = visit.contracts.gear;
    open.filter(|open| (open.kind, open.id) == (CRAFT, id))
}

fn names(place: Option<(i64, u32)>, id: u64, kind: i32) -> bool {
    place == Some((id as i64, kind as u32))
}

/// Takes the core out of the window, and with `target` also the piece it was for.
fn empty(visit: &mut Visit, mut open: GearContract, target: bool) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = Vec::new();
    if let Some((id, kind)) = open.material.take() {
        let removed = S_MYTHICCRAFT_UNREGISTER_MATERIAL_ITEM {
            ContractId: open.id,
            DbId: id as u64,
            ItemId: kind as i32,
        };
        frames.push(removed.encode()?);
    }
    if let Some((id, kind)) = open.item.take_if(|_| target) {
        let removed = S_MYTHICCRAFT_UNREGISTER_TARGET_ITEM {
            ContractId: open.id,
            DbId: id as u64,
            ItemId: kind as i32,
        };
        frames.push(removed.encode()?);
    }
    visit.contracts.gear = Some(open);
    Ok(frames)
}

/// The recipe for `item` as it is, or why there is none.
fn recipe(catalog: &RuntimeCatalog, item: &Item) -> Result<&'static MythicCraft, &'static str> {
    let recipe = mythic_craft(item.template).filter(|_| in_bag(item));
    let recipe = recipe.ok_or(WRONG_ITEM)?;
    if item.state.traits.unidentified > 0 {
        return Err(UNIDENTIFIED);
    }
    if !item.state.crystals.is_empty() {
        return Err("SMT_YOU_MUST_DETACH_CRYSTAL");
    }
    // Nobody loses levels that the new piece cannot have.
    let most = catalog.items.enchant_row(recipe.result_id);
    if most.is_some_and(|(_, most)| item.enchant > most) {
        return Err(WRONG_ITEM);
    }
    Ok(recipe)
}

async fn register_target(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    open: GearContract,
    (id, kind): (u64, i32),
) -> io::Result<Vec<Vec<u8>>> {
    if names(open.item, id, kind) {
        return system_message(WRONG_ITEM, &[]);
    }
    let found = find(db, visit, id as i64).await?;
    let found = found.and_then(|item| match item.template as i32 == kind {
        true => recipe(catalog, &item).map(|_| item),
        false => Err(WRONG_ITEM),
    });
    let item = match found {
        Ok(item) => item,
        Err(refusal) => return system_message(refusal, &[]),
    };
    let mut frames = empty(visit, open, true)?;
    visit.contracts.gear = Some(GearContract {
        item: Some((item.db_id, item.template)),
        material: None,
        ..open
    });
    let registered = S_MYTHICCRAFT_REGISTER_TARGET_ITEM {
        ContractId: open.id,
        DbId: id,
        ItemId: kind,
        Enchant: item.enchant as i32,
    };
    frames.push(registered.encode()?);
    Ok(frames)
}

async fn register_core(
    db: Database,
    visit: &mut Visit,
    open: GearContract,
    (id, kind): (u64, i32),
) -> io::Result<Vec<Vec<u8>>> {
    let Some((target, template)) = open.item else {
        return system_message(WRONG_ITEM, &[]);
    };
    let recipe = mythic_craft(template).filter(|recipe| recipe.core_id as i32 == kind);
    let Some(recipe) = recipe.filter(|_| !names(open.material, id, kind)) else {
        return system_message(WRONG_ITEM, &[]);
    };
    let core = match find(db.clone(), visit, id as i64).await? {
        Ok(core) if core.template as i32 == kind && core.position.container.is_bag() => core,
        Ok(_) => return system_message(WRONG_ITEM, &[]),
        Err(refusal) => return system_message(refusal, &[]),
    };
    let owner = visit.character().Id;
    let target = with_database(db, move |store| {
        store.item(owner, target).map_err(io::Error::other)
    });
    let Some(target) = target.await?.filter(|item| item.template == template) else {
        return system_message(WRONG_ITEM, &[]);
    };
    let mut frames = empty(visit, open, false)?;
    visit.contracts.gear = Some(GearContract {
        material: Some((core.db_id, core.template)),
        ..open
    });
    let needs = || {
        let materials = recipe.materials.iter();
        let materials = materials.map(|&(item, amount)| MythicMaterial {
            ItemId: item as i32,
            Amount: amount as i32,
        });
        materials.collect::<Vec<_>>()
    };
    let registered = S_MYTHICCRAFT_REGISTER_MATERIAL_ITEM {
        Materials: needs(),
        FullMaterials: needs(),
        ContractId: open.id,
        DbId: id,
        ItemId: kind,
        Enchant: core.enchant as i32,
        Money: recipe.price,
        FullMoney: recipe.price,
        ResultId: recipe.result_id as i32,
        ResultEnchant: target.enchant as i32,
        ..Default::default()
    };
    frames.push(registered.encode()?);
    Ok(frames)
}

async fn craft(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    open: GearContract,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.in_combat() || !may_work(visit) {
        return system_message(NOT_NOW, &[]);
    }
    let (Some((target, _)), Some((core, core_kind))) = (open.item, open.material) else {
        return Ok(Vec::new());
    };
    // The window goes on, but its pieces are free while they are looked up.
    visit.contracts.gear = Some(GearContract {
        item: None,
        material: None,
        ..open
    });
    let found = find(db.clone(), visit, target).await?;
    let found = found.and_then(|item| recipe(&catalog, &item).map(|recipe| (item, recipe)));
    let core = find(db.clone(), visit, core).await?;
    let (item, recipe) = match (found, core) {
        (Ok(found), Ok(core)) if core.template == core_kind && found.1.core_id == core_kind => {
            found
        }
        (Err(refusal), _) | (_, Err(refusal)) => return turned_away(visit, open, refusal),
        _ => return turned_away(visit, open, WRONG_ITEM),
    };
    let mut takes = recipe.materials.clone();
    takes.push((recipe.core_id, 1));
    let owner = visit.character().Id;
    let (price, needs) = (recipe.price, takes.clone());
    let missing = with_database(db.clone(), move |store| {
        missing_cost(store, owner, price, &needs)
    });
    if let Some(message) = missing.await? {
        // What is missing can still come, so the pieces stay in the window.
        visit.contracts.gear = Some(open);
        return Ok(vec![show(message)?]);
    }
    let enchant = item.enchant;
    let mut work = Work {
        template: recipe.result_id,
        price: recipe.price,
        takes,
        ..Work::on(item)
    };
    work.state.etching = None;
    work.state.merged.clear();
    if let Some(refusal) = work.carry_out(db.clone(), visit).await? {
        return turned_away(visit, open, refusal);
    }
    let mut frames = inventory::refresh_after_upgrade(db, catalog, visit, false).await?;
    frames.extend(system_message("SMT_MYTHICCRAFT_COMPLETE", &[])?);
    frames.push(play(visit, SUCCESS_MOTION)?);
    let result = S_RESULT_MYTHICCRAFT {
        ContractId: open.id,
        Success: true,
        ItemId: recipe.result_id as i32,
        DbId: target as u64,
        Enchant: enchant as i32,
    };
    frames.push(result.encode()?);
    Ok(frames)
}

/// Says why nothing was made and takes both pieces out of the window.
fn turned_away(visit: &mut Visit, open: GearContract, refusal: &str) -> io::Result<Vec<Vec<u8>>> {
    let mut frames = system_message(refusal, &[])?;
    frames.extend(empty(visit, open, true)?);
    Ok(frames)
}
