// SPDX-License-Identifier: AGPL-3.0-only
//! Cubes that fuse items (contract 66) and refiners of noctenium (contract 64). Whoever uses one
//! gets its window. A fusion is stored when the player starts it, though the client shows it for
//! five seconds: it learns at once what comes out, and nobody may leave to undo what they do not
//! like. The bag and the result follow when the time is over.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
    time::Duration,
};

use tera_database::{Combined, Container, Fusing, Item};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, wire::Packet};
use tokio::time::Instant;

use super::{
    boxes::{holds, used_up},
    enchanting::{cancelled, may_open, may_work, opened},
};
use crate::{
    damage::{Roll, SplitMix},
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(crate) const REFINER: i32 = 64;
pub(crate) const CUBE: i32 = 66;
static NEXT_ID: AtomicI32 = AtomicI32::new(140_000);

const IN_USE: &str = "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT";
const NOT_NOW: &str = "SMT_CANNOT_CONTINUE_CONTRACT";
const NO_MATERIAL: &str = "SMT_PREMIUMCOMPOSE_CANT_USE";

/// The window of a cube or a refiner.
#[derive(Clone, Debug)]
pub(crate) struct CubeWindow {
    pub kind: i32,
    pub id: i32,
    /// The cube or refiner, as item and instance.
    tool: (u32, i64),
    /// Instance and item of each filled slot. A refiner has the item alone.
    slots: Vec<(i64, u32)>,
    /// What came out, and when the client has shown it.
    made: Option<(u32, Instant)>,
}

impl CubeWindow {
    pub(crate) fn holds(&self, stack: StackRef) -> bool {
        let tool = StackRef::new(0, self.tool.0);
        let slots = self.slots.iter();
        self.made.is_none()
            && (stack.overlaps(tool)
                || slots
                    .clone()
                    .any(|&(id, item)| stack.overlaps(StackRef::new(id, item))))
    }

    /// When a fusion that runs is over.
    pub(crate) fn ready_at(&self) -> Option<Instant> {
        self.made.map(|made| made.1)
    }
}

/// Opens the window of `item`; `None` when it has none.
pub(crate) async fn use_item(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    item: u32,
    instance: Option<i64>,
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let (cube, refiner) = (catalog.cubes.cube(item), catalog.cubes.refiner(item));
    let (kind, known) = match (cube, refiner) {
        (Some(cube), _) => (CUBE, !cube.results.is_empty()),
        (None, Some(_)) => (REFINER, !tera_assets::refiner_yields(item).is_empty()),
        (None, None) => return Ok(None),
    };
    if visit.vitals().hp <= 0 {
        return Ok(Some(Vec::new()));
    }
    // A fusion that is over but not shown yet goes on. Any other window gives way.
    let running = visit.contracts.cube.as_ref().and_then(CubeWindow::ready_at);
    if running.is_some() {
        return system_message(IN_USE, &[]).map(Some);
    }
    let mut frames = Vec::new();
    if let Some(older) = visit.contracts.cube.take() {
        frames.push(cancelled(visit, older.kind, older.id)?);
    }
    let owner = visit.character().Id;
    let stack = StackRef::new(instance.unwrap_or(0), item);
    let refusal = if visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack) {
        Some(IN_USE)
    } else if !may_open(visit) {
        Some(NOT_NOW)
    } else {
        (!known).then_some("SMT_CANT_USE_ITEM_NOW")
    };
    if let Some(refusal) = refusal {
        frames.extend(system_message(refusal, &[])?);
        return Ok(Some(frames));
    }
    if !holds(db, owner, item, instance).await? {
        return Ok(Some(frames));
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.cube = Some(CubeWindow {
        kind,
        id,
        tool: (item, instance.unwrap_or(0)),
        slots: Vec::new(),
        made: None,
    });
    frames.extend(opened(visit, kind, id)?);
    if kind == CUBE {
        let start = S_PREMIUM_COMPOSE_START {
            ContractId: id,
            ItemId: item as i32,
        };
        frames.push(start.encode()?);
    }
    Ok(Some(frames))
}

pub(crate) async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let frames = match code {
        opcode::C_PREMIUM_COMPOSE_ADD_ITEM => {
            let request = C_PREMIUM_COMPOSE_ADD_ITEM::decode(packet)?;
            let refusal = add(db, &catalog, visit, &request).await?;
            let mut frames = match refusal {
                Some(message) => system_message(message, &[])?,
                None => Vec::new(),
            };
            let answer = S_PREMIUM_COMPOSE_ADD_ITEM {
                Success: refusal.is_none(),
                ItemId: request.ItemId,
                DbId: request.DbId,
            };
            frames.push(answer.encode()?);
            frames
        }
        opcode::C_PREMIUM_COMPOSE_DEL_ITEM => {
            let request = C_PREMIUM_COMPOSE_DEL_ITEM::decode(packet)?;
            let removed = filling(visit, None).is_some_and(|window| {
                let mut slots = window.slots.iter();
                let place = slots.position(|slot| slot.0 == request.DbId as i64);
                place.map(|place| window.slots.remove(place)).is_some()
            });
            let answer = S_PREMIUM_COMPOSE_DEL_ITEM {
                Success: removed,
                ItemId: request.ItemId,
                DbId: request.DbId,
            };
            vec![answer.encode()?]
        }
        opcode::C_PREMIUM_COMPOSE_RESET => {
            let request = C_PREMIUM_COMPOSE_RESET::decode(packet)?;
            let window = filling(visit, Some(request.ContractId));
            let success = window.map(|window| window.slots.clear()).is_some();
            vec![S_PREMIUM_COMPOSE_RESET { Success: success }.encode()?]
        }
        opcode::C_PREMIUM_COMPOSE_TRY => {
            let id = C_PREMIUM_COMPOSE_TRY::decode(packet)?.ContractId;
            fuse(db, &catalog, visit, id).await?
        }
        opcode::C_PREMIUM_COMPOSE_CANCEL => {
            let id = C_PREMIUM_COMPOSE_CANCEL::decode(packet)?.ContractId;
            close(db, catalog, visit, CUBE, Some(id)).await?
        }
        opcode::C_ITEMSYNTHESIZER_REQUEST_CANCEL => {
            close(db, catalog, visit, REFINER, None).await?
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if ![CUBE, REFINER].contains(&request.Type) {
                return Ok(None);
            }
            close(db, catalog, visit, request.Type, Some(request.Id)).await?
        }
        opcode::C_ITEMSYNTHESIZER_REQUEST_MATERIAL => {
            let item = C_ITEMSYNTHESIZER_REQUEST_MATERIAL::decode(packet)?.ItemId;
            choose(&catalog, visit, item as u32)?
        }
        opcode::C_ITEMSYNTHESIZER_REQUEST_START => {
            C_ITEMSYNTHESIZER_REQUEST_START::decode(packet)?;
            refine(db, catalog, visit).await?
        }
        _ => return Ok(None),
    };
    Ok(Some(frames))
}

/// The window of a cube whose slots may still change, with this ID if one is named.
fn filling(visit: &mut Visit, id: Option<i32>) -> Option<&mut CubeWindow> {
    let window = visit.contracts.cube.as_mut();
    window.filter(|window| {
        window.kind == CUBE && window.made.is_none() && id.is_none_or(|id| id == window.id)
    })
}

/// Closes the window. A fusion that is already stored shows its result at once.
async fn close(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    kind: i32,
    id: Option<i32>,
) -> io::Result<Vec<Vec<u8>>> {
    let window = visit.contracts.cube.as_ref();
    let named = window.filter(|open| open.kind == kind && id.is_none_or(|id| id == open.id));
    let Some((id, made)) = named.map(|open| (open.id, open.made)) else {
        return Ok(Vec::new());
    };
    let mut frames = match made {
        Some(_) => finish(db, catalog, visit).await?,
        None => Vec::new(),
    };
    visit.contracts.cube = None;
    frames.push(cancelled(visit, kind, id)?);
    Ok(frames)
}

/// Puts one copy into the next slot; the message for what does not fit.
async fn add(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    request: &C_PREMIUM_COMPOSE_ADD_ITEM,
) -> io::Result<Option<&'static str>> {
    let (item, instance) = (request.ItemId as u32, request.DbId as i64);
    let owner = visit.character().Id;
    let Some(window) = filling(visit, None) else {
        return Ok(Some(NOT_NOW));
    };
    let cube = catalog.cubes.cube(window.tool.0);
    let free = cube.filter(|cube| window.slots.len() < cube.slots as usize);
    if !free.is_some_and(|cube| cube.materials.contains(&item)) {
        return Ok(Some(NO_MATERIAL));
    }
    let taken = window.slots.iter().filter(|slot| slot.0 == instance);
    let copies = taken.count() as u32 + 1;
    let stack = StackRef::new(instance, item);
    // The window itself holds what lies in it already.
    let own = visit.contracts.cube.take();
    let used = visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack);
    visit.contracts.cube = own;
    if used {
        return Ok(Some(IN_USE));
    }
    let found = with_database(db, move |store| {
        store.item(owner, instance).map_err(io::Error::other)
    });
    let Some(found) = found.await?.filter(|found| found.template == item) else {
        return Ok(Some(NO_MATERIAL));
    };
    if let Some(refusal) = unfit(&found, copies) {
        return Ok(Some(refusal));
    }
    if let Some(window) = filling(visit, None) {
        window.slots.push((instance, item));
    }
    Ok(None)
}

/// Why `copies` of a stack cannot go into a cube. Nobody loses crystals or levels by a slip.
fn unfit(item: &Item, copies: u32) -> Option<&'static str> {
    if item.position.container != Container::Inventory || item.amount < copies {
        Some(NO_MATERIAL)
    } else if !item.state.crystals.is_empty() {
        Some("SMT_YOU_MUST_DETACH_CRYSTAL")
    } else {
        (item.enchant > 0 || item.state.etching.is_some()).then_some(NO_MATERIAL)
    }
}

/// The result a roll in `0..1` falls on, by their chances.
fn draw(results: &[(u32, u32, f64)], roll: f64) -> Option<(u32, u32)> {
    let total: f64 = results.iter().map(|result| result.2).sum();
    let mut left = roll * total;
    let found = results.iter().find(|result| {
        left -= result.2;
        left < 0.0
    });
    found.or(results.last()).map(|result| (result.0, result.1))
}

/// Ends the window with a message instead of a result.
fn failed(visit: &mut Visit, id: i32, message: &str) -> io::Result<Vec<Vec<u8>>> {
    visit.contracts.cube = None;
    let mut frames = system_message(message, &[])?;
    frames.push(S_PREMIUM_COMPOSE_RESULT::default().encode()?);
    frames.push(cancelled(visit, CUBE, id)?);
    Ok(frames)
}

/// Carries out the fusion. The client hears what comes and shows it for its time.
async fn fuse(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    id: i32,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(window) = filling(visit, Some(id)).cloned() else {
        return Ok(Vec::new());
    };
    let owner = visit.character().Id;
    let Some(cube) = catalog.cubes.cube(window.tool.0) else {
        return failed(visit, id, NOT_NOW);
    };
    if window.slots.len() != cube.slots as usize || !may_work(visit) {
        return failed(visit, id, NOT_NOW);
    }
    let mut parts = window
        .slots
        .iter()
        .map(|&(id, item)| StackRef::new(id, item));
    let tool = StackRef::new(0, cube.id);
    if parts.any(|stack| visit.online().lock().offers(owner, stack))
        || visit.online().lock().offers(owner, tool)
    {
        return failed(visit, id, IN_USE);
    }
    let kinds: Vec<_> = window.slots.iter().map(|slot| slot.1).collect();
    let results = cube.outcomes(&kinds);
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let Some(good) = draw(&results, rng.unit()) else {
        return failed(visit, id, NOT_NOW);
    };
    let outcomes: Vec<_> = results.iter().map(|one| vec![(one.0, one.1)]).collect();
    let (tool, slots) = (window.tool, window.slots);
    let done = with_database(db, move |store| {
        let mut stacks: Vec<(Item, u32)> = Vec::new();
        for (instance, _) in slots {
            if let Some(stack) = stacks.iter_mut().find(|stack| stack.0.db_id == instance) {
                stack.1 += 1;
                continue;
            }
            match store.item(owner, instance).map_err(io::Error::other)? {
                Some(item) => stacks.push((item, 1)),
                None => return Ok(Combined::Missing),
            }
        }
        if stacks
            .iter()
            .any(|(item, copies)| unfit(item, *copies).is_some())
        {
            return Ok(Combined::Missing);
        }
        let work = Fusing {
            tool: of_kind(store, owner, tool)?,
            stacks: &stacks,
            kinds: &[],
            good,
            outcomes: &outcomes,
        };
        store.fuse(owner, &work).map_err(io::Error::other)
    });
    match done.await? {
        Combined::Missing => return failed(visit, id, NO_MATERIAL),
        Combined::Full => return failed(visit, id, "SMT_INVEN_FULL"),
        Combined::Done => {}
    }
    let shown = Instant::now() + Duration::from_millis(catalog.cubes.duration_ms);
    if let Some(window) = &mut visit.contracts.cube {
        window.made = Some((good.0, shown));
    }
    let news = S_PREMIUM_COMPOSE_UI_INFO {
        ItemId: good.0 as i32,
    };
    Ok(vec![news.encode()?])
}

/// The stack of the kind that the player used, or another one once that is gone.
fn of_kind(
    store: &tera_database::Store,
    owner: i32,
    (item, instance): (u32, i64),
) -> io::Result<(u32, i64)> {
    let bag = store.items(owner, Container::Inventory);
    let bag = bag.map_err(io::Error::other)?;
    let mut held = bag.iter().filter(|held| held.template == item);
    let first = held.clone().next().map(|held| held.db_id);
    let same = held.find(|held| held.db_id == instance);
    Ok((item, same.map(|held| held.db_id).or(first).unwrap_or(0)))
}

/// Shows the result of a fusion and ends it.
pub(crate) async fn finish(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(window) = visit.contracts.cube.take_if(|open| open.made.is_some()) else {
        return Ok(Vec::new());
    };
    let used = window.tool.0;
    visit
        .achievement_events
        .push(crate::achievements::Event::ItemUsed(used));
    // The client counts what is left when the result comes, so the bag goes first.
    let mut frames = used_up(db, catalog, visit, used).await?;
    let result = S_PREMIUM_COMPOSE_RESULT {
        Success: true,
        ItemId: window.made.map_or(0, |made| made.0 as i32),
    };
    frames.push(result.encode()?);
    Ok(frames)
}

/// Chooses what a refiner works on.
fn choose(catalog: &RuntimeCatalog, visit: &mut Visit, item: u32) -> io::Result<Vec<Vec<u8>>> {
    let window = visit.contracts.cube.as_mut();
    let Some(window) = window.filter(|window| window.kind == REFINER) else {
        return Ok(Vec::new());
    };
    let refiner = catalog.cubes.refiner(window.tool.0);
    if !refiner.is_some_and(|known| known.materials.iter().any(|one| one.0 == item)) {
        return system_message("SMT_SYNTHESIZER_IS_NO_TARGET_ITEM", &[]);
    }
    window.slots = vec![(0, item)];
    let chosen = S_ITEMSYNTHESIZER_MATERIAL {
        ItemId: item as i32,
    };
    Ok(vec![chosen.encode()?])
}

/// Uses a refiner once. The window stays open for the next one.
async fn refine(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
) -> io::Result<Vec<Vec<u8>>> {
    let window = visit.contracts.cube.as_ref();
    let Some(window) = window.filter(|window| window.kind == REFINER) else {
        return Ok(Vec::new());
    };
    let (tool, item) = (window.tool, window.slots.first().map(|slot| slot.1));
    let refiner = catalog.cubes.refiner(tool.0);
    let takes = refiner.and_then(|known| known.materials.iter().find(|one| Some(one.0) == item));
    let (Some(refiner), Some(&(material, amount))) = (refiner, takes) else {
        return system_message("SMT_SYNTHESIZER_NO_REGISTERED_TARGET_ITEM", &[]);
    };
    if !may_work(visit) {
        return system_message(NOT_NOW, &[]);
    }
    let owner = visit.character().Id;
    let offered = |kind| visit.online().lock().offers(owner, StackRef::new(0, kind));
    if offered(material) || offered(tool.0) {
        return system_message(IN_USE, &[]);
    }
    let yields = tera_assets::refiner_yields(refiner.id);
    let chances: Vec<_> = (0..)
        .zip(yields)
        .map(|(row, one)| (row, 1, one.0))
        .collect();
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let Some((row, _)) = draw(&chances, rng.unit()) else {
        return system_message("SMT_CANT_USE_ITEM_NOW", &[]);
    };
    let (_, least, most) = yields[row as usize];
    let good = (
        refiner.result,
        rng.between(least as i32, most as i32) as u32,
    );
    let all = yields.iter().map(|one| one.2).max().unwrap_or(0);
    let done = with_database(db.clone(), move |store| {
        let work = Fusing {
            tool: of_kind(store, owner, tool)?,
            stacks: &[],
            kinds: &[(material, amount)],
            good,
            outcomes: &[vec![(good.0, all)]],
        };
        store.fuse(owner, &work).map_err(io::Error::other)
    });
    match done.await? {
        Combined::Missing => return system_message("SMT_NOT_ENOUGH_MATERIAL", &[]),
        Combined::Full => return system_message("SMT_INVEN_FULL", &[]),
        Combined::Done => {}
    }
    visit
        .achievement_events
        .push(crate::achievements::Event::ItemUsed(tool.0));
    let mut frames = used_up(db, catalog, visit, tool.0).await?;
    let result = S_ITEMSYNTHESIZER_RESULT {
        ItemId: good.0 as i32,
        Amount: good.1 as i32,
        Lucky: row > 0,
    };
    frames.push(result.encode()?);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_come_by_their_chances() {
        let results = [(1, 1, 0.58), (2, 4, 0.14), (3, 1, 0.28)];
        let item = |roll| draw(&results, roll).unwrap();
        assert_eq!(
            [0.0, 0.57, 0.59, 0.73].map(item),
            [(1, 1), (1, 1), (2, 4), (3, 1)]
        );
        assert_eq!(item(0.999_999), (3, 1));
        // Without the first one the others share the whole.
        assert_eq!(draw(&results[1..], 0.3), Some((2, 4)));
        assert_eq!(draw(&results[1..], 0.34), Some((3, 1)));
        assert_eq!(draw(&[], 0.5), None);
    }
}
