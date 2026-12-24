// SPDX-License-Identifier: AGPL-3.0-only
//! Dismantling (contract 90): a list of items turns into their materials. Fixed outputs come
//! from the client's `DecompositionData`, random ones from `progression/dismantle_random.tsv`.
//! The server keeps the list; nothing leaves the bag before the commit.

use std::{
    collections::{BTreeMap, HashMap},
    io,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use tera_assets::dismantle_random_outputs;
use tera_database::{Container, DismantleInput, DismantleOutcome, DismantleOutput, Item, Store};
use tera_datacenter::RuntimeCatalog;
use tera_protocol::{opcode, packets::*, sysmsg, wire::Packet};

use crate::{
    damage::{Roll, SplitMix},
    inventory,
    persistence::{Database, with_database},
    social::system_message,
    world::{StackRef, Visit},
};

pub(super) const CONTRACT: i32 = 90;
const MAX_ITEMS: usize = 20;
/// Motions of the running progress bar and of a success.
const PROGRESS_MOTION: u32 = 37;
const SUCCESS_MOTION: u32 = 20;
static NEXT_ID: AtomicI32 = AtomicI32::new(60_000);

/// An open dismantling window and the items in it, in the order of their instance IDs.
pub(crate) struct Dismantling {
    pub(super) id: i32,
    items: BTreeMap<i64, DismantleInput>,
}

impl Dismantling {
    /// Whether the window lists this stack.
    pub(crate) fn lists(&self, stack: StackRef) -> bool {
        self.items
            .values()
            .any(|input| stack.overlaps(StackRef::new(input.db_id, input.item)))
    }
}

/// Why an item cannot be dismantled: the messages to show, none for a malformed request.
type Refusal = Vec<String>;

fn message(name: &str) -> String {
    sysmsg::format(name, &[])
}

fn not_dismantlable() -> Refusal {
    vec![message("SMT_YOU_CANT_DECOMPOSE_THIS_ITEM")]
}

pub async fn dispatch(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    code: u16,
    packet: &[u8],
) -> io::Result<Option<Vec<Vec<u8>>>> {
    match code {
        opcode::C_REQUEST_CONTRACT => {
            if C_REQUEST_CONTRACT::decode(packet)?.Type != CONTRACT {
                return Ok(None);
            }
            open(visit).map(Some)
        }
        opcode::C_CANCEL_CONTRACT => {
            let request = C_CANCEL_CONTRACT::decode(packet)?;
            if request.Type != CONTRACT {
                return Ok(None);
            }
            if listed(visit, request.Id).is_none() {
                return Ok(Some(Vec::new()));
            }
            close(visit, request.Id).map(|frame| Some(vec![frame]))
        }
        opcode::C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT => {
            let request = C_RQ_ADD_ITEM_TO_DECOMPOSITION_CONTRACT::decode(packet)?;
            let Some(items) = listed(visit, request.ContractId).cloned() else {
                return Ok(Some(Vec::new()));
            };
            add(db, catalog, visit, items, request.Items)
                .await
                .map(Some)
        }
        opcode::C_RQ_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT => {
            let request = C_RQ_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT::decode(packet)?;
            let Some(items) = listed(visit, request.ContractId).cloned() else {
                return Ok(Some(Vec::new()));
            };
            update(db, catalog, visit, items, request).await.map(Some)
        }
        opcode::C_RQ_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT => {
            let request = C_RQ_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT::decode(packet)?;
            let Some(items) = listed(visit, request.ContractId) else {
                return Ok(Some(Vec::new()));
            };
            let removed = S_RP_DEL_ITEM_FROM_DECOMPOSITION_CONTRACT {
                Success: items.remove(&(request.DbId as i64)).is_some(),
                ContractId: request.ContractId,
                DbId: request.DbId,
                ItemId: request.ItemId,
            };
            Ok(Some(vec![removed.encode()?]))
        }
        // The client commits by itself when its progress bar ends.
        opcode::C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION => {
            let request = C_RQ_START_SOCIAL_ON_PROGRESS_DECOMPOSITION::decode(packet)?;
            if listed(visit, request.ContractId).is_none() {
                return Ok(Some(Vec::new()));
            }
            if visit.vitals().hp <= 0 {
                let refused = S_RP_START_SOCIAL_ON_PROGRESS_DECOMPOSITION {
                    Success: false,
                    ContractId: request.ContractId,
                };
                return Ok(Some(vec![
                    refused.encode()?,
                    close(visit, request.ContractId)?,
                ]));
            }
            let started = S_RP_START_SOCIAL_ON_PROGRESS_DECOMPOSITION {
                Success: true,
                ContractId: request.ContractId,
            };
            Ok(Some(vec![play(visit, PROGRESS_MOTION)?, started.encode()?]))
        }
        opcode::C_RQ_COMMIT_DECOMPOSITION_CONTRACT => {
            let request = C_RQ_COMMIT_DECOMPOSITION_CONTRACT::decode(packet)?;
            let Some(items) = listed(visit, request.ContractId).cloned() else {
                return Ok(Some(Vec::new()));
            };
            if visit.vitals().hp <= 0 {
                let refused = S_RP_COMMIT_DECOMPOSITION_CONTRACT {
                    ContractId: request.ContractId,
                    ..Default::default()
                };
                return Ok(Some(vec![
                    refused.encode()?,
                    close(visit, request.ContractId)?,
                ]));
            }
            commit(db, catalog, visit, request.ContractId, items)
                .await
                .map(Some)
        }
        _ => Ok(None),
    }
}

/// The items of the open contract `id`.
fn listed(visit: &mut Visit, id: i32) -> Option<&mut BTreeMap<i64, DismantleInput>> {
    visit
        .contracts
        .dismantling
        .as_mut()
        .filter(|contract| contract.id == id)
        .map(|contract| &mut contract.items)
}

fn open(visit: &mut Visit) -> io::Result<Vec<Vec<u8>>> {
    let busy = visit.vitals().hp <= 0
        || visit.combat.active_skill_id().is_some()
        || visit.mount_id != 0
        || visit.airborne()
        || visit.gathering.in_progress();
    if busy {
        return system_message("SMT_CANNOT_CONTINUE_CONTRACT", &[]);
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    visit.contracts.dismantling = Some(Dismantling {
        id,
        items: BTreeMap::new(),
    });
    let contract = S_REQUEST_CONTRACT {
        SenderName: visit.character().Name.clone(),
        SenderId: visit.game_id(),
        Type: CONTRACT,
        Id: id,
        ..Default::default()
    };
    Ok(vec![contract.encode()?])
}

/// Death interrupts the contract: closes it for a dead player.
pub(crate) fn end_on_death(visit: &mut Visit) -> io::Result<Option<Vec<u8>>> {
    let Some(id) = visit.contracts.dismantling.as_ref().map(|open| open.id) else {
        return Ok(None);
    };
    if visit.vitals().hp > 0 {
        return Ok(None);
    }
    close(visit, id).map(Some)
}

fn close(visit: &mut Visit, id: i32) -> io::Result<Vec<u8>> {
    visit.contracts.dismantling = None;
    S_CANCEL_CONTRACT {
        SenderId: visit.game_id(),
        Type: CONTRACT,
        Id: id,
        ..Default::default()
    }
    .encode()
}

/// Shows a motion of the player to everyone around; returns the player's own frame.
pub(super) fn play(visit: &Visit, motion: u32) -> io::Result<Vec<u8>> {
    let social = S_SOCIAL {
        Target: visit.game_id(),
        Animation: motion,
        ..Default::default()
    }
    .encode()?;
    visit.broadcast_space_except(&social);
    Ok(social)
}

async fn add(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    mut items: BTreeMap<i64, DismantleInput>,
    requested: Vec<DismantleItem>,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (attached, requested): (Vec<_>, Vec<_>) = requested.into_iter().partition(|request| {
        let stack = StackRef::new(request.DbId as i64, request.ItemId as u32);
        visit.contracts.attached(stack)
    });
    let (items, accepted, refusals) = with_database(db, move |store| {
        let (mut accepted, mut refusals) = (Vec::new(), Refusal::new());
        if !attached.is_empty() {
            refusals.push(message("SMT_CANNOT_USE_ITEM_WHILE_CONTRACT"));
        }
        for request in requested {
            match add_one(store, &catalog, owner, &mut items, &request)? {
                Ok(()) => accepted.push(request),
                Err(refusal) => {
                    for text in refusal {
                        if !refusals.contains(&text) {
                            refusals.push(text);
                        }
                    }
                }
            }
        }
        Ok((items, accepted, refusals))
    })
    .await?;
    if let Some(contract) = &mut visit.contracts.dismantling {
        contract.items = items;
    }
    let mut frames = show(refusals)?;
    // The client adds whatever is listed here, so refused items are left out.
    frames.push(S_RP_ADD_ITEM_TO_DECOMPOSITION_CONTRACT { Items: accepted }.encode()?);
    Ok(frames)
}

fn add_one(
    store: &Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    items: &mut BTreeMap<i64, DismantleInput>,
    request: &DismantleItem,
) -> io::Result<Result<(), Refusal>> {
    if items.len() >= MAX_ITEMS {
        return Ok(Err(vec![message("SMT_GENERAL_CANT_REG_ITEM_LIMIT")]));
    }
    let db_id = request.DbId as i64;
    let Ok(amount @ 1..) = u32::try_from(request.Amount) else {
        return Ok(Err(Refusal::new()));
    };
    let Some(item) = owned(store, owner, db_id, request.ItemId)? else {
        return Ok(Err(Refusal::new()));
    };
    if catalog.decomposition(item.template).is_none() {
        return Ok(Err(Refusal::new()));
    }
    if items.contains_key(&db_id) {
        return Ok(Err(not_dismantlable()));
    }
    if let Err(refusal) = check(catalog, &item, amount) {
        return Ok(Err(refusal));
    }
    let input = DismantleInput {
        db_id,
        item: item.template,
        enchant: item.enchant,
        amount,
    };
    items.insert(db_id, input);
    if let Some(mut refusal) = over_limit(store, catalog, owner, items, &outputs(catalog, items))? {
        items.remove(&db_id);
        refusal.push(message("SMT_GENERAL_CANT_REG_ITEM_LIMIT"));
        return Ok(Err(refusal));
    }
    Ok(Ok(()))
}

async fn update(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    items: BTreeMap<i64, DismantleInput>,
    request: C_RQ_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let (db_id, template) = (request.DbId as i64, request.ItemId);
    let extra = u32::try_from(request.Amount).unwrap_or(0);
    let changed = with_database(db, move |store| {
        raise(store, &catalog, owner, items, (db_id, template, extra))
    })
    .await?;
    let (success, mut frames) = match changed {
        Ok(items) => {
            if let Some(contract) = &mut visit.contracts.dismantling {
                contract.items = items;
            }
            (true, Vec::new())
        }
        Err(refusal) => (false, show(refusal)?),
    };
    let updated = S_RP_UPDATE_ITEM_TO_DECOMPOSITION_CONTRACT {
        Success: success,
        ContractId: request.ContractId,
        DbId: request.DbId,
        ItemId: request.ItemId,
        // The client adds this to the amount it shows.
        Amount: request.Amount,
    };
    frames.push(updated.encode()?);
    Ok(frames)
}

/// The list with `extra` more of an item that is in it already.
fn raise(
    store: &Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    mut items: BTreeMap<i64, DismantleInput>,
    (db_id, template, extra): (i64, i32, u32),
) -> io::Result<Result<BTreeMap<i64, DismantleInput>, Refusal>> {
    let Some(input) = items.get_mut(&db_id) else {
        return Ok(Err(Refusal::new()));
    };
    if extra == 0 || input.item as i32 != template || catalog.items.max_stack(input.item) == 1 {
        return Ok(Err(Refusal::new()));
    }
    let Some(item) = owned(store, owner, db_id, template)? else {
        return Ok(Err(not_dismantlable()));
    };
    input.amount = input.amount.saturating_add(extra);
    if let Err(refusal) = check(catalog, &item, input.amount) {
        return Ok(Err(refusal));
    }
    let outputs = outputs(catalog, &items);
    if let Some(mut refusal) = over_limit(store, catalog, owner, &items, &outputs)? {
        refusal.push(message("SMT_GENERAL_CANT_REG_ITEM_LIMIT"));
        return Ok(Err(refusal));
    }
    Ok(Ok(items))
}

/// The item `db_id` the character carries or wears, if it is the `template` the client names.
fn owned(store: &Store, owner: i32, db_id: i64, template: i32) -> io::Result<Option<Item>> {
    let item = store.item(owner, db_id).map_err(io::Error::other)?;
    Ok(
        item.filter(|item| {
            item.template as i32 == template && item.position.container.is_carried()
        }),
    )
}

/// Whether `amount` of `item` can be dismantled as it is now.
fn check(catalog: &RuntimeCatalog, item: &Item, amount: u32) -> Result<(), Refusal> {
    let gives_something = catalog.decomposition(item.template).is_some_and(|row| {
        row.fixed_at(item.enchant).next().is_some()
            || !dismantle_random_outputs(row.id, item.enchant).is_empty()
    });
    if !gives_something
        || amount > item.amount
        || (amount > 1 && catalog.items.max_stack(item.template) == 1)
        || !catalog.items.is_destroyable(item.template)
        || item.is_from_starting_kit()
    {
        return Err(not_dismantlable());
    }
    if item.position.container == Container::Equipment {
        return Err(vec![message("SMT_YOU_CANT_DECOMPOSE_ITEM_ON_PAPERDOLL")]);
    }
    if !item.state.crystals.is_empty() {
        return Err(vec![message("SMT_YOU_MUST_DETACH_CRYSTAL")]);
    }
    Ok(())
}

/// What the listed items give, by item. Random outputs are drawn anew on every call.
fn outputs(catalog: &RuntimeCatalog, items: &BTreeMap<i64, DismantleInput>) -> BTreeMap<u32, u64> {
    let mut rng = SplitMix(getrandom::u64().unwrap_or_default());
    let mut total = BTreeMap::new();
    for input in items.values() {
        let Some(row) = catalog.decomposition(input.item) else {
            continue;
        };
        for output in row.fixed_at(input.enchant) {
            *total.entry(output.item_id).or_default() +=
                u64::from(output.amount) * u64::from(input.amount);
        }
        let random = dismantle_random_outputs(row.id, input.enchant);
        if random.is_empty() {
            continue;
        }
        for _ in 0..input.amount {
            if let Some((item, amount)) = draw(random, &mut rng) {
                *total.entry(item).or_default() += u64::from(amount);
            }
        }
    }
    total
}

/// One output by its chance, with an amount from its range (both ends included).
fn draw(outputs: &[tera_assets::RandomOutput], rng: &mut impl Roll) -> Option<(u32, u32)> {
    let roll = rng.unit();
    let mut chance = 0.0;
    let output = outputs.iter().find(|output| {
        chance += output.probability;
        chance >= roll
    })?;
    let amount = rng.between(output.min as i32, output.max as i32);
    Some((output.item_id, amount as u32))
}

/// The refusal when the character would own more of an output than allowed. Items that go
/// away count, and free bag slots do not: those are only needed at the commit.
fn over_limit(
    store: &Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    items: &BTreeMap<i64, DismantleInput>,
    outputs: &BTreeMap<u32, u64>,
) -> io::Result<Option<Refusal>> {
    let limited: Vec<_> = outputs
        .iter()
        .filter_map(|(&item, &amount)| Some((item, amount, catalog.items.own_limit(item)?)))
        .collect();
    if limited.is_empty() {
        return Ok(None);
    }
    let mut held: HashMap<u32, u64> = HashMap::new();
    let mut carried = store.bag_items(owner).map_err(io::Error::other)?;
    let worn = store.items(owner, Container::Equipment);
    carried.extend(worn.map_err(io::Error::other)?);
    for item in carried {
        *held.entry(item.template).or_default() += u64::from(item.amount);
    }
    for (item, amount, limit) in limited {
        let given: u64 = items
            .values()
            .filter(|input| input.item == item)
            .map(|input| u64::from(input.amount))
            .sum();
        let before = held.get(&item).copied().unwrap_or(0);
        if amount > given && before + amount - given > limit {
            let name = format!("@item:{item}");
            return Ok(Some(vec![
                sysmsg::format("SMT_ITEM_CANT_POSSESS_MORE", &[("ItemName", &name)]),
                message("SMT_CANNOT_HAVE_MORE_ITEMS"),
            ]));
        }
    }
    Ok(None)
}

enum Commit {
    Done {
        given: Vec<DismantleOutput>,
        slots: inventory::ChangedSlots,
    },
    /// The list stays; the player can change it.
    Refused(Refusal),
    /// The items or the bag were not as expected: the contract ends.
    Failed(&'static str),
}

async fn commit(
    db: Database,
    catalog: Arc<RuntimeCatalog>,
    visit: &mut Visit,
    id: i32,
    items: BTreeMap<i64, DismantleInput>,
) -> io::Result<Vec<Vec<u8>>> {
    let owner = visit.character().Id;
    let mut reply = S_RP_COMMIT_DECOMPOSITION_CONTRACT {
        Items: items
            .keys()
            .map(|&db_id| DismantledItem { DbId: db_id as u64 })
            .collect(),
        Success: false,
        ContractId: id,
    };
    let rules = catalog.clone();
    let result = with_database(db.clone(), move |store| {
        dismantle(store, &rules, owner, &items)
    })
    .await?;
    match result {
        Commit::Refused(refusal) => {
            let mut frames = show(refusal)?;
            frames.push(reply.encode()?);
            Ok(frames)
        }
        Commit::Failed(reason) => {
            let mut frames = system_message(reason, &[])?;
            frames.push(reply.encode()?);
            frames.push(close(visit, id)?);
            Ok(frames)
        }
        Commit::Done { given, slots } => {
            // The window stays open for more items.
            if let Some(contract) = &mut visit.contracts.dismantling {
                contract.items.clear();
            }
            let mut frames = Vec::new();
            for output in given {
                frames.push(crate::combat::loot_item_popup(
                    &catalog,
                    &visit.character().Name,
                    output.item,
                    output.amount as i32,
                )?);
            }
            frames.extend(inventory::initial(db, catalog, visit).await?);
            frames.extend(inventory::changed_slot_frames(slots)?);
            reply.Success = true;
            frames.push(reply.encode()?);
            frames.push(play(visit, SUCCESS_MOTION)?);
            Ok(frames)
        }
    }
}

fn dismantle(
    store: &mut Store,
    catalog: &RuntimeCatalog,
    owner: i32,
    items: &BTreeMap<i64, DismantleInput>,
) -> io::Result<Commit> {
    if items.is_empty() {
        return Ok(Commit::Refused(not_dismantlable()));
    }
    let outputs = outputs(catalog, items);
    if let Some(mut refusal) = over_limit(store, catalog, owner, items, &outputs)? {
        refusal.extend(not_dismantlable());
        return Ok(Commit::Refused(refusal));
    }
    let given: Vec<DismantleOutput> = outputs
        .into_iter()
        .map(|(item, amount)| DismantleOutput {
            item,
            // More than a bag can hold; the grant fails.
            amount: u32::try_from(amount).unwrap_or(u32::MAX),
        })
        .collect();
    let inputs: Vec<DismantleInput> = items.values().copied().collect();
    let before = inventory::bag_snapshot(store, owner)?;
    let outcome = store
        .dismantle(owner, &inputs, &given)
        .map_err(io::Error::other)?;
    Ok(match outcome {
        DismantleOutcome::Dismantled => {
            let after = inventory::bag_snapshot(store, owner)?;
            Commit::Done {
                given,
                slots: inventory::changed_slots(&before, &after),
            }
        }
        DismantleOutcome::Changed => Commit::Failed("SMT_YOU_CANT_DECOMPOSE_THIS_ITEM"),
        DismantleOutcome::Full => Commit::Failed("SMT_INVEN_FULL"),
    })
}

fn show(refusal: Refusal) -> io::Result<Vec<Vec<u8>>> {
    refusal
        .into_iter()
        .map(|text| S_SYSTEM_MESSAGE { Message: text }.encode())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tera_assets::RandomOutput;

    struct Fixed(Vec<f64>);

    impl Roll for Fixed {
        fn unit(&mut self) -> f64 {
            self.0.remove(0)
        }
    }

    #[test]
    fn one_draw_picks_one_output_and_its_amount_can_reach_both_ends() {
        let output = |item_id, probability| RandomOutput {
            item_id,
            probability,
            min: 14,
            max: 21,
        };
        let outputs = [output(1, 0.9), output(2, 0.1)];
        let drawn = |chance, amount| draw(&outputs, &mut Fixed(vec![chance, amount]));
        assert_eq!(drawn(0.0, 0.0), Some((1, 14)));
        assert_eq!(drawn(0.9, 0.999), Some((1, 21)));
        assert_eq!(drawn(0.95, 0.5), Some((2, 18)));
        assert_eq!(draw(&[], &mut SplitMix(1)), None);
    }
}
