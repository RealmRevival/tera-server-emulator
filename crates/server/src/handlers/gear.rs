// SPDX-License-Identifier: AGPL-3.0-only
//! Making something else of a piece of gear in the bag: a token turns it into another piece
//! (contract 85), money opens a second set of options (86) between which the player switches
//! (87), a piece made for it gives its lines to a better one (96), and heroic gear becomes
//! mythic (104, `gear/mythic.rs`). The client shows a bar
//! after the contract and asks for the work when it ends; until then nothing has happened. What
//! happens to the item is worked out from how it was read, and the store carries it out only if
//! it is still like that.

mod mythic;

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_database::{Container, Item, ItemRework, ItemState, ReworkOutcome};
use tera_datacenter::{Conversion, RuntimeCatalog};
use tera_protocol::{opcode, packets::*, wire::Packet};

use super::enchanting::{cancelled, may_open, may_work};
use crate::{
    damage::{Roll, SplitMix},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(crate) const CONVERT: i32 = 85;
pub(crate) const OPEN_SET: i32 = 86;
pub(crate) const SWITCH_SET: i32 = 87;
pub(crate) const MERGE: i32 = 96;
const KINDS: [i32; 5] = [CONVERT, OPEN_SET, SWITCH_SET, MERGE, mythic::CRAFT];
static NEXT_ID: AtomicI32 = AtomicI32::new(130_000);

const IN_USE: &str = "SMT_CANNOT_USE_ITEM_WHILE_CONTRACT";
const NOT_NOW: &str = "SMT_CANNOT_CONTINUE_CONTRACT";
const WRONG_ITEM: &str = "SMT_INVALID_ENCHANT_ITEM";
const UNIDENTIFIED: &str = "SMT_CANT_ENCHANT_UNIDENTIFY_ITEM";

/// An open window and the gear in it, as instance and kind.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GearContract {
    pub kind: i32,
    pub id: i32,
    item: Option<(i64, u32)>,
    material: Option<(i64, u32)>,
}

impl GearContract {
    pub(crate) fn holds(&self, stack: StackRef) -> bool {
        let mut pieces = [self.item, self.material].into_iter().flatten();
        pieces.any(|(id, kind)| stack.overlaps(StackRef::new(id, kind)))
    }
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    let frames = match code {
        opcode::C_REQUEST_CONTRACT => {
            let request = C_REQUEST_CONTRACT::decode(packet)?;
            if !KINDS.contains(&request.Type) {
                return Ok(None);
            }
            open(db, &catalog, visit, request).await?
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if !KINDS.contains(&request.Type) {
                return Ok(None);
            }
            match take(visit, request.Type, request.Id) {
                Some(open) => vec![cancelled(visit, open.kind, open.id)?],
                None => Vec::new(),
            }
        }
        opcode::C_REQUEST_EQUIPMENT_INHERITANCE => {
            let request = C_REQUEST_EQUIPMENT_INHERITANCE::decode(packet)?;
            let Some(open) = take(visit, CONVERT, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            let pieces = [request.TokenId, request.DbId];
            let mut frames = convert(db, catalog, visit, pieces).await?;
            frames.push(cancelled(visit, open.kind, open.id)?);
            frames
        }
        opcode::C_REQUEST_OPEN_DUAL_OPTION_MATERIAL_INFO => {
            let item = C_REQUEST_OPEN_DUAL_OPTION_MATERIAL_INFO::decode(packet)?.ItemId;
            let price = u32::try_from(item).ok();
            match price.and_then(|item| catalog.second_set_price(item)) {
                Some(money) => {
                    let info = S_OPEN_DUAL_OPTION_MATERIAL_INFO {
                        Money: money,
                        ..Default::default()
                    };
                    vec![info.encode()?]
                }
                None => system_message(WRONG_ITEM, &[])?,
            }
        }
        opcode::C_REQUEST_OPEN_DUAL_OPTION => {
            let request = C_REQUEST_OPEN_DUAL_OPTION::decode(packet)?;
            let Some(open) = take(visit, OPEN_SET, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            let mut frames = open_set(db, catalog, visit, open, request.DbId).await?;
            frames.push(cancelled(visit, open.kind, open.id)?);
            frames
        }
        opcode::C_REQUEST_CHANGE_DUAL_OPTION_IDX => {
            let request = C_REQUEST_CHANGE_DUAL_OPTION_IDX::decode(packet)?;
            let Some(open) = take(visit, SWITCH_SET, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            let mut frames = switch_set(db, catalog, visit, open, request).await?;
            frames.push(cancelled(visit, open.kind, open.id)?);
            frames
        }
        opcode::C_REGISTER_COMBINE_ITEM => {
            let request = C_REGISTER_COMBINE_ITEM::decode(packet)?;
            register(db, &catalog, visit, request).await?
        }
        opcode::C_UNREGISTER_COMBINE_ITEM => {
            let request = C_UNREGISTER_COMBINE_ITEM::decode(packet)?;
            let Some(open) = merging(visit, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            *place(open, request.IsTarget) = None;
            let removed = S_UNREGISTER_COMBINE_ITEM {
                ContractId: request.ContractId,
                IsTarget: request.IsTarget,
                DbId: request.DbId,
                ItemId: request.ItemId,
            };
            vec![removed.encode()?]
        }
        opcode::C_COMBINE_ITEM => {
            let id = C_COMBINE_ITEM::decode(packet)?.ContractId;
            let Some(open) = merging(visit, id).copied() else {
                return Ok(Some(Vec::new()));
            };
            merge(db, catalog, visit, open).await?
        }
        _ => return mythic::dispatch(db, catalog, visit, code, packet).await,
    };
    Ok(Some(frames))
}

/// Takes the window of `kind` with this ID, if it is open: each ends with its work.
fn take(visit: &mut Visit, kind: i32, id: i32) -> Option<GearContract> {
    let named = |open: &mut GearContract| (open.kind, open.id) == (kind, id);
    visit.contracts.gear.take_if(named)
}

fn merging(visit: &mut Visit, id: i32) -> Option<&mut GearContract> {
    let open = visit.contracts.gear.as_mut();
    open.filter(|open| (open.kind, open.id) == (MERGE, id))
}

fn place(open: &mut GearContract, target: bool) -> &mut Option<(i64, u32)> {
    if target {
        &mut open.item
    } else {
        &mut open.material
    }
}

async fn open(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    request: C_REQUEST_CONTRACT,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.in_combat() || !may_open(visit) {
        return system_message(NOT_NOW, &[]);
    }
    // The windows for option sets are about one item, which the request names.
    let mut item = None;
    if [OPEN_SET, SWITCH_SET].contains(&request.Type) {
        let named = request
            .Data
            .first_chunk::<8>()
            .copied()
            .map(i64::from_le_bytes);
        let found = match named {
            Some(id) => find(db, visit, id).await?,
            None => Err(WRONG_ITEM),
        };
        let checked = found.and_then(|found| {
            let opened = found.state.traits.extra_sets > 0;
            let able = catalog.second_set_price(found.template).is_some();
            match request.Type {
                _ if found.state.traits.unidentified > 0 => Err(UNIDENTIFIED),
                OPEN_SET if able && !opened => Ok(found),
                SWITCH_SET if opened => Ok(found),
                _ => Err(WRONG_ITEM),
            }
        });
        match checked {
            Ok(found) => item = Some((found.db_id, found.template)),
            Err(refusal) => return system_message(refusal, &[]),
        }
    }
    let mut frames = Vec::new();
    if let Some(older) = visit.contracts.gear.take() {
        frames.push(cancelled(visit, older.kind, older.id)?);
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.gear = Some(GearContract {
        kind: request.Type,
        id,
        item,
        material: None,
    });
    let contract = S_REQUEST_CONTRACT {
        SenderName: visit.character().Name.clone(),
        SenderId: visit.game_id(),
        Type: request.Type,
        Id: id,
        Data: request.Data,
        ..Default::default()
    };
    frames.push(contract.encode()?);
    Ok(frames)
}

/// The single item `id` in the bag or worn, unless a trade or another window uses it.
async fn find(db: Database, visit: &Visit, id: i64) -> io::Result<Result<Item, &'static str>> {
    let owner = visit.character().Id;
    let found = with_database(db, move |store| {
        store.item(owner, id).map_err(io::Error::other)
    });
    let found = found.await?;
    let fits = |item: &Item| item.position.container.is_carried();
    let Some(item) = found.filter(fits) else {
        return Ok(Err(WRONG_ITEM));
    };
    let stack = StackRef::new(item.db_id, item.template);
    let used = visit.contracts.holds(stack) || visit.online().lock().offers(owner, stack);
    Ok(if used { Err(IN_USE) } else { Ok(item) })
}

fn in_bag(item: &Item) -> bool {
    item.position.container.is_bag() && item.amount == 1
}

/// What the store is asked for, in a form that can go to it.
struct Work {
    item: Item,
    template: u32,
    soulbound: bool,
    state: ItemState,
    redraw: bool,
    price: i64,
    takes: Vec<(u32, u32)>,
    material: Option<Item>,
}

impl Work {
    fn on(item: Item) -> Self {
        Self {
            template: item.template,
            soulbound: item.soulbound,
            state: item.state.clone(),
            item,
            redraw: false,
            price: 0,
            takes: Vec::new(),
            material: None,
        }
    }

    /// Carries it out; `Some` with the message for a refusal.
    async fn carry_out(self, db: Database, visit: &Visit) -> io::Result<Option<&'static str>> {
        let owner = visit.character().Id;
        let outcome = with_database(db, move |store| {
            let work = ItemRework {
                item: &self.item,
                template: self.template,
                soulbound: self.soulbound,
                state: self.state,
                redraw: self.redraw,
                price: self.price,
                takes: &self.takes,
                material: self.material.as_ref(),
            };
            store.rework_item(owner, &work).map_err(io::Error::other)
        });
        Ok(match outcome.await? {
            ReworkOutcome::Done => None,
            ReworkOutcome::BadItem => Some(WRONG_ITEM),
            ReworkOutcome::NoMoney => Some("SMT_NOT_ENOUGH_MONEY"),
            ReworkOutcome::NoMaterial => Some("SMT_NOT_ENOUGH_MATERIAL"),
        })
    }
}

/// Uses a token on a piece of gear. Which of both the client names first does not matter.
async fn convert(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    pieces: [u64; 2],
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.in_combat() || !may_work(visit) {
        return system_message(NOT_NOW, &[]);
    }
    let mut found = Vec::new();
    for id in pieces {
        match find(db.clone(), visit, id as i64).await? {
            Ok(item) if item.position.container.is_bag() => found.push(item),
            Ok(_) => return system_message(WRONG_ITEM, &[]),
            Err(refusal) => return system_message(refusal, &[]),
        }
    }
    let place = found
        .iter()
        .position(|item| catalog.conversion(item.template).is_some());
    let Some(token) = place.map(|place| found.remove(place).template) else {
        return system_message("SMT_INHERITANCE_CANNOT_CHANGE_ITEM_CANCEL", &[]);
    };
    let (Some(item), Some(rule), Some((chance, keeps_binding))) = (
        found.pop(),
        catalog.conversion(token),
        tera_assets::conversion_rule(token),
    ) else {
        return Ok(Vec::new());
    };
    let work = match converted(&catalog, rule, item, keeps_binding) {
        Ok(work) => work,
        Err(refusal) => return system_message(refusal, &[]),
    };
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let success = rng.unit() < chance;
    let (db_id, template) = (work.item.db_id, work.template);
    let work = if success {
        work
    } else {
        // Only the token is gone.
        Work {
            takes: vec![(token, 1)],
            ..Work::on(work.item)
        }
    };
    if let Some(refusal) = work.carry_out(db.clone(), visit).await? {
        return system_message(refusal, &[]);
    }
    let mut frames = inventory::refresh_after_upgrade(db, catalog, visit, false).await?;
    if success {
        let result = S_RESULT_EQUIPMENT_INHERITANCE {
            ItemId: i64::from(template),
            DbId: db_id as u64,
        };
        frames.push(result.encode()?);
    } else {
        frames.extend(system_message("SMT_EQUIP_INHERITANCE_FAIL", &[])?);
    }
    Ok(frames)
}

/// What `rule` makes of `item`.
fn converted(
    catalog: &RuntimeCatalog,
    rule: &Conversion,
    item: Item,
    keeps_binding: bool,
) -> Result<Work, &'static str> {
    let Some(&template) = rule.pairs.get(&item.template).filter(|_| in_bag(&item)) else {
        return Err("SMT_INHERITANCE_CANNOT_CHANGE_ITEM_CANCEL");
    };
    if item.state.traits.unidentified > 0 {
        return Err("SMT_INHERITANCE_CANNOT_CHANGE_ITEM_SEALED_CANCEL");
    }
    let sockets = catalog.items.sockets(template) as usize;
    let crystals = &item.state.crystals;
    let fit = crystals.iter().all(|one| (one.socket as usize) < sockets);
    if !crystals.is_empty() && !(rule.keeps_crystals && fit) {
        return Err("SMT_INHERITANCE_CANNOT_CHANGE_ITEM_ARTIFACT_CANCEL");
    }
    // Nobody loses levels that the new piece cannot have.
    let most = catalog.items.enchant_row(template);
    if item.enchant > 0
        && (!rule.keeps_enchant || most.is_some_and(|(_, most)| item.enchant > most))
    {
        return Err("SMT_INHERITANCE_CANNOT_CHANGE_ITEM_CANCEL");
    }
    let mut work = Work {
        template,
        soulbound: item.soulbound && keeps_binding,
        redraw: !rule.keeps_options,
        takes: vec![(rule.token, 1)],
        ..Work::on(item)
    };
    if !rule.keeps_etching {
        work.state.etching = None;
    }
    Ok(work)
}

async fn open_set(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    open: GearContract,
    id: u64,
) -> io::Result<Vec<Vec<u8>>> {
    let item = match named(db.clone(), visit, open, id).await? {
        Ok(item) => item,
        Err(refusal) => return system_message(refusal, &[]),
    };
    let Some(price) = catalog.second_set_price(item.template) else {
        return system_message(WRONG_ITEM, &[]);
    };
    if item.state.traits.extra_sets > 0 || item.state.traits.unidentified > 0 {
        return system_message(WRONG_ITEM, &[]);
    }
    let worn = item.position.container == Container::Equipment;
    let (db_id, template) = (item.db_id, item.template);
    let mut work = Work {
        price,
        ..Work::on(item)
    };
    work.state.traits.extra_sets = 1;
    // Gear from before options were drawn has none in either set.
    if work.state.options[1].is_empty()
        && let Some([_, second]) = super::options::draw(&catalog, template)?
    {
        work.state.options[1] = second;
    }
    if let Some(refusal) = work.carry_out(db.clone(), visit).await? {
        return system_message(refusal, &[]);
    }
    let mut frames = inventory::refresh_after_upgrade(db, catalog, visit, worn).await?;
    let result = S_RESULT_OPEN_DUAL_OPTION {
        ItemId: i64::from(template),
        DbId: db_id as u64,
    };
    frames.push(result.encode()?);
    Ok(frames)
}

/// The item a window was opened for, if the request still names it and nothing else uses it.
async fn named(
    db: Database,
    visit: &Visit,
    open: GearContract,
    id: u64,
) -> io::Result<Result<Item, &'static str>> {
    if visit.combat.in_combat() || !may_work(visit) {
        return Ok(Err(NOT_NOW));
    }
    match open.item {
        Some((item, _)) if item as u64 == id => find(db, visit, item).await,
        _ => Ok(Err(WRONG_ITEM)),
    }
}

async fn switch_set(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    open: GearContract,
    request: C_REQUEST_CHANGE_DUAL_OPTION_IDX,
) -> io::Result<Vec<Vec<u8>>> {
    let item = match named(db.clone(), visit, open, request.DbId).await? {
        Ok(item) => item,
        Err(refusal) => return system_message(refusal, &[]),
    };
    let traits = item.state.traits;
    let wanted = u32::try_from(request.Set).ok();
    let Some(set) = wanted.filter(|&set| set <= traits.extra_sets && set != traits.active_set)
    else {
        return system_message(WRONG_ITEM, &[]);
    };
    let worn = item.position.container == Container::Equipment;
    let mut work = Work::on(item);
    work.state.traits.active_set = set;
    if let Some(refusal) = work.carry_out(db.clone(), visit).await? {
        return system_message(refusal, &[]);
    }
    let mut frames = inventory::refresh_after_upgrade(db, catalog, visit, worn).await?;
    let result = S_RESULT_CHANGE_DUAL_OPTION_IDX {
        DbId: request.DbId,
        Before: traits.active_set as i32,
        Set: request.Set,
        Success: true,
    };
    frames.push(result.encode()?);
    Ok(frames)
}

/// Why `item` cannot be the better piece, or the one that is used up.
fn unfit(catalog: &RuntimeCatalog, item: &Item, target: bool) -> Option<&'static str> {
    let able = if target {
        catalog.merging(item.template).is_some()
    } else {
        !lines(catalog, item).is_empty()
    };
    if !in_bag(item) || !able {
        Some(WRONG_ITEM)
    } else if item.state.traits.unidentified > 0 {
        Some(UNIDENTIFIED)
    } else if !target && !item.state.crystals.is_empty() {
        Some("SMT_YOU_MUST_DETACH_CRYSTAL")
    } else {
        None
    }
}

/// The options a piece can give: those of its set that works, without the enchant effects.
fn lines(catalog: &RuntimeCatalog, item: &Item) -> Vec<i32> {
    let set = item.state.traits.active_set as usize;
    let drawn = item.state.options.get(set).into_iter().flatten().copied();
    let own = drawn.take(catalog.option_count(item.template));
    own.filter(|&line| line > 0).collect()
}

async fn register(
    db: Database,
    catalog: &RuntimeCatalog,
    visit: &mut Visit,
    request: C_REGISTER_COMBINE_ITEM,
) -> io::Result<Vec<Vec<u8>>> {
    let Some(mut open) = merging(visit, request.ContractId).copied() else {
        return Ok(Vec::new());
    };
    // Whatever lies in the place gives way.
    *place(&mut open, request.IsTarget) = None;
    visit.contracts.gear = Some(open);
    let item = match find(db, visit, request.DbId as i64).await? {
        Ok(item) => item,
        Err(refusal) => return system_message(refusal, &[]),
    };
    let other = *place(&mut open, !request.IsTarget);
    let pair = match (request.IsTarget, other) {
        (true, Some((_, material))) => catalog.merges_into(material, item.template),
        (false, Some((_, target))) => catalog.merges_into(item.template, target),
        (true, None) => true,
        (false, None) => catalog.merges_into(item.template, item.template),
    };
    if let Some(refusal) = unfit(catalog, &item, request.IsTarget).or((!pair).then_some(WRONG_ITEM))
    {
        return system_message(refusal, &[]);
    }
    *place(&mut open, request.IsTarget) = Some((item.db_id, item.template));
    visit.contracts.gear = Some(open);
    let price = open.item.and_then(|(_, target)| catalog.merging(target));
    let registered = S_REGISTER_COMBINE_ITEM {
        ContractId: request.ContractId,
        IsTarget: request.IsTarget,
        DbId: request.DbId,
        ItemId: item.template as i32,
        Money: price.map_or(0, |(_, money)| money),
        ..Default::default()
    };
    Ok(vec![registered.encode()?])
}

/// The lines of an item that had `old` ones after it took `new` ones: of the old ones only what
/// the new ones leave room for stays, whichever that is.
fn merged(old: &[i32], new: &[i32], most: usize, rng: &mut impl Roll) -> Vec<i32> {
    let mut draw = |mut from: Vec<i32>, count: usize| {
        let mut drawn = Vec::new();
        while drawn.len() < count && !from.is_empty() {
            let place = rng.between(0, from.len() as i32 - 1) as usize;
            drawn.push(from.swap_remove(place));
        }
        drawn
    };
    let mut lines = draw(old.to_vec(), most.saturating_sub(new.len()));
    lines.extend(draw(new.to_vec(), most));
    lines
}

/// Gives the lines of the one piece to the other; it always works.
async fn merge(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    open: GearContract,
) -> io::Result<Vec<Vec<u8>>> {
    if visit.combat.in_combat() || !may_work(visit) {
        return system_message(NOT_NOW, &[]);
    }
    // The window goes on, but empty.
    visit.contracts.gear = Some(GearContract {
        item: None,
        material: None,
        ..open
    });
    let (Some((target, _)), Some((material, _))) = (open.item, open.material) else {
        return Ok(Vec::new());
    };
    let mut pieces = Vec::new();
    for (id, is_target) in [(target, true), (material, false)] {
        let found = find(db.clone(), visit, id).await?;
        match found.and_then(|item| unfit(&catalog, &item, is_target).map_or(Ok(item), Err)) {
            Ok(item) => pieces.push(item),
            Err(refusal) => return system_message(refusal, &[]),
        }
    }
    let (Some(material), Some(item)) = (pieces.pop(), pieces.pop()) else {
        return Ok(Vec::new());
    };
    let rule = catalog.merging(item.template);
    let fits = catalog.merges_into(material.template, item.template) && target != material.db_id;
    let Some((most, price)) = rule.filter(|_| fits) else {
        return system_message(WRONG_ITEM, &[]);
    };
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let new = merged(
        &item.state.merged,
        &lines(&catalog, &material),
        most,
        &mut rng,
    );
    let template = item.template;
    let mut work = Work {
        price,
        material: Some(material),
        ..Work::on(item)
    };
    work.state.merged.clone_from(&new);
    if let Some(refusal) = work.carry_out(db.clone(), visit).await? {
        return system_message(refusal, &[]);
    }
    let mut frames = inventory::refresh_after_upgrade(db, catalog, visit, false).await?;
    let result = S_RESULT_COMBINE_ITEM {
        Lines: new.into_iter().map(|id| MergedLine { Id: id }).collect(),
        ContractId: open.id,
        DbId: target as u64,
        ItemId: template as i32,
    };
    frames.push(result.encode()?);
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_lines_push_out_old_ones() {
        let mut rng = SplitMix(5);
        for _ in 0..50 {
            let mut lines = merged(&[1, 2, 3], &[7], 3, &mut rng);
            assert_eq!(lines.pop(), Some(7));
            lines.sort_unstable();
            assert!([[1, 2], [1, 3], [2, 3]].contains(&[lines[0], lines[1]]));
            // Four lines leave no room for old ones, and only as many come as fit.
            let mut lines = merged(&[1], &[4, 5, 6, 7], 3, &mut rng);
            lines.sort_unstable();
            lines.dedup();
            assert!(lines.len() == 3 && lines.iter().all(|line| *line > 3));
        }
        assert_eq!(merged(&[], &[4], 2, &mut rng), [4]);
    }
}
